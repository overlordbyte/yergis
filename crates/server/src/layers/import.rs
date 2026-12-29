//! `GeoJSON` importi: ustun turlari ma'lumotdan aniqlanadi.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Map, Value};
use sqlx::{PgConnection, types::Json};
use yergis_core::{Field, FieldType, GeometryKind};

use super::publish::{GEOM_COLUMN, ID_COLUMN, NewTable, create_table};
use crate::{
    error::{Error, Result},
    sql::ident,
};

const MAX_NAME_BYTES: usize = 55;

#[derive(Deserialize)]
pub struct GeoJson {
    #[serde(rename = "type")]
    kind: String,
    features: Vec<InputFeature>,
}

#[derive(Deserialize, serde::Serialize)]
struct InputFeature {
    geometry: Option<Value>,
    #[serde(default)]
    properties: Option<Map<String, Value>>,
}

pub async fn import(connection: &mut PgConnection, title: &str, mut data: GeoJson) -> Result<NewTable> {
    if data.kind != "FeatureCollection" || data.features.is_empty() {
        return Err(Error::bad_request("bo'sh bo'lmagan GeoJSON FeatureCollection kerak"));
    }
    let kind = common_kind(&data.features);
    let fields = normalize(&mut data.features);
    let table = create_table(connection, title, kind, &fields).await?;

    let names: Vec<String> = fields.iter().map(|field| ident(&field.name)).collect();
    let columns: String = names.iter().map(|name| format!("{name}, ")).collect();
    let values: String = names.iter().map(|name| format!("r.{name}, ")).collect();
    let geometry = "ST_Force2D(ST_SetSRID(ST_GeomFromGeoJSON(f -> 'geometry'), 4326))";
    let geometry = match kind {
        GeometryKind::Line | GeometryKind::Polygon => format!("ST_Multi({geometry})"),
        GeometryKind::Point | GeometryKind::Mixed => geometry.to_owned(),
    };
    let table_sql = table.table_sql();
    sqlx::query(&format!(
        "INSERT INTO {table_sql} ({columns}{geom})
         SELECT {values}CASE WHEN jsonb_typeof(f -> 'geometry') = 'object' THEN {geometry} END
         FROM jsonb_array_elements($1) f,
              jsonb_populate_record(NULL::{table_sql}, f -> 'properties') r",
        geom = ident(GEOM_COLUMN),
    ))
    .bind(Json(&data.features))
    .execute(&mut *connection)
    .await?;
    sqlx::query(&format!("ANALYZE {table_sql}")).execute(connection).await?;
    Ok(table)
}

fn common_kind(features: &[InputFeature]) -> GeometryKind {
    let types: Vec<&str> =
        features.iter().filter_map(|feature| feature.geometry.as_ref()?.get("type")?.as_str()).collect();
    let mut kinds = types.iter().map(|name| GeometryKind::from_type_name(name));
    let Some(first) = kinds.next() else {
        return GeometryKind::Mixed;
    };
    let uniform = kinds.all(|kind| kind == first);
    // MultiPoint `POINT` ustuniga sig'maydi.
    if uniform && !types.contains(&"MultiPoint") { first } else { GeometryKind::Mixed }
}

/// Xossa nomlarini ustun nomiga moslaydi va har biri uchun tur tanlaydi.
fn normalize(features: &mut [InputFeature]) -> Vec<Field> {
    let mut columns: HashMap<String, String> = HashMap::new();
    let mut used = HashSet::from([ID_COLUMN.to_owned(), GEOM_COLUMN.to_owned()]);
    let mut order = Vec::new();
    let mut types: HashMap<String, Option<FieldType>> = HashMap::new();

    for feature in features {
        let properties = feature.properties.take().unwrap_or_default();
        let mut renamed = Map::new();
        for (name, value) in properties {
            let column = columns
                .entry(name)
                .or_insert_with_key(|name| {
                    let column = column_name(name, &used);
                    used.insert(column.clone());
                    order.push(column.clone());
                    column
                })
                .clone();
            let seen = types.entry(column.clone()).or_default();
            *seen = merge(*seen, value_type(&value));
            renamed.insert(column, value);
        }
        feature.properties = Some(renamed);
    }
    order
        .into_iter()
        .map(|name| {
            let kind = types.get(&name).copied().flatten().unwrap_or(FieldType::Text);
            Field { name, kind }
        })
        .collect()
}

fn column_name(name: &str, used: &HashSet<String>) -> String {
    let mut base: String = name.trim().replace('\0', "");
    while base.len() > MAX_NAME_BYTES {
        base.pop();
    }
    if base.is_empty() {
        base.push_str("ustun");
    }
    let mut candidate = base.clone();
    for suffix in 2.. {
        if !used.contains(&candidate) {
            break;
        }
        candidate = format!("{base}_{suffix}");
    }
    candidate
}

fn value_type(value: &Value) -> Option<FieldType> {
    match value {
        Value::Null => None,
        Value::Bool(_) => Some(FieldType::Boolean),
        Value::Number(number) if number.is_i64() => Some(FieldType::Integer),
        Value::Number(_) => Some(FieldType::Real),
        _ => Some(FieldType::Text),
    }
}

fn merge(seen: Option<FieldType>, next: Option<FieldType>) -> Option<FieldType> {
    match (seen, next) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(a), Some(b)) if a.is_numeric() && b.is_numeric() => Some(FieldType::Real),
        (Some(_), Some(_)) => Some(FieldType::Text),
        (seen, next) => seen.or(next),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn features(properties: &[Value]) -> Vec<InputFeature> {
        properties
            .iter()
            .map(|value| InputFeature { geometry: None, properties: value.as_object().cloned() })
            .collect()
    }

    #[test]
    fn types_are_widened() {
        let mut input =
            features(&[json!({"a": 1, "b": 1, "c": null}), json!({"a": 2.5, "b": "x", "c": true})]);
        let kinds: Vec<_> = normalize(&mut input).into_iter().map(|field| field.kind).collect();
        assert_eq!(kinds, [FieldType::Real, FieldType::Text, FieldType::Boolean]);
    }

    #[test]
    fn reserved_names_are_renamed() {
        let mut input = features(&[json!({"fid": 7, "geom": "x"})]);
        let names: Vec<_> = normalize(&mut input).into_iter().map(|field| field.name).collect();
        assert_eq!(names, ["fid_2", "geom_2"]);
        assert_eq!(input[0].properties.as_ref().and_then(|p| p.get("fid_2")), Some(&json!(7)));
    }
}
