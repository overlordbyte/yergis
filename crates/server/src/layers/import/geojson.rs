//! `GeoJSON`: ustun turlari ma'lumotdan aniqlanadi. Boshqa formatlar ham nomlarni shu yerda moslaydi.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{Map, Value};
use yergis_core::{Field, FieldType, GeometryKind};

use super::{Dataset, Geometry, Row, storage_kind};
use crate::{
    error::{Error, Result},
    layers::publish::{GEOM_COLUMN, ID_COLUMN, WGS84},
};

const MAX_NAME_BYTES: usize = 55;

#[derive(Deserialize)]
struct GeoJson {
    #[serde(rename = "type")]
    kind: String,
    features: Vec<InputFeature>,
}

#[derive(Deserialize)]
struct InputFeature {
    geometry: Option<Value>,
    #[serde(default)]
    properties: Option<Map<String, Value>>,
}

pub fn read(bytes: &[u8]) -> Result<Dataset> {
    let unreadable = "fayl o'qilmadi: GeoJSON, GeoPackage yoki zip ichidagi Shapefile kerak";
    let mut data: GeoJson = serde_json::from_slice(bytes)
        .map_err(|error| Error::BadRequest(format!("{unreadable} ({error})")))?;
    if data.kind != "FeatureCollection" {
        return Err(Error::bad_request("GeoJSON FeatureCollection kerak"));
    }
    let kind = common_kind(&data.features);
    let fields = normalize(&mut data.features);
    let rows = data
        .features
        .into_iter()
        .map(|feature| Row {
            geometry: feature.geometry.filter(Value::is_object).map_or(Geometry::Missing, Geometry::GeoJson),
            properties: feature.properties.unwrap_or_default(),
        })
        .collect();
    Ok(Dataset { name: "GeoJSON".into(), kind, fields, srid: Some(WGS84), rows })
}

fn common_kind(features: &[InputFeature]) -> GeometryKind {
    let mut kinds = features
        .iter()
        .filter_map(|feature| feature.geometry.as_ref()?.get("type")?.as_str())
        .map(storage_kind);
    let Some(first) = kinds.next() else {
        return GeometryKind::Mixed;
    };
    if kinds.all(|kind| kind == first) { first } else { GeometryKind::Mixed }
}

/// Fayldagi nomlardan takrorlanmas ustun nomlari.
pub fn column_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut used = reserved();
    names
        .map(|name| {
            let column = column_name(name, &used);
            used.insert(column.clone());
            column
        })
        .collect()
}

fn reserved() -> HashSet<String> {
    HashSet::from([ID_COLUMN.to_owned(), GEOM_COLUMN.to_owned()])
}

/// Xossa nomlarini ustun nomiga moslaydi va har biri uchun tur tanlaydi.
fn normalize(features: &mut [InputFeature]) -> Vec<Field> {
    let mut columns: HashMap<String, String> = HashMap::new();
    let mut used = reserved();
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
