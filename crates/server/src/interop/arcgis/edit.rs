//! Tahrirlash: `applyEdits`, `addFeatures`, `updateFeatures`, `deleteFeatures`.

use axum::{
    Form, Json, Router,
    extract::{Path, State, rejection::FormRejection},
    routing::post,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::{Acquire, PgConnection};
use yergis_core::FieldType;

use super::{EsriResult, find_service, geometry::from_esri};
use crate::{
    admin::audit,
    auth::Principal,
    error::{Error, Result},
    features::store::{self, Edit},
    layers::{VectorSource, publish::WGS84, record},
    state::AppState,
};

const ROLLED_BACK: u16 = 1003;
const MAX_EDITS: usize = 10_000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/services/{name}/FeatureServer/applyEdits", post(apply_to_service))
        .route("/services/{name}/FeatureServer/0/applyEdits", post(apply_to_layer))
        .route("/services/{name}/FeatureServer/0/addFeatures", post(add_features))
        .route("/services/{name}/FeatureServer/0/updateFeatures", post(update_features))
        .route("/services/{name}/FeatureServer/0/deleteFeatures", post(delete_features))
}

/// Barcha amallarning parametrlari; Esri ularni JSON matni qilib formada yuboradi.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct EditForm {
    edits: String,
    adds: String,
    updates: String,
    deletes: String,
    features: String,
    object_ids: String,
    rollback_on_failure: String,
}

type FormResult = Result<Form<EditForm>, FormRejection>;

#[derive(Default)]
struct Batch {
    adds: Vec<Value>,
    updates: Vec<Value>,
    deletes: Vec<i64>,
}

/// Bitta obyekt ustidagi amal.
enum Change {
    Add(Value),
    Update(Value),
    Delete(i64),
}

impl Change {
    const fn action(&self) -> &'static str {
        match self {
            Self::Add(_) => "feature.create",
            Self::Update(_) => "feature.update",
            Self::Delete(_) => "feature.delete",
        }
    }
}

/// Amal natijasi: obyekt raqami (ma'lum bo'lsa) va xato.
struct Outcome {
    id: Option<i64>,
    error: Option<(u16, String)>,
}

impl Outcome {
    fn to_json(&self) -> Value {
        match &self.error {
            None => json!({ "objectId": self.id, "success": true }),
            Some((code, description)) => json!({
                "objectId": self.id.unwrap_or(-1),
                "success": false,
                "error": { "code": code, "description": description },
            }),
        }
    }
}

struct Results {
    adds: Vec<Value>,
    updates: Vec<Value>,
    deletes: Vec<Value>,
}

async fn apply_to_layer(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    form: FormResult,
) -> EsriResult {
    let Form(form) = form?;
    let batch = Batch {
        adds: features(&form.adds)?,
        updates: features(&form.updates)?,
        deletes: object_ids(&form.deletes)?,
    };
    let results = apply(&state, &principal, &name, batch, &form.rollback_on_failure).await?;
    Ok(Json(json!({
        "addResults": results.adds, "updateResults": results.updates, "deleteResults": results.deletes,
    })))
}

/// Butun servis uchun variant: `[{"id": 0, "adds": […], "updates": […], "deletes": […]}]`.
async fn apply_to_service(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    form: FormResult,
) -> EsriResult {
    #[derive(Deserialize)]
    struct LayerEdits {
        id: i64,
        #[serde(default)]
        adds: Vec<Value>,
        #[serde(default)]
        updates: Vec<Value>,
        #[serde(default)]
        deletes: Vec<i64>,
    }
    let Form(form) = form?;
    let layers: Vec<LayerEdits> = serde_json::from_str(&form.edits)
        .map_err(|error| Error::BadRequest(format!("edits noto'g'ri: {error}")))?;
    // Servisda bitta qatlam bor, shuning uchun ro'yxat ham bittadan oshmaydi.
    let [LayerEdits { id: 0, adds, updates, deletes }] = <[LayerEdits; 1]>::try_from(layers)
        .map_err(|_| Error::bad_request("bitta 0-qatlam tahriri kutiladi"))?
    else {
        return Err(Error::NotFound.into());
    };
    let batch = Batch { adds, updates, deletes };
    let results = apply(&state, &principal, &name, batch, &form.rollback_on_failure).await?;
    Ok(Json(json!([{
        "id": 0, "addResults": results.adds, "updateResults": results.updates, "deleteResults": results.deletes,
    }])))
}

async fn add_features(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    form: FormResult,
) -> EsriResult {
    let Form(form) = form?;
    let batch = Batch { adds: features(&form.features)?, ..Batch::default() };
    let results = apply(&state, &principal, &name, batch, &form.rollback_on_failure).await?;
    Ok(Json(json!({ "addResults": results.adds })))
}

async fn update_features(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    form: FormResult,
) -> EsriResult {
    let Form(form) = form?;
    let batch = Batch { updates: features(&form.features)?, ..Batch::default() };
    let results = apply(&state, &principal, &name, batch, &form.rollback_on_failure).await?;
    Ok(Json(json!({ "updateResults": results.updates })))
}

/// Faqat `objectIds` bo'yicha: `where` bilan ommaviy o'chirish ataylab qo'llanmaydi.
async fn delete_features(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    form: FormResult,
) -> EsriResult {
    let Form(form) = form?;
    let deletes = object_ids(&form.object_ids)?;
    if deletes.is_empty() {
        return Err(Error::bad_request("objectIds kerak").into());
    }
    let batch = Batch { deletes, ..Batch::default() };
    let results = apply(&state, &principal, &name, batch, &form.rollback_on_failure).await?;
    Ok(Json(json!({ "deleteResults": results.deletes })))
}

/// Hammasi bitta tranzaksiyada. `rollbackOnFailure=false` bo'lsa, faqat xato amallar bekor qilinadi.
async fn apply(
    state: &AppState,
    principal: &Principal,
    name: &str,
    batch: Batch,
    rollback_on_failure: &str,
) -> Result<Results> {
    let layer = find_service(state, principal, name).await?;
    let source = record::find_editable(&state.pool, principal, layer.id).await?;
    let Batch { adds, updates, deletes } = batch;
    let (add_count, update_count) = (adds.len(), updates.len());
    if add_count + update_count + deletes.len() > MAX_EDITS {
        return Err(Error::BadRequest(format!("bir so'rovda {MAX_EDITS} tadan ko'p tahrir bo'lmasin")));
    }
    let changes = adds
        .into_iter()
        .map(Change::Add)
        .chain(updates.into_iter().map(Change::Update))
        .chain(deletes.into_iter().map(Change::Delete));

    let mut transaction = state.pool.begin().await?;
    let mut outcomes = Vec::new();
    for change in changes {
        // Ichki tranzaksiya (SAVEPOINT): bitta xato qolgan amallarni buzmaydi.
        let mut savepoint = transaction.begin().await?;
        let action = change.action();
        let known_id = match &change {
            Change::Add(_) => None,
            Change::Update(feature) => object_id(&source, feature),
            Change::Delete(id) => Some(*id),
        };
        match change_feature(&mut savepoint, &source, change).await {
            Ok(id) => {
                let target = format!("{}/{id}", source.layer_name);
                audit::record(&mut *savepoint, principal.username(), action, &target).await?;
                savepoint.commit().await?;
                outcomes.push(Outcome { id: Some(id), error: None });
            }
            Err(error) => {
                savepoint.rollback().await?;
                let (status, message) = error.status_and_message();
                outcomes.push(Outcome { id: known_id, error: Some((status.as_u16(), message)) });
            }
        }
    }

    let failed = outcomes.iter().any(|outcome| outcome.error.is_some());
    if failed && !rollback_on_failure.eq_ignore_ascii_case("false") {
        transaction.rollback().await?;
        for outcome in &mut outcomes {
            outcome.error.get_or_insert_with(|| (ROLLED_BACK, "Operation rolled back.".into()));
        }
    } else {
        transaction.commit().await?;
    }
    let mut results = outcomes.iter().map(Outcome::to_json);
    Ok(Results {
        adds: results.by_ref().take(add_count).collect(),
        updates: results.by_ref().take(update_count).collect(),
        deletes: results.collect(),
    })
}

async fn change_feature(connection: &mut PgConnection, source: &VectorSource, change: Change) -> Result<i64> {
    match change {
        Change::Add(feature) => store::insert(connection, source, edit(source, &feature)?).await,
        Change::Update(feature) => {
            let id = object_id(source, &feature)
                .ok_or_else(|| Error::BadRequest(format!("`{}` atributi kerak", source.id_column)))?;
            store::update(connection, source, id, edit(source, &feature)?).await?;
            Ok(id)
        }
        Change::Delete(id) => store::delete(connection, source, id).await.map(|()| id),
    }
}

fn attributes(feature: &Value) -> Option<&Map<String, Value>> {
    feature.get("attributes")?.as_object()
}

fn object_id(source: &VectorSource, feature: &Value) -> Option<i64> {
    let (_, value) =
        attributes(feature)?.iter().find(|(name, _)| name.eq_ignore_ascii_case(&source.id_column))?;
    whole_number(value)
}

/// Esri mijozlari `Shape__Area` kabi o'z ustunlarini ham yuboradi: notanishlari tashlab ketiladi.
fn edit(source: &VectorSource, feature: &Value) -> Result<Edit> {
    let geometry = feature.get("geometry").filter(|geometry| !geometry.is_null());
    let mut properties = Map::new();
    for (name, value) in attributes(feature).into_iter().flatten() {
        let Some(field) = source.field(name) else { continue };
        let value = match field.kind {
            FieldType::Other => continue,
            // Butun son Double deb e'lon qilingan va `5.0` bo'lib kelishi mumkin.
            FieldType::Integer => whole_number(value).map_or_else(|| value.clone(), Value::from),
            _ => value.clone(),
        };
        properties.insert(name.clone(), value);
    }
    Ok(Edit { geometry: geometry.map(|geometry| from_esri(geometry, WGS84)).transpose()?, properties })
}

fn whole_number(value: &Value) -> Option<i64> {
    const MAX_EXACT: f64 = 9_007_199_254_740_992.0;
    value.as_i64().or_else(|| {
        let number = value.as_f64()?;
        (number.fract() == 0.0 && number.abs() <= MAX_EXACT).then_some(number as i64)
    })
}

fn features(text: &str) -> Result<Vec<Value>> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(text)
        .map_err(|error| Error::BadRequest(format!("obyektlar ro'yxati noto'g'ri: {error}")))
}

/// `1,2,3` yoki `[1,2,3]`.
fn object_ids(text: &str) -> Result<Vec<i64>> {
    let text = text.trim().trim_start_matches('[').trim_end_matches(']');
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|id| id.trim().parse().map_err(|_| Error::bad_request("objectIds noto'g'ri")))
        .collect()
}
