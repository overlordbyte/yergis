//! Yig'ma hisoblar: guruhlab statistika, takrorlanmas qiymatlar va tanlangan obyektlar qamrovi.

use serde_json::{Map, Value};
use sqlx::{PgPool, QueryBuilder, types::Json};
use yergis_core::{Field, FieldType};

use super::store::{Order, Selection, push_order};
use crate::{
    error::{Error, Result},
    layers::VectorSource,
    sql::ident,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Function {
    Count,
    Sum,
    Min,
    Max,
    Average,
    Deviation,
    Variance,
}

/// Bitta hisob: `sum(aholi) AS jami`.
#[derive(Debug, Clone)]
pub struct Statistic {
    pub function: Function,
    pub field: Field,
    pub alias: String,
}

impl Statistic {
    pub fn output(&self) -> Field {
        let kind = match self.function {
            Function::Count => FieldType::Integer,
            Function::Min | Function::Max => self.field.kind,
            _ => FieldType::Real,
        };
        Field { name: self.alias.clone(), kind }
    }

    fn sql(&self) -> Result<String> {
        let column = format!("t.{}", ident(&self.field.name));
        let function = match self.function {
            Function::Count => return Ok(format!("count({column})")),
            Function::Min | Function::Max if self.field.kind == FieldType::Boolean => {
                return Err(Error::bad_request(format!("`{}` ustunida min va max yo'q", self.field.name)));
            }
            Function::Min => return Ok(format!("min({column})")),
            Function::Max => return Ok(format!("max({column})")),
            Function::Sum => "sum",
            Function::Average => "avg",
            Function::Deviation => "stddev_samp",
            Function::Variance => "var_samp",
        };
        if !self.field.kind.is_numeric() {
            return Err(Error::bad_request(format!("`{}` ustuni son emas", self.field.name)));
        }
        Ok(format!("{function}({column})::float8"))
    }
}

/// `groups` bo'yicha guruhlab hisoblaydi. `statistics` bo'sh bo'lsa, takrorlanmas qiymatlar chiqadi.
pub async fn summarize(
    pool: &PgPool,
    source: &VectorSource,
    selection: &Selection,
    groups: &[Field],
    statistics: &[Statistic],
) -> Result<Vec<Map<String, Value>>> {
    let names = groups.iter().map(|field| format!("t.{}", ident(&field.name)));
    let mut columns: Vec<String> = names.clone().collect();
    for statistic in statistics {
        columns.push(format!("{} AS {}", statistic.sql()?, ident(&statistic.alias)));
    }
    if columns.is_empty() {
        return Err(Error::bad_request("hisoblash uchun ustun ko'rsatilmagan"));
    }
    let mut query = QueryBuilder::new(format!(
        "SELECT to_jsonb(r) FROM (SELECT {} FROM {} t",
        columns.join(", "),
        source.table_sql()
    ));
    selection.push_where(&mut query, source);
    let grouping: Vec<String> = names.collect();
    if !grouping.is_empty() {
        query.push(format!(" GROUP BY {}", grouping.join(", ")));
    }
    query.push(") r");
    // Tartib berilmasa ham sahifalar bir-birini takrorlamasligi kerak.
    let mut order = selection.order.clone();
    order.extend(groups.iter().map(|field| Order { column: field.name.clone(), descending: false }));
    push_order(&mut query, "r", &order);
    query.push(" LIMIT ").push_bind(selection.limit.max(0));
    query.push(" OFFSET ").push_bind(selection.offset.max(0));
    let rows: Vec<Json<Map<String, Value>>> = query.build_query_scalar().fetch_all(pool).await?;
    Ok(rows.into_iter().map(|row| row.0).collect())
}
