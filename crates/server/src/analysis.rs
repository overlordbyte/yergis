//! Fazoviy tahlil: natija doim yangi qatlam bo'ladi, manba o'zgarmaydi.

use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    http::StatusCode,
    routing::post,
};
use yergis_core::{AnalysisRequest, Capability, Field, FieldType, GeometryKind, Layer, Operation};

use crate::{
    admin::audit,
    auth::Principal,
    error::{Error, Result},
    features::store::cast_field,
    layers::{
        VectorSource,
        publish::{self, Data, GEOM_COLUMN, Registration},
        record,
    },
    sql::ident,
    state::AppState,
};

const MAX_BUFFER_METERS: f64 = 1_000_000.0;
const TIME_LIMIT: &str = "SET LOCAL statement_timeout = '5min'";

pub fn routes() -> Router<AppState> {
    Router::new().route("/analysis", post(run))
}

/// Bajarishga tayyor amal.
struct Plan {
    geometry: GeometryKind,
    /// Natijada manba atributlari saqlanadimi.
    keep_fields: bool,
    /// `FROM` dan boshlab, `s` – manba jadvali; WGS84 geometriya `geometry_sql` da.
    from_sql: String,
    geometry_sql: String,
    /// `geometry_sql` ichidagi `$1`.
    parameter: Option<f64>,
}

fn wgs84(source: &VectorSource, alias: &str) -> String {
    format!("ST_Transform(ST_Force2D({alias}.{}), 4326)", ident(&source.geom_column))
}

fn plan(source: &VectorSource, operation: &Operation, other: Option<&VectorSource>) -> Result<Plan> {
    let geom = wgs84(source, "s");
    let from = format!("FROM {} s", source.table_sql());
    let plan = match (operation, other) {
        (Operation::Buffer { meters }, _) => {
            if !(meters.is_finite() && *meters > 0.0 && *meters <= MAX_BUFFER_METERS) {
                return Err(Error::bad_request("bufer masofasi 0 dan katta va 1000 km dan oshmasin"));
            }
            Plan {
                geometry: GeometryKind::Polygon,
                keep_fields: true,
                from_sql: from,
                geometry_sql: format!("ST_Multi(ST_Buffer({geom}::geography, $1)::geometry)"),
                parameter: Some(*meters),
            }
        }
        (Operation::Centroid, _) => Plan {
            geometry: GeometryKind::Point,
            keep_fields: true,
            from_sql: from,
            geometry_sql: format!("ST_Centroid({geom})"),
            parameter: None,
        },
        (Operation::ConvexHull, _) => Plan {
            geometry: GeometryKind::Polygon,
            keep_fields: false,
            from_sql: from,
            geometry_sql: format!("ST_Multi(ST_CollectionExtract(ST_ConvexHull(ST_Collect({geom})), 3))"),
            parameter: None,
        },
        (Operation::Dissolve, _) if source.kind() == GeometryKind::Polygon => Plan {
            geometry: GeometryKind::Polygon,
            keep_fields: false,
            from_sql: from,
            geometry_sql: format!("ST_Multi(ST_CollectionExtract(ST_Union(ST_MakeValid({geom})), 3))"),
            parameter: None,
        },
        (Operation::Dissolve, _) => {
            return Err(Error::bad_request("birlashtirish faqat poligon qatlamda ishlaydi"));
        }
        (Operation::Intersection { .. }, Some(other)) => {
            let dimension = match source.kind() {
                GeometryKind::Point => 1,
                GeometryKind::Line => 2,
                GeometryKind::Polygon => 3,
                GeometryKind::Mixed => {
                    return Err(Error::bad_request("aralash geometriyali qatlamni kesib bo'lmaydi"));
                }
            };
            let clipped = format!(
                "ST_CollectionExtract(ST_Intersection(ST_MakeValid({geom}), ST_MakeValid({})), {dimension})",
                wgs84(other, "o")
            );
            Plan {
                // Nuqtaning o'zi bilan kesishmasi Point, lekin MultiPoint ham chiqishi mumkin.
                geometry: if dimension == 1 { GeometryKind::Mixed } else { source.kind() },
                keep_fields: true,
                from_sql: format!(
                    "{from} JOIN {} o ON ST_Intersects(s.{}, ST_Transform(o.{}, {}))",
                    other.table_sql(),
                    ident(&source.geom_column),
                    ident(&other.geom_column),
                    source.srid,
                ),
                geometry_sql: if dimension == 1 { clipped } else { format!("ST_Multi({clipped})") },
                parameter: None,
            }
        }
        (Operation::Intersection { .. }, None) => return Err(Error::NotFound),
    };
    Ok(plan)
}

async fn run(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<AnalysisRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<Layer>)> {
    principal.require(Capability::ManageLayers)?;
    let Json(request) = body?;
    let pool = &state.pool;
    let source = record::find(pool, &principal, request.layer_id).await?.source(pool).await?;
    let other = match request.operation {
        Operation::Intersection { with } => {
            Some(record::find(pool, &principal, with).await?.source(pool).await?)
        }
        _ => None,
    };
    let plan = plan(&source, &request.operation, other.as_ref())?;
    let fields = if plan.keep_fields { output_fields(&source) } else { Vec::new() };

    let mut transaction = pool.begin().await?;
    sqlx::query(TIME_LIMIT).execute(&mut *transaction).await?;
    let table = publish::create_table(&mut transaction, &request.title, plan.geometry, &fields).await?;
    let names: String = fields.iter().map(|field| format!("{}, ", ident(&field.name))).collect();
    let values: String =
        fields.iter().map(|field| format!("{}, ", cast_field("s", &field.name, field.kind))).collect();
    let sql = format!(
        "INSERT INTO {table} ({names}{geom})
         SELECT * FROM (SELECT {values}{geometry} AS __geom {from}) r
         WHERE __geom IS NOT NULL AND NOT ST_IsEmpty(__geom)",
        table = table.table_sql(),
        geom = ident(GEOM_COLUMN),
        geometry = plan.geometry_sql,
        from = plan.from_sql,
    );
    let mut query = sqlx::query(&sql);
    if let Some(parameter) = plan.parameter {
        query = query.bind(parameter);
    }
    if query.execute(&mut *transaction).await?.rows_affected() == 0 {
        return Err(Error::bad_request("natija bo'sh chiqdi, qatlam yaratilmadi"));
    }
    let registration = Registration {
        title: &request.title,
        parent_id: None,
        editable: true,
        data: Data::Table(table.reference()),
    };
    let id = publish::register(&mut transaction, registration).await?;
    audit::record(&mut *transaction, principal.username(), "analysis.run", &request.title).await?;
    transaction.commit().await?;

    let layer = record::find(pool, &principal, id).await?.into_layer(&principal);
    Ok((StatusCode::CREATED, Json(layer)))
}

/// Xizmat ustunlari nomi bilan to'qnashadigan atributlar tashlab ketiladi.
fn output_fields(source: &VectorSource) -> Vec<Field> {
    let reserved = [publish::ID_COLUMN, GEOM_COLUMN];
    source
        .fields
        .iter()
        .filter(|field| !reserved.contains(&field.name.as_str()))
        .map(|field| match field.kind {
            FieldType::Other => Field { name: field.name.clone(), kind: FieldType::Text },
            _ => field.clone(),
        })
        .collect()
}
