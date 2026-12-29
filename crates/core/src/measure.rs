//! Chizish paytidagi tezkor o'lchov. Saqlangan obyekt uchun aniq qiymatni server hisoblaydi.

use serde_json::Value;

/// WGS 84 ellipsoidida bir gradusning uzunligi: `[sharqqa, shimolga]`, metr.
fn degree_length(latitude: f64) -> [f64; 2] {
    let phi = latitude.to_radians();
    let east = 111_412.84 * phi.cos() - 93.5 * (3.0 * phi).cos() + 0.118 * (5.0 * phi).cos();
    let north = 111_132.92 - 559.82 * (2.0 * phi).cos() + 1.175 * (4.0 * phi).cos();
    [east, north]
}

/// Ikki yaqin nuqta (uzunlik, kenglik) orasidagi masofa, metr.
#[must_use]
pub fn distance(from: [f64; 2], to: [f64; 2]) -> f64 {
    let [east, north] = degree_length(f64::midpoint(from[1], to[1]));
    ((to[0] - from[0]) * east).hypot((to[1] - from[1]) * north)
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Measure {
    /// Uzunlik yoki perimetr, metr.
    pub length: f64,
    /// Yuza, kvadrat metr.
    pub area: f64,
}

/// `GeoJSON` geometriyani o'lchaydi. Tuman kattaligidagi shakllarda xatosi 0,1% dan kichik.
#[must_use]
pub fn measure(geometry: &Value) -> Measure {
    let mut total = Measure::default();
    let Some(coordinates) = geometry.get("coordinates") else { return total };
    let parts = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let mut add_polygon = |rings: &Value| {
        for (index, ring) in parts(rings).iter().enumerate() {
            let ring = line(ring);
            total.length += ring.length;
            total.area += if index == 0 { ring.area } else { -ring.area };
        }
    };
    match geometry.get("type").and_then(Value::as_str) {
        Some("Polygon") => add_polygon(coordinates),
        Some("MultiPolygon") => parts(coordinates).iter().for_each(add_polygon),
        Some("LineString") => total.length = line(coordinates).length,
        Some("MultiLineString") => {
            total.length = parts(coordinates).iter().map(|part| line(part).length).sum();
        }
        _ => {}
    }
    total
}

fn line(coordinates: &Value) -> Measure {
    let points: Vec<[f64; 2]> = coordinates
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|point| Some([point.get(0)?.as_f64()?, point.get(1)?.as_f64()?]))
        .collect();
    let Some(&[x0, y0]) = points.first() else { return Measure::default() };
    let latitudes = points.iter().map(|point| point[1]);
    let middle =
        f64::midpoint(latitudes.clone().fold(f64::MAX, f64::min), latitudes.fold(f64::MIN, f64::max));
    let [east, north] = degree_length(middle);
    let flat: Vec<[f64; 2]> = points.iter().map(|[x, y]| [(x - x0) * east, (y - y0) * north]).collect();
    let mut result = Measure::default();
    for pair in flat.windows(2) {
        let ([x1, y1], [x2, y2]) = (pair[0], pair[1]);
        result.length += (x2 - x1).hypot(y2 - y1);
        result.area += (x1 * y2 - x2 * y1) / 2.0;
    }
    result.area = result.area.abs();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Taqqoslash qiymatlari PostGIS `ST_Area`/`ST_Perimeter` (geography) dan olingan.
    #[test]
    fn matches_postgis() {
        let square = json!({ "type": "Polygon", "coordinates": [
            [[69.2, 41.3], [69.22, 41.3], [69.22, 41.32], [69.2, 41.32], [69.2, 41.3]]
        ]});
        let Measure { length, area } = measure(&square);
        assert!((area / AREA - 1.0).abs() < 1e-4, "{area}");
        assert!((length / PERIMETER - 1.0).abs() < 1e-4, "{length}");
    }

    const AREA: f64 = 3720051.4;
    const PERIMETER: f64 = 7792.0;
}
