use rust_xlsxwriter::{Format, Workbook, XlsxError};
use serde_json::Value;
use yergis_core::GeometryKind;

use super::Row;
use crate::{layers::VectorSource, wkb};

/// Excel sonning faqat 15 xonasini saqlaydi; uzunroqlari (kadastr raqami) matn bo'lib yoziladi.
const MAX_EXACT: u64 = 999_999_999_999_999;

pub fn write(source: &VectorSource, rows: &[Row]) -> Result<Vec<u8>, XlsxError> {
    let with_coordinates = source.kind() == GeometryKind::Point;
    let mut workbook = Workbook::new();
    let bold = Format::new().set_bold();
    let sheet = workbook.add_worksheet();
    let names = std::iter::once(source.id_column.as_str())
        .chain(source.fields.iter().map(|field| field.name.as_str()))
        .chain(with_coordinates.then_some(["uzunlik", "kenglik"]).into_iter().flatten());
    for (column, name) in (0..).zip(names) {
        sheet.write_with_format(0, column, name, &bold)?;
    }
    sheet.set_freeze_panes(1, 0)?;

    for (line, row) in (1..).zip(rows) {
        sheet.write(line, 0, row.id)?;
        for (column, field) in (1..).zip(&source.fields) {
            match row.properties.get(&field.name) {
                None | Some(Value::Null) => {}
                Some(Value::Bool(flag)) => {
                    sheet.write(line, column, *flag)?;
                }
                Some(Value::Number(number))
                    if number.as_i64().is_none_or(|n| n.unsigned_abs() <= MAX_EXACT) =>
                {
                    sheet.write(line, column, number.as_f64().unwrap_or_default())?;
                }
                // `write_string` matnni formula deb talqin qilmaydi: `=…` bilan boshlangan qiymat xavfsiz.
                Some(Value::String(text)) => {
                    sheet.write_string(line, column, text)?;
                }
                Some(other) => {
                    sheet.write_string(line, column, other.to_string())?;
                }
            }
        }
        let point = row.wkb.as_deref().filter(|_| with_coordinates).and_then(wkb::parse);
        if let Some(&[x, y]) = point.as_ref().and_then(|shapes| shapes.points.first()) {
            let column = u16::try_from(source.fields.len() + 1).unwrap_or(u16::MAX);
            sheet.write(line, column, x)?.write(line, column + 1, y)?;
        }
    }
    workbook.save_to_buffer()
}
