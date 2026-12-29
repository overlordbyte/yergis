//! dBase (`.dbf`) atributlari.
//!
//! O'zimiz o'qiymiz, chunki tayyor kutubxonalar sonlarni `f64` ga o'giradi: 15 xonadan uzun kadastr
//! raqamlari buziladi. Bu yerda ular aniq saqlanadi.

use encoding_rs::{Encoding, IBM866, UTF_8, WINDOWS_1251, WINDOWS_1252};
use serde_json::{Map, Value};
use yergis_core::{Field, FieldType};

use super::geojson::column_names;
use crate::error::{Error, Result};

const HEADER: usize = 32;
const DESCRIPTOR: usize = 32;
const TERMINATOR: u8 = 0x0D;
const DELETED: u8 = b'*';
/// `i64` ga doim sig'adigan xonalar soni.
const MAX_INTEGER_DIGITS: usize = 18;

struct Column {
    raw_name: Vec<u8>,
    code: u8,
    offset: usize,
    length: usize,
    decimals: u8,
}

pub struct Table {
    pub fields: Vec<Field>,
    /// O'chirilgan deb belgilangan yozuv – `None`.
    pub records: Vec<Option<Map<String, Value>>>,
}

pub fn read(bytes: &[u8], code_page: Option<&str>) -> Result<Table> {
    parse(bytes, code_page).ok_or_else(|| Error::bad_request(".dbf fayli buzilgan"))
}

fn parse(bytes: &[u8], code_page: Option<&str>) -> Option<Table> {
    let count = usize::try_from(u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?)).ok()?;
    let header_length = usize::from(u16::from_le_bytes(bytes.get(8..10)?.try_into().ok()?));
    let record_length = usize::from(u16::from_le_bytes(bytes.get(10..12)?.try_into().ok()?));
    let columns = columns(bytes.get(HEADER..header_length)?)?;
    if record_length == 0 || columns.iter().any(|column| column.offset + column.length > record_length) {
        return None;
    }
    let body = bytes.get(header_length..)?;
    let records: Vec<&[u8]> = body.chunks_exact(record_length).take(count).collect();
    let encoding = encoding(code_page, bytes[29], &columns, &records);

    let raw_names: Vec<String> = columns
        .iter()
        .map(|column| encoding.decode_without_bom_handling(&column.raw_name).0.into_owned())
        .collect();
    let names = column_names(raw_names.iter().map(String::as_str));
    let kinds: Vec<FieldType> = columns.iter().map(field_type).collect();
    let records = records
        .into_iter()
        .map(|record| {
            (record[0] != DELETED).then(|| {
                let cells = columns.iter().zip(&names).zip(&kinds);
                cells
                    .map(|((column, name), kind)| {
                        let cell = &record[column.offset..column.offset + column.length];
                        (name.clone(), value(column, *kind, cell, encoding))
                    })
                    .collect()
            })
        })
        .collect();
    let fields = names.into_iter().zip(kinds).map(|(name, kind)| Field { name, kind }).collect();
    Some(Table { fields, records })
}

fn columns(descriptors: &[u8]) -> Option<Vec<Column>> {
    // Yozuvning birinchi bayti – o'chirilganlik belgisi.
    let mut offset = 1;
    let mut columns = Vec::new();
    for descriptor in descriptors.chunks(DESCRIPTOR) {
        if descriptor.first() == Some(&TERMINATOR) {
            break;
        }
        let descriptor: &[u8; DESCRIPTOR] = descriptor.try_into().ok()?;
        let code = descriptor[11];
        // Uzun matn ustunlarida o'nlik xonalar bayti uzunlikning katta qismi bo'lib xizmat qiladi.
        let (length, decimals) = if code == b'C' {
            (usize::from(u16::from_le_bytes([descriptor[16], descriptor[17]])), 0)
        } else {
            (usize::from(descriptor[16]), descriptor[17])
        };
        let raw_name = descriptor[..11].split(|byte| *byte == 0).next()?.to_vec();
        columns.push(Column { raw_name, code, offset, length, decimals });
        offset += length;
    }
    Some(columns)
}

fn field_type(column: &Column) -> FieldType {
    match column.code {
        b'N' | b'F' if column.decimals > 0 => FieldType::Real,
        b'N' if column.length <= MAX_INTEGER_DIGITS => FieldType::Integer,
        b'F' | b'B' | b'O' => FieldType::Real,
        b'I' => FieldType::Integer,
        b'L' => FieldType::Boolean,
        b'D' => FieldType::Date,
        _ => FieldType::Text,
    }
}

fn value(column: &Column, kind: FieldType, cell: &[u8], encoding: &'static Encoding) -> Value {
    match column.code {
        b'I' => cell.try_into().map_or(Value::Null, |bytes| i32::from_le_bytes(bytes).into()),
        b'B' | b'O' => cell.try_into().map_or(Value::Null, |bytes| f64::from_le_bytes(bytes).into()),
        b'L' => match cell.first() {
            Some(b'T' | b't' | b'Y' | b'y') => true.into(),
            Some(b'F' | b'f' | b'N' | b'n') => false.into(),
            _ => Value::Null,
        },
        // Izohlar alohida `.dbt` faylda turadi, u yerdagi bog'lanish raqami foydalanuvchiga kerak emas.
        b'M' | b'G' | b'P' => Value::Null,
        _ => {
            let text = encoding.decode_without_bom_handling(cell).0.replace('\0', "");
            typed(kind, text.trim())
        }
    }
}

fn typed(kind: FieldType, text: &str) -> Value {
    if text.is_empty() {
        return Value::Null;
    }
    match kind {
        // Sig'magan son `****` bilan yoziladi, u qiymat emas.
        FieldType::Integer => text
            .parse::<i64>()
            .map(Value::from)
            .or_else(|_| text.parse::<f64>().map(|number| (number.round() as i64).into()))
            .unwrap_or(Value::Null),
        FieldType::Real => text.replace(',', ".").parse::<f64>().map_or(Value::Null, Value::from),
        FieldType::Date => match (text.get(..4), text.get(4..6), text.get(6..8)) {
            (Some(year), Some(month), Some(day)) if text != "00000000" => {
                format!("{year}-{month}-{day}").into()
            }
            _ => Value::Null,
        },
        _ => text.into(),
    }
}

/// Tartib: `.cpg` fayli, `.dbf` dagi til belgisi, so'ng matnning o'zi. Belgisiz eski fayllar bizda odatda CP1251.
fn encoding(
    code_page: Option<&str>,
    language: u8,
    columns: &[Column],
    records: &[&[u8]],
) -> &'static Encoding {
    if let Some(encoding) = code_page.and_then(named_encoding) {
        return encoding;
    }
    match language {
        0xC9 => return WINDOWS_1251,
        0x26 | 0x65 => return IBM866,
        _ => {}
    }
    let texts = || {
        let text_columns = columns.iter().filter(|column| column.code == b'C');
        text_columns
            .flat_map(|column| records.iter().map(move |r| &r[column.offset..column.offset + column.length]))
    };
    if texts().all(is_utf8) {
        UTF_8
    } else if matches!(language, 0x03 | 0x57 | 0x58 | 0x59) {
        WINDOWS_1252
    } else {
        WINDOWS_1251
    }
}

/// Ustun uzunligi harfning o'rtasidan kesib qo'yishi mumkin; bu matn UTF-8 emasligini bildirmaydi.
fn is_utf8(cell: &[u8]) -> bool {
    std::str::from_utf8(cell).err().is_none_or(|error| error.error_len().is_none())
}

fn named_encoding(name: &str) -> Option<&'static Encoding> {
    let name = name.trim().to_ascii_uppercase();
    let digits: String = name.chars().filter(char::is_ascii_digit).collect();
    match digits.as_str() {
        "8" | "65001" => Some(UTF_8),
        "1251" => Some(WINDOWS_1251),
        "866" => Some(IBM866),
        "1252" | "88591" => Some(WINDOWS_1252),
        _ => Encoding::for_label(name.as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Ustunlar: nomi, turi, uzunligi, o'nlik xonalari.
    fn file(columns: &[(&str, u8, u8, u8)], language: u8, records: &[&[u8]]) -> Vec<u8> {
        let header = u16::try_from(HEADER + columns.len() * DESCRIPTOR + 1).unwrap_or(0);
        let length = 1 + columns.iter().map(|column| u16::from(column.2)).sum::<u16>();
        let mut bytes = vec![3, 126, 12, 29];
        bytes.extend(u32::try_from(records.len()).unwrap_or(0).to_le_bytes());
        bytes.extend(header.to_le_bytes());
        bytes.extend(length.to_le_bytes());
        bytes.resize(HEADER, 0);
        bytes[29] = language;
        for (name, code, size, decimals) in columns {
            let mut descriptor = name.as_bytes().to_vec();
            descriptor.resize(DESCRIPTOR, 0);
            descriptor[11] = *code;
            descriptor[16] = *size;
            descriptor[17] = *decimals;
            bytes.extend(descriptor);
        }
        bytes.push(TERMINATOR);
        for record in records {
            bytes.extend(*record);
        }
        bytes
    }

    #[test]
    fn long_numbers_and_dates_are_exact() {
        let columns = [("KADASTR", b'N', 20, 0), ("SONI", b'N', 4, 0), ("SANA", b'D', 8, 0)];
        let bytes =
            file(&columns, 0, &[b" 10010203040506070809  4220261229", b"*                   1****00000000"]);
        let table = read(&bytes, None).unwrap_or_else(|error| panic!("{error}"));
        let expected = json!({ "KADASTR": "10010203040506070809", "SONI": 42, "SANA": "2026-12-29" });
        assert_eq!(table.records[0], expected.as_object().cloned());
        assert_eq!(table.records[1], None);
    }

    #[test]
    fn cyrillic_code_pages_are_detected() {
        let text = |bytes: &[u8], language, code_page| {
            let record = [b" ".as_slice(), bytes].concat();
            let column = ("NOMI", b'C', u8::try_from(bytes.len()).unwrap_or(0), 0);
            let table = read(&file(&[column], language, &[&record]), code_page).ok()?;
            table.records[0].as_ref()?.get("NOMI")?.as_str().map(str::to_owned)
        };
        let toshkent = Some("Тошкент".to_owned());
        assert_eq!(text(&WINDOWS_1251.encode("Тошкент").0, 0, None), toshkent);
        assert_eq!(text(&IBM866.encode("Тошкент").0, 0x65, None), toshkent);
        assert_eq!(text(&IBM866.encode("Тошкент").0, 0, Some("CP866")), toshkent);
        assert_eq!(text("Тошкент".as_bytes(), 0x57, Some("UTF-8\n")), toshkent);
        assert_eq!(text("Тошкент".as_bytes(), 0, None), toshkent);
    }

    #[test]
    fn broken_files_do_not_panic() {
        let bytes = file(&[("A", b'C', 4, 0)], 0, &[b" abcd"]);
        for length in 0..bytes.len() {
            let _ = read(&bytes[..length], None);
        }
    }
}
