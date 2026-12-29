//! Zip ichidagi Shapefile: `.shp`, `.dbf`, `.prj` va `.cpg` fayllari.

use std::{
    collections::HashMap,
    io::{Cursor, Read},
    path::Path,
};

use serde_json::{Value, json};
use shapefile::{Point, PointM, PointZ, Shape, ShapeReader, ShapeType};
use yergis_core::GeometryKind;
use zip::ZipArchive;

use super::{Dataset, Geometry, MAX_INFLATION, Row, crs::srid_from_wkt, dbf};
use crate::{
    error::{Error, Result},
    rings::{Ring, assemble},
};

/// Bitta Shapefile'ni tashkil qiladigan fayllar, kengaytmasi bo'yicha.
type Parts = HashMap<String, Vec<u8>>;

pub fn read(bytes: &[u8]) -> Result<Vec<Dataset>> {
    let mut datasets = Vec::new();
    for (name, mut parts) in unpack(bytes)? {
        let Some(shapes) = parts.remove("shp") else { continue };
        let text = |bytes: Option<&Vec<u8>>| bytes.map(|bytes| String::from_utf8_lossy(bytes).into_owned());
        let code_page = text(parts.get("cpg"));
        let table = parts.get("dbf").map(|bytes| dbf::read(bytes, code_page.as_deref())).transpose()?;
        let srid = text(parts.get("prj")).and_then(|wkt| srid_from_wkt(&wkt));
        datasets.push(dataset(name, shapes, table, srid)?);
    }
    if datasets.is_empty() {
        return Err(Error::bad_request("zip ichida .shp fayli topilmadi"));
    }
    Ok(datasets)
}

/// Kerakli fayllarni xotiraga ochadi. Umumiy hajm cheklangan: "zip bomba" xotirani to'ldirolmaydi.
fn unpack(bytes: &[u8]) -> Result<Vec<(String, Parts)>> {
    let broken = |error: &dyn std::fmt::Display| Error::BadRequest(format!("zip arxivi o'qilmadi: {error}"));
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| broken(&error))?;
    let mut budget = bytes.len() as u64 * MAX_INFLATION + 1;
    let mut sets: Vec<(String, Parts)> = Vec::new();
    for index in 0..archive.len() {
        let file = archive.by_index(index).map_err(|error| broken(&error))?;
        let path = file.name().map_err(|error| broken(&error))?.into_owned();
        let extension = Path::new(&path).extension().map(|text| text.to_string_lossy().to_lowercase());
        let Some(extension) = extension.filter(|text| ["shp", "dbf", "prj", "cpg"].contains(&text.as_str()))
        else {
            continue;
        };
        // macOS arxivga xizmat fayllarini qo'shadi.
        if path.starts_with("__MACOSX/") {
            continue;
        }
        let mut content = Vec::new();
        file.take(budget).read_to_end(&mut content).map_err(|error| broken(&error))?;
        budget -= content.len() as u64;
        if budget == 0 {
            return Err(Error::bad_request("zip ichidagi fayllar juda katta"));
        }
        let stem = &path[..path.len() - extension.len() - 1];
        match sets.iter_mut().find(|(name, _)| name == stem) {
            Some((_, parts)) => {
                parts.insert(extension, content);
            }
            None => sets.push((stem.to_owned(), Parts::from([(extension, content)]))),
        }
    }
    for (name, _) in &mut sets {
        *name = name.rsplit('/').next().unwrap_or_default().to_owned();
    }
    Ok(sets)
}

fn dataset(name: String, shapes: Vec<u8>, table: Option<dbf::Table>, srid: Option<i32>) -> Result<Dataset> {
    let broken = |error: shapefile::Error| Error::BadRequest(format!("«{name}.shp» o'qilmadi: {error}"));
    let mut reader = ShapeReader::new(Cursor::new(shapes)).map_err(broken)?;
    let kind = match reader.header().shape_type {
        ShapeType::Point | ShapeType::PointM | ShapeType::PointZ => GeometryKind::Point,
        ShapeType::Polyline | ShapeType::PolylineM | ShapeType::PolylineZ => GeometryKind::Line,
        ShapeType::Polygon | ShapeType::PolygonM | ShapeType::PolygonZ => GeometryKind::Polygon,
        _ => GeometryKind::Mixed,
    };
    let (fields, records) = table.map(|table| (table.fields, table.records)).unwrap_or_default();
    let mut records = records.into_iter();
    let mut rows = Vec::new();
    for shape in reader.iter_shapes() {
        let geometry = geometry(shape.map_err(broken)?)?.map_or(Geometry::Missing, Geometry::GeoJson);
        // Atributsiz shakl qoladi, o'chirilgan deb belgilangani esa tashlab ketiladi.
        let Some(properties) = records.next().unwrap_or_else(|| Some(serde_json::Map::new())) else {
            continue;
        };
        rows.push(Row { geometry, properties });
    }
    Ok(Dataset { name, kind, fields, srid, rows })
}

/// Balandlik (Z) va o'lchov (M) qiymatlari saqlanmaydi.
fn geometry(shape: Shape) -> Result<Option<Value>> {
    let value = match shape {
        Shape::NullShape => None,
        Shape::Point(point) => Some(json!({ "type": "Point", "coordinates": xy(&point) })),
        Shape::PointM(point) => Some(json!({ "type": "Point", "coordinates": xy(&point) })),
        Shape::PointZ(point) => Some(json!({ "type": "Point", "coordinates": xy(&point) })),
        Shape::Multipoint(points) => {
            Some(json!({ "type": "MultiPoint", "coordinates": ring(points.points()) }))
        }
        Shape::MultipointM(points) => {
            Some(json!({ "type": "MultiPoint", "coordinates": ring(points.points()) }))
        }
        Shape::MultipointZ(points) => {
            Some(json!({ "type": "MultiPoint", "coordinates": ring(points.points()) }))
        }
        Shape::Polyline(line) => Some(lines(line.parts())),
        Shape::PolylineM(line) => Some(lines(line.parts())),
        Shape::PolylineZ(line) => Some(lines(line.parts())),
        Shape::Polygon(polygon) => assemble(polygon.rings().iter().map(|part| ring(part.points())).collect()),
        Shape::PolygonM(polygon) => {
            assemble(polygon.rings().iter().map(|part| ring(part.points())).collect())
        }
        Shape::PolygonZ(polygon) => {
            assemble(polygon.rings().iter().map(|part| ring(part.points())).collect())
        }
        Shape::Multipatch(_) => return Err(Error::bad_request("3D (Multipatch) Shapefile qo'llanmaydi")),
    };
    Ok(value)
}

fn lines<P: Planar>(parts: &[Vec<P>]) -> Value {
    json!({ "type": "MultiLineString", "coordinates": parts.iter().map(|part| ring(part)).collect::<Vec<_>>() })
}

fn ring<P: Planar>(points: &[P]) -> Ring {
    points.iter().map(xy).collect()
}

fn xy<P: Planar>(point: &P) -> [f64; 2] {
    point.planar()
}

trait Planar {
    fn planar(&self) -> [f64; 2];
}

macro_rules! planar {
    ($($point:ty),+) => {
        $(impl Planar for $point {
            fn planar(&self) -> [f64; 2] { [self.x, self.y] }
        })+
    };
}
planar!(Point, PointM, PointZ);
