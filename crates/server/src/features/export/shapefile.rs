//! Zip ichidagi Shapefile. Aralash qatlam har bir shakl turi uchun alohida faylga bo'linadi.

use std::{
    collections::HashSet,
    error::Error,
    io::{Cursor, Write},
};

use serde_json::Value;
use shapefile::{Multipoint, Point, Polygon, PolygonRing, Polyline, ShapeWriter, record::EsriShape};
use yergis_core::{Field, FieldType};
use zip::{ZipWriter, write::SimpleFileOptions};

use super::Row;
use crate::{
    layers::VectorSource,
    wkb::{self, Shapes},
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const WGS84: &str = r#"GEOGCS["GCS_WGS_1984",DATUM["D_WGS_1984",SPHEROID["WGS_1984",6378137.0,298.257223563]],PRIMEM["Greenwich",0.0],UNIT["Degree",0.0174532925199433]]"#;
const MAX_NAME: usize = 10;
const MAX_TEXT: usize = 254;

/// Shaklda shu turdagi qism bormi.
type Matches = fn(&Shapes) -> bool;
type Encode = fn(&[&Shapes]) -> Result<Files>;

struct Files {
    shp: Vec<u8>,
    shx: Vec<u8>,
}

/// Geometriyasiz obyektlar chiqmaydi: Shapefile shaklsiz yozuvni ko'p dasturlarda ochib bo'lmaydi.
pub fn write(source: &VectorSource, rows: &[Row]) -> Result<Vec<u8>> {
    let parsed: Vec<(&Row, Shapes)> =
        rows.iter().filter_map(|row| Some((row, wkb::parse(row.wkb.as_deref()?)?))).collect();
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |suffix: &str, extension: &str, content: &[u8]| -> Result<()> {
        let name = format!("{}{suffix}.{extension}", source.layer_name);
        archive.start_file(name, SimpleFileOptions::default())?;
        archive.write_all(content)?;
        Ok(())
    };
    let kinds: [(&str, Matches, Encode); 3] = [
        ("_nuqta", |shapes| !shapes.points.is_empty(), points),
        ("_chiziq", |shapes| !shapes.lines.is_empty(), lines),
        ("_poligon", |shapes| !shapes.polygons.is_empty(), polygons),
    ];
    let used =
        kinds.iter().filter(|(_, matches, _)| parsed.iter().any(|(_, shapes)| matches(shapes))).count();
    for (suffix, matches, encode) in kinds {
        let (rows, shapes): (Vec<&Row>, Vec<&Shapes>) =
            parsed.iter().filter(|(_, shapes)| matches(shapes)).map(|(row, shapes)| (*row, shapes)).unzip();
        if rows.is_empty() {
            continue;
        }
        let suffix = if used > 1 { suffix } else { "" };
        let files = encode(&shapes)?;
        add(suffix, "shp", &files.shp)?;
        add(suffix, "shx", &files.shx)?;
        add(suffix, "dbf", &table(&source.fields, &rows))?;
        add(suffix, "prj", WGS84.as_bytes())?;
        add(suffix, "cpg", b"UTF-8")?;
    }
    Ok(archive.finish()?.into_inner())
}

fn encode<S: EsriShape>(shapes: impl Iterator<Item = S>) -> Result<Files> {
    let (mut shp, mut shx) = (Cursor::new(Vec::new()), Cursor::new(Vec::new()));
    let mut writer = ShapeWriter::with_shx(&mut shp, &mut shx);
    for shape in shapes {
        writer.write_shape(&shape)?;
    }
    writer.finalize()?;
    drop(writer);
    Ok(Files { shp: shp.into_inner(), shx: shx.into_inner() })
}

fn to_points(coordinates: &[[f64; 2]]) -> Vec<Point> {
    coordinates.iter().map(|[x, y]| Point::new(*x, *y)).collect()
}

fn points(shapes: &[&Shapes]) -> Result<Files> {
    if shapes.iter().all(|shape| shape.points.len() == 1) {
        encode(shapes.iter().map(|shape| Point::new(shape.points[0][0], shape.points[0][1])))
    } else {
        encode(shapes.iter().map(|shape| Multipoint::new(to_points(&shape.points))))
    }
}

fn lines(shapes: &[&Shapes]) -> Result<Files> {
    encode(
        shapes
            .iter()
            .map(|shape| Polyline::with_parts(shape.lines.iter().map(|line| to_points(line)).collect())),
    )
}

fn polygons(shapes: &[&Shapes]) -> Result<Files> {
    encode(shapes.iter().map(|shape| {
        let rings = shape.polygons.iter().flat_map(|polygon| {
            polygon.iter().enumerate().map(|(index, ring)| {
                let points = to_points(ring);
                if index == 0 { PolygonRing::Outer(points) } else { PolygonRing::Inner(points) }
            })
        });
        Polygon::with_rings(rings.collect())
    }))
}

struct Column<'a> {
    field: &'a Field,
    name: String,
    code: u8,
    length: u8,
    decimals: u8,
}

/// dBase III jadvali, UTF-8 matn bilan.
fn table(fields: &[Field], rows: &[&Row]) -> Vec<u8> {
    let columns = columns(fields, rows);
    let record_length = 1 + columns.iter().map(|column| usize::from(column.length)).sum::<usize>();
    let header_length = 32 + 32 * columns.len() + 1;
    let mut bytes = vec![3, 126, 1, 1];
    bytes.extend(u32::try_from(rows.len()).unwrap_or(u32::MAX).to_le_bytes());
    bytes.extend(u16::try_from(header_length).unwrap_or(u16::MAX).to_le_bytes());
    bytes.extend(u16::try_from(record_length).unwrap_or(u16::MAX).to_le_bytes());
    bytes.resize(32, 0);
    for column in &columns {
        let mut descriptor = [0_u8; 32];
        descriptor[..column.name.len()].copy_from_slice(column.name.as_bytes());
        descriptor[11] = column.code;
        descriptor[16] = column.length;
        descriptor[17] = column.decimals;
        bytes.extend(descriptor);
    }
    bytes.push(0x0D);
    for row in rows {
        bytes.push(b' ');
        for column in &columns {
            let text = cell(column, row.properties.get(&column.field.name));
            let length = usize::from(column.length);
            let is_number = column.code == b'N';
            let padding = std::iter::repeat_n(b' ', length - text.len());
            if is_number {
                bytes.extend(padding.chain(text.bytes()));
            } else {
                bytes.extend(text.bytes().chain(padding));
            }
        }
    }
    bytes.push(0x1A);
    bytes
}

fn columns<'a>(fields: &'a [Field], rows: &[&Row]) -> Vec<Column<'a>> {
    let mut used = HashSet::new();
    fields
        .iter()
        .map(|field| {
            let name = short_name(&field.name, &used);
            used.insert(name.clone());
            let (code, length, decimals) = match field.kind {
                FieldType::Integer => (b'N', 20, 0),
                FieldType::Real => (b'N', 24, 10),
                FieldType::Boolean => (b'L', 1, 0),
                FieldType::Date => (b'D', 8, 0),
                FieldType::Text | FieldType::Other => {
                    let longest = rows.iter().map(|row| text(row.properties.get(&field.name)).len()).max();
                    (b'C', u8::try_from(longest.unwrap_or(0).clamp(1, MAX_TEXT)).unwrap_or(u8::MAX - 1), 0)
                }
            };
            Column { field, name, code, length, decimals }
        })
        .collect()
}

/// dBase nomi 10 baytdan oshmaydi va takrorlanmaydi.
fn short_name(name: &str, used: &HashSet<String>) -> String {
    let mut candidate = truncate(name, MAX_NAME).to_owned();
    for suffix in 2.. {
        if !candidate.is_empty() && !used.contains(&candidate) {
            break;
        }
        let suffix = format!("_{suffix}");
        candidate = format!("{}{suffix}", truncate(name, MAX_NAME - suffix.len()));
    }
    candidate
}

/// Harfni o'rtasidan kesmaydi.
fn truncate(text: &str, bytes: usize) -> &str {
    let mut end = bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

fn text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
    }
}

fn cell(column: &Column<'_>, value: Option<&Value>) -> String {
    let length = usize::from(column.length);
    let text = match (column.code, value) {
        (_, None | Some(Value::Null)) => String::new(),
        (b'L', Some(value)) => if value == &Value::Bool(true) { "T" } else { "F" }.into(),
        (b'D', Some(value)) => text(Some(value)).replace('-', ""),
        (b'N', Some(value)) if column.decimals > 0 => {
            let number = format!("{:.*}", usize::from(column.decimals), value.as_f64().unwrap_or_default());
            // Juda katta son o'nlik xonalarsiz ham sig'adi; sig'magan sonni kesish qiymatni buzardi.
            if number.len() <= length { number } else { format!("{:e}", value.as_f64().unwrap_or_default()) }
        }
        (_, value) => text(value),
    };
    truncate(&text, length).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_stay_unique() {
        let mut used = HashSet::new();
        let names: Vec<String> = ["foydalanuvchi_ismi", "foydalanuvchi_yoshi", "фойдаланувчи"]
            .into_iter()
            .map(|name| {
                let short = short_name(name, &used);
                used.insert(short.clone());
                short
            })
            .collect();
        assert_eq!(names, ["foydalanuv", "foydalan_2", "фойда"]);
    }
}
