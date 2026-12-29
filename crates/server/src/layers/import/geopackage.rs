//! `GeoPackage`: ichida bir nechta qatlam bo'lishi mumkin bo'lgan `SQLite` fayli.

use std::io::Write;

use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::Value;
use yergis_core::{Field, FieldType};

use super::{Dataset, Geometry, Row, geojson::column_names, storage_kind};
use crate::{
    error::{Error, Result},
    sql::ident,
};

const LAYERS: &str = "SELECT c.table_name, coalesce(nullif(c.identifier, ''), c.table_name),
        g.column_name, g.geometry_type_name, upper(s.organization), s.organization_coordsys_id
    FROM gpkg_contents c
    JOIN gpkg_geometry_columns g ON g.table_name = c.table_name
    LEFT JOIN gpkg_spatial_ref_sys s ON s.srs_id = g.srs_id
    WHERE c.data_type = 'features' ORDER BY c.table_name";

struct LayerInfo {
    table: String,
    title: String,
    geom_column: String,
    geometry_type: String,
    srid: Option<i32>,
}

pub fn read(bytes: &[u8]) -> Result<Vec<Dataset>> {
    // SQLite faqat fayl bilan ishlaydi; u o'qib bo'lingach o'zi o'chadi.
    let mut file = tempfile::NamedTempFile::new().map_err(Error::Io)?;
    file.write_all(bytes).map_err(Error::Io)?;
    file.flush().map_err(Error::Io)?;
    load(file.path()).map_err(|error| Error::BadRequest(format!("GeoPackage o'qilmadi: {error}")))
}

fn load(path: &std::path::Path) -> rusqlite::Result<Vec<Dataset>> {
    // `immutable`: WAL rejimida saqlangan faylni ham yonida qo'shimcha fayl yaratmasdan ochadi.
    let uri = format!("file:{}?immutable=1", path.display());
    let connection =
        Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    // Fayl begona: undagi ko'rinishlar (view) xavfli funksiyalarni chaqirolmasin.
    connection.pragma_update(None, "trusted_schema", false)?;

    let mut statement = connection.prepare(LAYERS)?;
    let layers = statement.query_map([], |row| {
        let organization: Option<String> = row.get(4)?;
        let code: Option<i32> = row.get(5)?;
        Ok(LayerInfo {
            table: row.get(0)?,
            title: row.get(1)?,
            geom_column: row.get(2)?,
            geometry_type: row.get(3)?,
            srid: code.filter(|_| organization.as_deref() == Some("EPSG")),
        })
    })?;
    layers.map(|layer| dataset(&connection, layer?)).collect()
}

fn dataset(connection: &Connection, layer: LayerInfo) -> rusqlite::Result<Dataset> {
    let mut statement = connection.prepare("SELECT name, type, pk FROM pragma_table_info(?1)")?;
    let columns: Vec<(String, FieldType)> = statement
        .query_map([&layer.table], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?))
        })?
        .filter_map(|column| match column {
            Ok((name, _, key)) if key > 0 || name.eq_ignore_ascii_case(&layer.geom_column) => None,
            Ok((name, sql_type, _)) => field_type(&sql_type).map(|kind| Ok((name, kind))),
            Err(error) => Some(Err(error)),
        })
        .collect::<rusqlite::Result<_>>()?;
    let names = column_names(columns.iter().map(|(name, _)| name.as_str()));

    let selected: String = columns.iter().map(|(name, _)| format!(", {}", ident(name))).collect();
    let sql = format!("SELECT {}{selected} FROM {}", ident(&layer.geom_column), ident(&layer.table));
    let mut statement = connection.prepare(&sql)?;
    let rows = statement
        .query_map([], |row| {
            let geometry = match row.get_ref(0)? {
                ValueRef::Blob(blob) => {
                    wkb(blob).map_or(Geometry::Missing, |wkb| Geometry::Wkb(hex::encode(wkb)))
                }
                _ => Geometry::Missing,
            };
            let mut properties = serde_json::Map::new();
            for (index, (name, (_, kind))) in names.iter().zip(&columns).enumerate() {
                properties.insert(name.clone(), value(*kind, row.get_ref(index + 1)?));
            }
            Ok(Row { geometry, properties })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let fields = names.into_iter().zip(columns).map(|(name, (_, kind))| Field { name, kind }).collect();
    Ok(Dataset {
        name: layer.title,
        kind: storage_kind(&layer.geometry_type),
        fields,
        srid: layer.srid,
        rows,
    })
}

/// Ikkilik (`BLOB`) ustunlar import qilinmaydi.
fn field_type(sql_type: &str) -> Option<FieldType> {
    let base = sql_type.split('(').next().unwrap_or_default().trim().to_ascii_uppercase();
    match base.as_str() {
        "BLOB" => None,
        "BOOLEAN" => Some(FieldType::Boolean),
        "TINYINT" | "SMALLINT" | "MEDIUMINT" | "INT" | "INTEGER" | "BIGINT" => Some(FieldType::Integer),
        "FLOAT" | "DOUBLE" | "REAL" => Some(FieldType::Real),
        "DATE" => Some(FieldType::Date),
        _ => Some(FieldType::Text),
    }
}

/// SQLite ustun turini majburlamaydi, shuning uchun qiymatning o'z turi ham hisobga olinadi.
fn value(kind: FieldType, value: ValueRef<'_>) -> Value {
    match (value, kind) {
        (ValueRef::Null | ValueRef::Blob(_), _) => Value::Null,
        (ValueRef::Integer(number), FieldType::Boolean) => (number != 0).into(),
        (ValueRef::Integer(number), FieldType::Text) => number.to_string().into(),
        (ValueRef::Integer(number), _) => number.into(),
        (ValueRef::Real(number), FieldType::Text) => number.to_string().into(),
        (ValueRef::Real(number), _) => number.into(),
        (ValueRef::Text(text), _) => String::from_utf8_lossy(text).replace('\0', "").into(),
    }
}

/// `GeoPackage` sarlavhasini olib tashlab, oddiy WKB qaytaradi; bo'sh geometriya – `None`.
fn wkb(blob: &[u8]) -> Option<&[u8]> {
    let flags = *blob.get(3).filter(|_| blob.starts_with(b"GP"))?;
    let envelope = match (flags >> 1) & 0b111 {
        0 => 0,
        1 => 32,
        2 | 3 => 48,
        4 => 64,
        _ => return None,
    };
    let is_empty = flags & 0b1_0000 != 0;
    blob.get(8 + envelope..).filter(|wkb| !is_empty && !wkb.is_empty())
}

#[cfg(test)]
mod tests {
    use super::wkb;

    #[test]
    fn header_is_removed() {
        let blob = |flags: u8, envelope: usize| {
            [b"GP\0".as_slice(), &[flags, 0, 0, 0, 0], &vec![9; envelope], b"wkb"].concat()
        };
        assert_eq!(wkb(&blob(0b01, 0)), Some(b"wkb".as_slice()));
        assert_eq!(wkb(&blob(0b11, 32)), Some(b"wkb".as_slice()));
        assert_eq!(wkb(&blob(0b1_0001, 0)), None);
        assert_eq!(wkb(b"GP"), None);
    }
}
