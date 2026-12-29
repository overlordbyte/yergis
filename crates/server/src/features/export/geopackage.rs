use rusqlite::{Connection, params_from_iter, types::Value as Cell};
use serde_json::Value;
use yergis_core::FieldType;

use super::Row;
use crate::{
    error::{Error, Result},
    layers::{VectorSource, publish::WGS84},
    sql::ident,
};

/// Standart talab qiladigan jadvallar; WGS 84 ta'rifi ham majburiy.
const SCHEMA: &str = r#"
PRAGMA application_id = 0x47504B47;
PRAGMA user_version = 10300;
CREATE TABLE gpkg_spatial_ref_sys (srs_name TEXT NOT NULL, srs_id INTEGER PRIMARY KEY, organization TEXT NOT NULL,
    organization_coordsys_id INTEGER NOT NULL, definition TEXT NOT NULL, description TEXT);
INSERT INTO gpkg_spatial_ref_sys VALUES
    ('Undefined cartesian SRS', -1, 'NONE', -1, 'undefined', NULL),
    ('Undefined geographic SRS', 0, 'NONE', 0, 'undefined', NULL),
    ('WGS 84 geodetic', 4326, 'EPSG', 4326, 'GEOGCS["WGS 84",DATUM["WGS_1984",SPHEROID["WGS 84",6378137,298.257223563,AUTHORITY["EPSG","7030"]],AUTHORITY["EPSG","6326"]],PRIMEM["Greenwich",0],UNIT["degree",0.0174532925199433],AUTHORITY["EPSG","4326"]]', NULL);
CREATE TABLE gpkg_contents (table_name TEXT PRIMARY KEY, data_type TEXT NOT NULL, identifier TEXT UNIQUE,
    description TEXT DEFAULT '', last_change DATETIME NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    min_x DOUBLE, min_y DOUBLE, max_x DOUBLE, max_y DOUBLE, srs_id INTEGER REFERENCES gpkg_spatial_ref_sys);
CREATE TABLE gpkg_geometry_columns (table_name TEXT PRIMARY KEY REFERENCES gpkg_contents, column_name TEXT NOT NULL,
    geometry_type_name TEXT NOT NULL, srs_id INTEGER NOT NULL REFERENCES gpkg_spatial_ref_sys, z TINYINT NOT NULL,
    m TINYINT NOT NULL);
"#;

pub fn write(source: &VectorSource, rows: &[Row]) -> Result<Vec<u8>> {
    let file = tempfile::NamedTempFile::new().map_err(Error::Io)?;
    fill(file.path(), source, rows).map_err(|error| Error::Internal(error.to_string()))?;
    std::fs::read(file.path()).map_err(Error::Io)
}

fn fill(path: &std::path::Path, source: &VectorSource, rows: &[Row]) -> rusqlite::Result<()> {
    let mut connection = Connection::open(path)?;
    connection.execute_batch(SCHEMA)?;
    let transaction = connection.transaction()?;
    let table = &source.layer_name;
    let columns: String = source
        .fields
        .iter()
        .map(|field| format!(", {} {}", ident(&field.name), sql_type(field.kind)))
        .collect();
    transaction.execute_batch(&format!(
        "CREATE TABLE {} (__fid INTEGER PRIMARY KEY, __geom GEOMETRY{columns})",
        ident(table)
    ))?;
    transaction.execute(
        "INSERT INTO gpkg_contents (table_name, data_type, identifier, srs_id) VALUES (?1, 'features', ?1, ?2)",
        (table, WGS84),
    )?;
    transaction.execute(
        "INSERT INTO gpkg_geometry_columns VALUES (?1, '__geom', ?2, ?3, 0, 0)",
        (table, geometry_type(&source.geometry_type), WGS84),
    )?;
    let slots = vec!["?"; source.fields.len() + 2].join(", ");
    let mut insert = transaction.prepare(&format!("INSERT INTO {} VALUES ({slots})", ident(table)))?;
    for row in rows {
        let geometry = row.wkb.as_ref().map_or(Cell::Null, |wkb| Cell::Blob(blob(wkb)));
        let values = source.fields.iter().map(|field| cell(row.properties.get(&field.name)));
        insert.execute(params_from_iter([Cell::Integer(row.id), geometry].into_iter().chain(values)))?;
    }
    drop(insert);
    transaction.commit()
}

/// `POLYGONZ` kabi turlarda balandlik tashlab ketilgan.
fn geometry_type(postgis: &str) -> String {
    postgis.to_ascii_uppercase().trim_end_matches(['Z', 'M']).to_owned()
}

/// Sarlavha: `GP`, versiya 0, little-endian belgisi va SRID.
fn blob(wkb: &[u8]) -> Vec<u8> {
    [b"GP\0\x01".as_slice(), &WGS84.to_le_bytes(), wkb].concat()
}

const fn sql_type(kind: FieldType) -> &'static str {
    match kind {
        FieldType::Integer => "INTEGER",
        FieldType::Real => "DOUBLE",
        FieldType::Boolean => "BOOLEAN",
        FieldType::Date => "DATE",
        FieldType::Text | FieldType::Other => "TEXT",
    }
}

fn cell(value: Option<&Value>) -> Cell {
    match value {
        None | Some(Value::Null) => Cell::Null,
        Some(Value::Bool(flag)) => Cell::Integer((*flag).into()),
        Some(Value::Number(number)) => match number.as_i64() {
            Some(integer) => Cell::Integer(integer),
            None => Cell::Real(number.as_f64().unwrap_or_default()),
        },
        Some(Value::String(text)) => Cell::Text(text.clone()),
        Some(other) => Cell::Text(other.to_string()),
    }
}
