//! Tekis halqalar ro'yxatidan poligon yig'ish.
//!
//! Shapefile va Esri JSON tashqi halqa hamda teshiklarni alohida belgilamaydi: ular faqat yo'nalishi bilan
//! farq qiladi (tashqi – soat yo'nalishida). `GeoJSON` esa har bir teshikni o'z poligoni ichida kutadi.

use serde_json::{Value, json};

pub type Ring = Vec<[f64; 2]>;

/// Bitta poligon `Polygon`, ko'pi `MultiPolygon` bo'ladi; yaroqli halqa bo'lmasa, `None`.
pub fn assemble(rings: Vec<Ring>) -> Option<Value> {
    let (mut outers, mut holes): (Vec<Ring>, Vec<Ring>) =
        rings.into_iter().filter(|ring| ring.len() >= 4).partition(|ring| signed_area(ring) <= 0.0);
    // Ba'zi dasturlar yo'nalishga rioya qilmaydi: tashqi halqa bo'lmasa, hammasi tashqi hisoblanadi.
    if outers.is_empty() {
        std::mem::swap(&mut outers, &mut holes);
    }
    let mut polygons: Vec<Vec<Ring>> = outers.into_iter().map(|outer| vec![outer]).collect();
    for hole in holes {
        // Ichma-ich joylashgan poligonlarda teshik eng kichigiga tegishli.
        let owner = (0..polygons.len())
            .filter(|index| encloses(&polygons[*index][0], &hole))
            .min_by(|a, b| area(&polygons[*a][0]).total_cmp(&area(&polygons[*b][0])));
        match owner {
            Some(index) => polygons[index].push(hole),
            None => polygons.push(vec![hole]),
        }
    }
    match polygons.len() {
        0 => None,
        1 => Some(json!({ "type": "Polygon", "coordinates": polygons[0] })),
        _ => Some(json!({ "type": "MultiPolygon", "coordinates": polygons })),
    }
}

/// Soat yo'nalishidagi halqa uchun manfiy.
pub fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let Some(&[x0, y0]) = ring.first() else { return 0.0 };
    // Birinchi nuqtaga nisbatan hisoblash katta koordinatalarda aniqlikni saqlaydi.
    ring.windows(2)
        .map(|pair| (pair[0][0] - x0) * (pair[1][1] - y0) - (pair[1][0] - x0) * (pair[0][1] - y0))
        .sum::<f64>()
        / 2.0
}

fn area(ring: &Ring) -> f64 {
    signed_area(ring).abs()
}

/// Teshik chegaraga bitta nuqtada tegishi mumkin, shuning uchun ko'pchilik nuqtalar hal qiladi.
fn encloses(outer: &Ring, hole: &Ring) -> bool {
    let inside = hole.iter().filter(|point| contains(outer, **point)).count();
    inside * 2 > hole.len()
}

fn contains(ring: &Ring, [x, y]: [f64; 2]) -> bool {
    let crossings = ring.windows(2).filter(|pair| {
        let ([x1, y1], [x2, y2]) = (pair[0], pair[1]);
        (y1 > y) != (y2 > y) && x < (x2 - x1) * (y - y1) / (y2 - y1) + x1
    });
    crossings.count() % 2 == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x: f64, y: f64, size: f64, clockwise: bool) -> Ring {
        let mut ring = vec![[x, y], [x, y + size], [x + size, y + size], [x + size, y], [x, y]];
        if !clockwise {
            ring.reverse();
        }
        ring
    }

    #[test]
    fn holes_go_to_the_smallest_enclosing_polygon() {
        let big = square(0.0, 0.0, 10.0, true);
        let big_hole = square(1.0, 1.0, 8.0, false);
        let island = square(2.0, 2.0, 4.0, true);
        let island_hole = square(3.0, 3.0, 1.0, false);
        let value = assemble(vec![big.clone(), big_hole.clone(), island.clone(), island_hole.clone()]);
        let expected =
            json!({ "type": "MultiPolygon", "coordinates": [[big, big_hole], [island, island_hole]] });
        assert_eq!(value, Some(expected));
    }

    #[test]
    fn wrong_orientation_is_tolerated() {
        let ring = square(0.0, 0.0, 1.0, false);
        assert_eq!(assemble(vec![ring.clone()]), Some(json!({ "type": "Polygon", "coordinates": [ring] })));
        assert_eq!(assemble(vec![vec![[0.0, 0.0]]]), None);
    }
}
