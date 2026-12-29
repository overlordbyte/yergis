//! `query` amali: filtrlash, saralash, sahifalash va statistika.

use axum::{
    Form, Json,
    extract::{Path, State, rejection::FormRejection},
};
use serde::Deserialize;
use serde_json::{Value, json};
use yergis_core::{Field, FieldType};

use super::{
    EsriResult, PAGE_SIZE, esri_attributes, esri_envelope, esri_feature, esri_field, esri_fields,
    find_service,
    geometry::{parse_area, parse_distance, parse_relation, parse_srid},
    geometry_type, spatial_reference,
};
use crate::{
    auth::Principal,
    error::{Error, Result},
    features::{
        filter::Filter,
        store::{self, MAX_PAGE, Order, Relation, Selection},
        summary::{Function, Statistic, summarize},
    },
    layers::{VectorSource, publish::WGS84},
    state::AppState,
};

#[derive(Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QueryParameters {
    f: String,
    #[serde(rename = "where")]
    filter: String,
    object_ids: String,
    geometry: String,
    #[serde(rename = "inSR")]
    in_sr: String,
    #[serde(rename = "outSR")]
    out_sr: String,
    out_fields: String,
    return_geometry: String,
    return_count_only: String,
    return_ids_only: String,
    return_extent_only: String,
    return_distinct_values: String,
    order_by_fields: String,
    group_by_fields_for_statistics: String,
    out_statistics: String,
    having: String,
    spatial_rel: String,
    distance: String,
    units: String,
    result_offset: String,
    result_record_count: String,
}

impl Default for QueryParameters {
    fn default() -> Self {
        let empty = String::new;
        Self {
            f: "json".into(),
            filter: empty(),
            object_ids: empty(),
            geometry: empty(),
            in_sr: empty(),
            out_sr: empty(),
            out_fields: empty(),
            return_geometry: "true".into(),
            return_count_only: empty(),
            return_ids_only: empty(),
            return_extent_only: empty(),
            return_distinct_values: empty(),
            order_by_fields: empty(),
            group_by_fields_for_statistics: empty(),
            out_statistics: empty(),
            having: empty(),
            spatial_rel: empty(),
            distance: empty(),
            units: empty(),
            result_offset: empty(),
            result_record_count: empty(),
        }
    }
}

impl QueryParameters {
    fn selection(&self, source: &VectorSource) -> Result<Selection> {
        let mut searchable = source.fields.clone();
        searchable.push(id_column(source));
        let filter = self.filter.trim();
        let ids: Option<Vec<i64>> = match self.object_ids.trim() {
            "" => None,
            text => Some(
                text.split(',')
                    .map(|id| id.trim().parse().map_err(|_| Error::bad_request("objectIds noto'g'ri")))
                    .collect::<Result<_>>()?,
            ),
        };
        let relation = match parse_distance(&self.distance, &self.units)? {
            Some(meters) => Relation::Near(meters),
            None => parse_relation(&self.spatial_rel)?,
        };
        let area = parse_area(&self.geometry, &self.in_sr)?;
        let (bbox, shape) = area.map_or((None, None), |area| area.into_conditions(relation));
        let page = parse_number(&self.result_record_count)?.unwrap_or(PAGE_SIZE);
        Ok(Selection {
            bbox,
            shape,
            filter: if filter.is_empty() { None } else { Some(Filter::parse(filter, &searchable)?) },
            ids,
            order: Vec::new(),
            // Keyingi sahifa bor-yo'qligini bilish uchun bitta ortiq so'raladi.
            limit: page.clamp(1, PAGE_SIZE.min(MAX_PAGE - 1)) + 1,
            offset: parse_number(&self.result_offset)?.unwrap_or(0),
            output_srid: parse_srid(&self.out_sr)?.unwrap_or(WGS84),
        })
    }

    /// Bo'sh `outFields` – faqat identifikator, `*` – hammasi.
    fn fields(&self, source: &VectorSource) -> Vec<Field> {
        let requested: Vec<&str> = self.out_fields.split(',').map(str::trim).collect();
        let all = requested.contains(&"*");
        source
            .fields
            .iter()
            .filter(|field| all || requested.contains(&field.name.as_str()))
            .cloned()
            .collect()
    }

    /// Statistika yoki takrorlanmas qiymatlar so'ralgan bo'lsa.
    fn summary(&self, source: &VectorSource) -> Result<Option<Summary>> {
        // E'tiborsiz qoldirilgan shart noto'g'ri natija bo'lib ko'rinardi.
        if !self.having.trim().is_empty() {
            return Err(Error::bad_request("having qo'llanmaydi"));
        }
        let definitions = self.out_statistics.trim();
        if definitions.is_empty() {
            let is_distinct = is_true(&self.return_distinct_values);
            return Ok(is_distinct.then(|| Summary { groups: self.fields(source), statistics: Vec::new() }));
        }
        let definitions: Vec<Definition> =
            serde_json::from_str(definitions).map_err(|_| Error::bad_request("outStatistics noto'g'ri"))?;
        let mut fields = source.fields.clone();
        fields.push(id_column(source));
        let statistics =
            definitions.into_iter().map(|definition| definition.parse(&fields)).collect::<Result<_>>()?;
        let groups = names(&self.group_by_fields_for_statistics)
            .map(|name| find_field(&fields, name).cloned())
            .collect::<Result<_>>()?;
        Ok(Some(Summary { groups, statistics }))
    }
}

struct Summary {
    groups: Vec<Field>,
    statistics: Vec<Statistic>,
}

impl Summary {
    fn outputs(&self) -> Vec<Field> {
        self.groups.iter().cloned().chain(self.statistics.iter().map(Statistic::output)).collect()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    statistic_type: String,
    on_statistic_field: String,
    #[serde(default)]
    out_statistic_field_name: String,
}

impl Definition {
    fn parse(self, fields: &[Field]) -> Result<Statistic> {
        let kind = self.statistic_type.to_lowercase();
        let function = match kind.as_str() {
            "count" => Function::Count,
            "sum" => Function::Sum,
            "min" => Function::Min,
            "max" => Function::Max,
            "avg" => Function::Average,
            "stddev" => Function::Deviation,
            "var" => Function::Variance,
            _ => return Err(Error::bad_request(format!("`{kind}` statistikasi qo'llanmaydi"))),
        };
        let field = find_field(fields, &self.on_statistic_field)?.clone();
        let alias = match self.out_statistic_field_name.trim() {
            "" => format!("{kind}_{}", field.name),
            alias => alias.to_owned(),
        };
        Ok(Statistic { function, field, alias })
    }
}

fn id_column(source: &VectorSource) -> Field {
    Field { name: source.id_column.clone(), kind: FieldType::Integer }
}

fn names(list: &str) -> impl Iterator<Item = &str> {
    list.split(',').map(str::trim).filter(|name| !name.is_empty())
}

/// Esri mijozlari nomni ba'zan boshqa registrda yuboradi.
fn find_field<'a>(fields: &'a [Field], name: &str) -> Result<&'a Field> {
    let name = name.trim().trim_matches('"');
    fields
        .iter()
        .find(|field| field.name == name)
        .or_else(|| fields.iter().find(|field| field.name.eq_ignore_ascii_case(name)))
        .ok_or_else(|| Error::bad_request(format!("`{name}` ustuni yo'q")))
}

/// `aholi DESC, nomi`.
fn parse_order(text: &str, fields: &[Field]) -> Result<Vec<Order>> {
    names(text)
        .map(|part| {
            let (name, descending) = match part.rsplit_once(char::is_whitespace) {
                Some((name, word)) if word.eq_ignore_ascii_case("desc") => (name, true),
                Some((name, word)) if word.eq_ignore_ascii_case("asc") => (name, false),
                _ => (part, false),
            };
            Ok(Order { column: find_field(fields, name)?.name.clone(), descending })
        })
        .collect()
}

pub async fn run(
    State(state): State<AppState>,
    principal: Principal,
    Path(name): Path<String>,
    parameters: Result<Form<QueryParameters>, FormRejection>,
) -> EsriResult {
    let Form(parameters) = parameters?;
    let source = find_service(&state, &principal, &name).await?.source(&state.pool).await?;
    let mut selection = parameters.selection(&source)?;
    let geojson = parameters.f.eq_ignore_ascii_case("geojson");
    if geojson {
        selection.output_srid = WGS84;
    }

    if is_true(&parameters.return_count_only) {
        return Ok(Json(json!({ "count": store::count(&state.pool, &source, &selection).await? })));
    }
    if is_true(&parameters.return_ids_only) {
        let ids = store::select_ids(&state.pool, &source, &selection).await?;
        return Ok(Json(json!({ "objectIdFieldName": source.id_column, "objectIds": ids })));
    }

    if is_true(&parameters.return_extent_only) {
        let extent = store::selected_extent(&state.pool, &source, &selection).await?;
        let count = store::count(&state.pool, &source, &selection).await?;
        return Ok(Json(json!({ "count": count, "extent": esri_envelope(extent, selection.output_srid) })));
    }
    if let Some(summary) = parameters.summary(&source)? {
        let outputs = summary.outputs();
        selection.order = parse_order(&parameters.order_by_fields, &outputs)?;
        let page = usize::try_from(selection.limit - 1).unwrap_or(usize::MAX);
        let mut rows =
            summarize(&state.pool, &source, &selection, &summary.groups, &summary.statistics).await?;
        let exceeded = rows.len() > page;
        rows.truncate(page);
        let features: Vec<Value> =
            rows.into_iter().map(|row| json!({ "attributes": esri_attributes(row) })).collect();
        return Ok(Json(json!({
            "fields": outputs.iter().map(esri_field).collect::<Vec<_>>(),
            "exceededTransferLimit": exceeded,
            "features": features,
        })));
    }
    let mut sortable = source.fields.clone();
    sortable.push(id_column(&source));
    selection.order = parse_order(&parameters.order_by_fields, &sortable)?;

    let mut features = store::select(&state.pool, &source, &selection).await?;
    let page = usize::try_from(selection.limit - 1).unwrap_or(usize::MAX);
    let exceeded = features.len() > page;
    features.truncate(page);
    let fields = parameters.fields(&source);
    let with_geometry = !parameters.return_geometry.eq_ignore_ascii_case("false");
    for feature in &mut features {
        feature.properties.retain(|name, _| fields.iter().any(|field| field.name == *name));
        if let Some(id) = feature.id {
            feature.properties.insert(source.id_column.clone(), id.into());
        }
        if !with_geometry {
            feature.geometry = Value::Null;
        }
    }

    if geojson {
        return Ok(Json(json!({
            "type": "FeatureCollection",
            "features": features,
            "properties": { "exceededTransferLimit": exceeded },
        })));
    }
    let features: Vec<Value> = features.into_iter().map(esri_feature).collect();
    Ok(Json(json!({
        "objectIdFieldName": source.id_column,
        "geometryType": geometry_type(source.kind()),
        "spatialReference": spatial_reference(selection.output_srid),
        "fields": esri_fields(&source, &fields),
        "exceededTransferLimit": exceeded,
        "features": features,
    })))
}

fn is_true(text: &str) -> bool {
    text.eq_ignore_ascii_case("true")
}

fn parse_number(text: &str) -> Result<Option<i64>> {
    match text.trim() {
        "" => Ok(None),
        text => text.parse().map(Some).map_err(|_| Error::bad_request("son kutilgan edi")),
    }
}
