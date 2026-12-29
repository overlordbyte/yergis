//! Esri JSON va `GeoJSON` geometriyalari o'rtasida o'girish.

use serde_json::{Value, json};

use crate::{
    error::{Error, Result},
    features::store::{BoundingBox, Relation, Shape},
    layers::publish::{WEB_MERCATOR, WGS84},
    rings::{Ring, assemble, signed_area},
};

/// So'rovdagi fazoviy filtr.
pub enum Area {
    Envelope(BoundingBox),
    Shape(Shape),
}

/// Esri'da munosabat so'rov shakliga nisbatan aytiladi: `Contains` – shakl obyektni o'z ichiga oladi.
pub fn parse_relation(text: &str) -> Result<Relation> {
    Ok(match text.trim() {
        ""
        | "esriSpatialRelIntersects"
        | "esriSpatialRelEnvelopeIntersects"
        | "esriSpatialRelIndexIntersects" => Relation::Intersects,
        "esriSpatialRelContains" => Relation::Inside,
        "esriSpatialRelWithin" => Relation::Covers,
        "esriSpatialRelTouches" => Relation::Touches,
        "esriSpatialRelCrosses" => Relation::Crosses,
        "esriSpatialRelOverlaps" => Relation::Overlaps,
        other => return Err(Error::bad_request(format!("`{other}` munosabati qo'llanmaydi"))),
    })
}

/// So'rovdagi masofa, metrda.
pub fn parse_distance(distance: &str, units: &str) -> Result<Option<f64>> {
    let distance = distance.trim();
    if distance.is_empty() {
        return Ok(None);
    }
    let factor = match units.trim() {
        "" | "esriSRUnit_Meter" => 1.0,
        "esriSRUnit_Kilometer" => 1000.0,
        "esriSRUnit_Foot" => 0.3048,
        "esriSRUnit_StatuteMile" => 1609.344,
        "esriSRUnit_NauticalMile" | "esriSRUnit_USNauticalMile" => 1852.0,
        other => return Err(Error::bad_request(format!("`{other}` birligi qo'llanmaydi"))),
    };
    let number = distance.parse::<f64>().ok().filter(|number| number.is_finite() && *number >= 0.0);
    let meters = number.ok_or_else(|| Error::bad_request("distance manfiy bo'lmagan son bo'lsin"))? * factor;
    Ok(Some(meters).filter(|meters| *meters > 0.0))
}

impl Area {
    /// To'rtburchak bilan oddiy kesishish indeksga to'g'ridan-to'g'ri tushadi, qolganlari shakl orqali.
    pub fn into_conditions(self, relation: Relation) -> (Option<BoundingBox>, Option<(Shape, Relation)>) {
        match self {
            Self::Envelope(bbox) if relation == Relation::Intersects => (Some(bbox), None),
            Self::Envelope(BoundingBox { corners: [west, south, east, north], srid }) => {
                let geojson = if west >= east && south >= north {
                    json!({ "type": "Point", "coordinates": [west, south] })
                } else {
                    json!({ "type": "Polygon", "coordinates": [
                        [[west, south], [east, south], [east, north], [west, north], [west, south]]
                    ]})
                };
                (None, Some((Shape { geojson, srid }, relation)))
            }
            Self::Shape(shape) => (None, Some((shape, relation))),
        }
    }
}

/// `3857`, `102100` yoki `{"wkid": 102100}`.
pub fn parse_srid(text: &str) -> Result<Option<i32>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let value: Value =
        serde_json::from_str(text).map_err(|_| Error::bad_request("koordinata tizimi noto'g'ri"))?;
    match value.as_i64().or_else(|| value.get("wkid")?.as_i64()) {
        Some(4326) => Ok(Some(WGS84)),
        Some(3857 | 102_100 | 102_113 | 900_913) => Ok(Some(WEB_MERCATOR)),
        _ => Err(Error::bad_request("faqat 4326 va 3857 koordinata tizimlari qo'llanadi")),
    }
}

/// `xmin,ymin,xmax,ymax`, `x,y` yoki Esri JSON.
pub fn parse_area(text: &str, in_sr: &str) -> Result<Option<Area>> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let srid = parse_srid(in_sr)?.unwrap_or(WGS84);
    if !text.starts_with('{') {
        let is_point = text.split(',').count() == 2;
        let corners = if is_point { format!("{text},{text}") } else { text.to_owned() };
        return BoundingBox::parse(&corners, srid).map(|bbox| Some(Area::Envelope(bbox)));
    }
    let value: Value = serde_json::from_str(text).map_err(|_| Error::bad_request("geometry JSON emas"))?;
    if value.get("xmin").is_none() {
        return from_esri(&value, srid).map(|shape| Some(Area::Shape(shape)));
    }
    let corner = |name: &str| {
        value.get(name).and_then(Value::as_f64).ok_or_else(|| Error::bad_request("envelope to'liq emas"))
    };
    let corners = [corner("xmin")?, corner("ymin")?, corner("xmax")?, corner("ymax")?];
    Ok(Some(Area::Envelope(BoundingBox { corners, srid: own_srid(&value)?.unwrap_or(srid) })))
}

fn own_srid(geometry: &Value) -> Result<Option<i32>> {
    match geometry.get("spatialReference") {
        Some(reference) if !reference.is_null() => parse_srid(&reference.to_string()),
        _ => Ok(None),
    }
}

/// Bir qismli shakl oddiy turda (`Polygon`, `LineString`) chiqadi: u ikkala turdagi ustunga ham sig'adi.
pub fn from_esri(geometry: &Value, default_srid: i32) -> Result<Shape> {
    let geojson =
        to_geojson(geometry).ok_or_else(|| Error::bad_request("geometriya bo'sh yoki tushunarsiz"))?;
    Ok(Shape { geojson, srid: own_srid(geometry)?.unwrap_or(default_srid) })
}

fn to_geojson(geometry: &Value) -> Option<Value> {
    if let (Some(x), Some(y)) = (geometry.get("x"), geometry.get("y")) {
        return Some(json!({ "type": "Point", "coordinates": [x.as_f64()?, y.as_f64()?] }));
    }
    if let Some(points) = geometry.get("points") {
        return Some(json!({ "type": "MultiPoint", "coordinates": ring(points)? }));
    }
    if let Some(paths) = geometry.get("paths") {
        let mut paths = rings(paths)?;
        return match paths.len() {
            0 => None,
            1 => Some(json!({ "type": "LineString", "coordinates": paths.remove(0) })),
            _ => Some(json!({ "type": "MultiLineString", "coordinates": paths })),
        };
    }
    assemble(rings(geometry.get("rings")?)?)
}

fn rings(value: &Value) -> Option<Vec<Ring>> {
    value.as_array()?.iter().map(ring).collect()
}

/// Z va M qiymatlari tashlab ketiladi.
fn ring(value: &Value) -> Option<Ring> {
    value.as_array()?.iter().map(|point| Some([point.get(0)?.as_f64()?, point.get(1)?.as_f64()?])).collect()
}

pub fn to_esri(geometry: &Value) -> Option<Value> {
    let coordinates = geometry.get("coordinates")?;
    let esri = match geometry.get("type")?.as_str()? {
        "Point" => json!({ "x": coordinates.get(0)?, "y": coordinates.get(1)? }),
        "MultiPoint" => json!({ "points": coordinates }),
        "LineString" => json!({ "paths": [coordinates] }),
        "MultiLineString" => json!({ "paths": coordinates }),
        "Polygon" => json!({ "rings": esri_rings(coordinates)? }),
        "MultiPolygon" => {
            let rings: Option<Vec<Vec<Value>>> = coordinates.as_array()?.iter().map(esri_rings).collect();
            json!({ "rings": rings?.concat() })
        }
        _ => return None,
    };
    Some(esri)
}

/// Esri tashqi halqani soat yo'nalishida, teshiklarni teskari yo'nalishda kutadi.
fn esri_rings(polygon: &Value) -> Option<Vec<Value>> {
    polygon
        .as_array()?
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let mut points = ring(value)?;
            let is_outer = index == 0;
            if (signed_area(&points) < 0.0) != is_outer {
                points.reverse();
            }
            Some(json!(points))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn polygons_survive_a_round_trip() {
        let outer = json!([[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0], [0.0, 0.0]]);
        let hole = json!([[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0], [1.0, 1.0]]);
        let geojson = json!({ "type": "Polygon", "coordinates": [outer, hole] });
        let esri = to_esri(&geojson).unwrap_or_default();
        let clockwise = json!([[0.0, 0.0], [0.0, 4.0], [4.0, 4.0], [4.0, 0.0], [0.0, 0.0]]);
        assert_eq!(esri["rings"], json!([clockwise, hole]));
        let back = from_esri(&esri, WGS84).map(|shape| shape.geojson["coordinates"].clone());
        assert_eq!(back.ok(), Some(json!([clockwise, hole])));
    }

    #[test]
    fn areas_and_references_are_parsed() {
        let bbox = |text: &str| match parse_area(text, "") {
            Ok(Some(Area::Envelope(bbox))) => Some(bbox),
            _ => None,
        };
        let text = r#"{"xmin":1,"ymin":2,"xmax":3,"ymax":4,"spatialReference":{"wkid":102100}}"#;
        assert_eq!(bbox(text), Some(BoundingBox { corners: [1.0, 2.0, 3.0, 4.0], srid: WEB_MERCATOR }));
        assert_eq!(bbox("5,6"), Some(BoundingBox { corners: [5.0, 6.0, 5.0, 6.0], srid: WGS84 }));
        assert!(
            matches!(parse_area(r#"{"x":1,"y":2}"#, "3857"), Ok(Some(Area::Shape(shape))) if shape.srid == 3857)
        );
        assert!(parse_area(r#"{"rings":[]}"#, "").is_err());
        assert!(parse_srid("28412").is_err());
    }
}
