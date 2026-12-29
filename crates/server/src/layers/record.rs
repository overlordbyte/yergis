use sqlx::{FromRow, PgConnection, PgExecutor, PgPool, types::Json};
use yergis_core::{Capability, Field, FieldType, GeometryKind, Layer, LayerStyle, Visibility};

use crate::{
    auth::{
        Principal,
        policy::{Access, Rules, access},
    },
    error::{Error, Result},
    sql::ident,
};

const SELECT: &str = "SELECT l.*, g.can_edit AS grant_edit
    FROM yergis.layers l
    LEFT JOIN yergis.layer_grants g ON g.layer_id = l.id AND g.role_id = $1";

/// Tartib raqami teng bo'lsa, mayda shakllar tepada: poligon ularni yopib qo'ymasin.
const ORDER: &str = "ORDER BY l.sort_order,
    CASE WHEN l.geometry_type LIKE '%POINT' THEN 1 WHEN l.geometry_type LIKE '%LINESTRING' THEN 2
         WHEN l.raster_path IS NULL THEN 3 ELSE 4 END,
    l.title, l.id";

/// `yergis.layers` yozuvi va joriy rolga berilgan ruxsat.
#[derive(Debug, Clone, FromRow)]
pub struct LayerRecord {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub description: String,
    pub parent_id: Option<i64>,
    pub sort_order: i32,
    #[sqlx(try_from = "String")]
    pub visibility: Visibility,
    pub editable: bool,
    pub style: Json<LayerStyle>,
    pub min_zoom: i32,
    pub max_zoom: i32,
    pub version: i64,
    pub search_field: Option<String>,
    schema_name: Option<String>,
    table_name: Option<String>,
    id_column: Option<String>,
    geom_column: Option<String>,
    geometry_type: Option<String>,
    srid: Option<i32>,
    raster_path: Option<String>,
    raster_extent: Option<Vec<f64>>,
    grant_edit: Option<bool>,
}

/// Qatlam ma'lumoti turgan jadval.
#[derive(Debug, Clone)]
pub struct VectorSource {
    pub layer_id: i64,
    pub layer_name: String,
    pub schema: String,
    pub table: String,
    pub id_column: String,
    pub geom_column: String,
    pub geometry_type: String,
    pub srid: i32,
    /// Atribut ustunlari: identifikator va geometriyadan tashqari.
    pub fields: Vec<Field>,
}

impl VectorSource {
    /// Ekranlangan to'liq jadval nomi.
    pub fn table_sql(&self) -> String {
        format!("{}.{}", ident(&self.schema), ident(&self.table))
    }

    pub fn id_sql(&self) -> String {
        format!("t.{}", ident(&self.id_column))
    }

    pub fn geom_sql(&self) -> String {
        format!("t.{}", ident(&self.geom_column))
    }

    pub fn kind(&self) -> GeometryKind {
        GeometryKind::from_type_name(&self.geometry_type)
    }

    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|field| field.name == name)
    }
}

impl LayerRecord {
    pub const fn is_vector(&self) -> bool {
        self.geometry_type.is_some()
    }

    /// Rastr fayl nomi va Web Mercator'dagi qamrovi.
    pub fn raster(&self) -> Option<(&str, [f64; 4])> {
        Some((self.raster_path.as_deref()?, self.raster_extent.as_deref()?.try_into().ok()?))
    }

    pub fn access(&self, principal: &Principal) -> Access {
        access(
            principal,
            Rules { visibility: self.visibility, editable: self.editable, grant: self.grant_edit },
        )
    }

    pub fn into_layer(self, principal: &Principal) -> Layer {
        let table = match (&self.schema_name, &self.table_name) {
            (Some(schema), Some(table)) if principal.can(Capability::ManageLayers) => {
                Some(format!("{schema}.{table}"))
            }
            _ => self.raster_path.clone().filter(|_| principal.can(Capability::ManageLayers)),
        };
        Layer {
            can_edit: self.is_vector() && self.access(principal) == Access::Edit,
            geometry: self.geometry_type.as_deref().map(GeometryKind::from_type_name),
            table,
            is_raster: self.raster_path.is_some(),
            id: self.id,
            name: self.name,
            title: self.title,
            description: self.description,
            parent_id: self.parent_id,
            sort_order: self.sort_order,
            visibility: self.visibility,
            editable: self.editable,
            style: self.style.0,
            min_zoom: self.min_zoom,
            max_zoom: self.max_zoom,
            version: self.version,
            search_field: self.search_field,
        }
    }

    /// Guruh uchun `NotFound` qaytaradi.
    pub async fn source(&self, executor: impl PgExecutor<'_>) -> Result<VectorSource> {
        let (Some(schema), Some(table), Some(id_column), Some(geom_column), Some(geometry_type), Some(srid)) = (
            self.schema_name.clone(),
            self.table_name.clone(),
            self.id_column.clone(),
            self.geom_column.clone(),
            self.geometry_type.clone(),
            self.srid,
        ) else {
            return Err(Error::NotFound);
        };
        let mut fields = table_fields(executor, &schema, &table).await?;
        fields.retain(|field| field.name != id_column && field.name != geom_column);
        Ok(VectorSource {
            layer_id: self.id,
            layer_name: self.name.clone(),
            schema,
            table,
            id_column,
            geom_column,
            geometry_type,
            srid,
            fields,
        })
    }
}

/// Foydalanuvchi ko'ra oladigan barcha tugunlar.
pub async fn list(pool: &PgPool, principal: &Principal) -> Result<Vec<LayerRecord>> {
    let records: Vec<LayerRecord> =
        sqlx::query_as(&format!("{SELECT} {ORDER}")).bind(principal.role_id()).fetch_all(pool).await?;
    Ok(records.into_iter().filter(|record| record.access(principal) >= Access::View).collect())
}

/// Ruxsat tekshirilmaydi: faqat qatlamni yaratayotgan tranzaksiya ichida.
pub async fn load(connection: &mut PgConnection, id: i64) -> Result<LayerRecord> {
    let sql = format!("{SELECT} WHERE l.id = $2");
    Ok(sqlx::query_as(&sql).bind(None::<i64>).bind(id).fetch_one(connection).await?)
}

/// Ko'rishga ruxsat bo'lmasa ham `NotFound`: yashirin qatlam borligi bildirilmaydi.
pub async fn find(pool: &PgPool, principal: &Principal, id: i64) -> Result<LayerRecord> {
    let record = sqlx::query_as(&format!("{SELECT} WHERE l.id = $2"))
        .bind(principal.role_id())
        .bind(id)
        .fetch_optional(pool)
        .await?;
    visible(record, principal)
}

pub async fn find_by_name(pool: &PgPool, principal: &Principal, name: &str) -> Result<LayerRecord> {
    let record = sqlx::query_as(&format!("{SELECT} WHERE l.name = $2"))
        .bind(principal.role_id())
        .bind(name)
        .fetch_optional(pool)
        .await?;
    visible(record, principal)
}

fn visible(record: Option<LayerRecord>, principal: &Principal) -> Result<LayerRecord> {
    record.filter(|record| record.access(principal) >= Access::View).ok_or(Error::NotFound)
}

/// Tahrir uchun qatlam: mehmonga 401, huquqi yetmaganga 403.
pub async fn find_editable(pool: &PgPool, principal: &Principal, id: i64) -> Result<VectorSource> {
    let record = find(pool, principal, id).await?;
    if record.access(principal) != Access::Edit {
        return Err(if principal.user().is_some() { Error::Forbidden } else { Error::Unauthorized });
    }
    record.source(pool).await
}

/// Kesh eskirganini bildirish uchun versiyani oshiradi.
pub async fn bump_version(connection: &mut PgConnection, layer_id: i64) -> Result<()> {
    sqlx::query("UPDATE yergis.layers SET version = version + 1 WHERE id = $1")
        .bind(layer_id)
        .execute(connection)
        .await?;
    Ok(())
}

async fn table_fields(executor: impl PgExecutor<'_>, schema: &str, table: &str) -> Result<Vec<Field>> {
    let columns: Vec<(String, String)> = sqlx::query_as(
        "SELECT a.attname::text, t.typname::text
         FROM pg_attribute a
         JOIN pg_type t ON t.oid = a.atttypid
         JOIN pg_class c ON c.oid = a.attrelid
         JOIN pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped
           AND t.typname NOT IN ('geometry', 'geography', 'raster', 'bytea')
         ORDER BY a.attnum",
    )
    .bind(schema)
    .bind(table)
    .fetch_all(executor)
    .await?;
    Ok(columns.into_iter().map(|(name, kind)| Field { name, kind: field_type(&kind) }).collect())
}

fn field_type(postgres_type: &str) -> FieldType {
    match postgres_type {
        "int2" | "int4" | "int8" => FieldType::Integer,
        "float4" | "float8" | "numeric" => FieldType::Real,
        "bool" => FieldType::Boolean,
        "text" | "varchar" | "bpchar" => FieldType::Text,
        "date" => FieldType::Date,
        _ => FieldType::Other,
    }
}
