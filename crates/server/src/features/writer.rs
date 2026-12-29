//! Obyektlarni o'zgartirish. Har bir yo'l (web, ArcGIS) shu yerdan o'tadi, shuning uchun tarix, jurnal va
//! kesh versiyasi hech qachon unutilmaydi.

use serde_json::{Map, Value};
use sqlx::{PgConnection, types::Json};

use super::store::{Edit, Shape, properties_sql, revision_sql};
use crate::{
    admin::audit,
    error::{Error, Result},
    layers::{VectorSource, record::bump_version},
    sql::ident,
};

#[derive(Clone, Copy)]
enum Action {
    Create,
    Update,
    Delete,
}

impl Action {
    const fn name(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Delete => "delete",
        }
    }
}

pub struct Writer<'a> {
    pub connection: &'a mut PgConnection,
    pub source: &'a VectorSource,
    pub username: Option<&'a str>,
}

impl Writer<'_> {
    pub async fn insert(&mut self, edit: Edit) -> Result<i64> {
        let source = self.source;
        let Shape { geojson, srid } = edit.geometry.ok_or_else(|| Error::bad_request("geometriya kerak"))?;
        validate_geometry(self.connection, source, &geojson).await?;
        let columns = known_columns(source, &edit.properties)?;
        let names: String = columns.iter().map(|name| format!("{name}, ")).collect();
        let values: String = columns.iter().map(|name| format!("r.{name}, ")).collect();
        let table = source.table_sql();
        let id = sqlx::query_scalar(&format!(
            "INSERT INTO {table} ({names}{geom})
             SELECT {values}{geometry} FROM jsonb_populate_record(NULL::{table}, $1) r
             RETURNING {id}::bigint",
            geom = ident(&source.geom_column),
            geometry = geometry_sql(source, "$2", srid),
            id = ident(&source.id_column),
        ))
        .bind(Json(edit.properties))
        .bind(geojson)
        .fetch_one(&mut *self.connection)
        .await?;
        self.record_creation(id).await?;
        Ok(id)
    }

    /// Faqat yuborilgan xossalarni o'zgartiradi. `revision` mos kelmasa, `Conflict`.
    pub async fn update(&mut self, id: i64, edit: Edit, revision: Option<&str>) -> Result<()> {
        let source = self.source;
        let mut assignments: Vec<String> = known_columns(source, &edit.properties)?
            .iter()
            .map(|name| format!("{name} = r.{name}"))
            .collect();
        if let Some(Shape { geojson, srid }) = &edit.geometry {
            validate_geometry(self.connection, source, geojson).await?;
            let geometry = geometry_sql(source, "g.geometry", *srid);
            assignments.push(format!("{} = {geometry}", ident(&source.geom_column)));
        }
        if assignments.is_empty() {
            return Err(Error::bad_request("o'zgartirish uchun qiymat yo'q"));
        }
        self.lock(id, revision).await?;
        self.record_change(id, Action::Update).await?;
        let table = source.table_sql();
        sqlx::query(&format!(
            "UPDATE {table} t SET {assignments}
             FROM jsonb_populate_record(NULL::{table}, $1) r, (SELECT $2::jsonb AS geometry) g
             WHERE {id} = $3",
            assignments = assignments.join(", "),
            id = source.id_sql(),
        ))
        .bind(Json(edit.properties))
        .bind(edit.geometry.map(|shape| shape.geojson))
        .bind(id)
        .execute(&mut *self.connection)
        .await?;
        Ok(())
    }

    pub async fn delete(&mut self, id: i64, revision: Option<&str>) -> Result<()> {
        self.lock(id, revision).await?;
        self.record_change(id, Action::Delete).await?;
        sqlx::query(&format!(
            "DELETE FROM {} t WHERE {} = $1",
            self.source.table_sql(),
            self.source.id_sql()
        ))
        .bind(id)
        .execute(&mut *self.connection)
        .await?;
        Ok(())
    }

    /// Obyektni tarixdagi holatiga qaytaradi; o'chirilgan bo'lsa, eski raqami bilan tiklaydi.
    pub async fn restore(&mut self, history_id: i64) -> Result<i64> {
        let source = self.source;
        let id: i64 = sqlx::query_scalar(
            "SELECT feature_id FROM yergis.feature_history
             WHERE id = $1 AND layer_id = $2 AND properties IS NOT NULL",
        )
        .bind(history_id)
        .bind(source.layer_id)
        .fetch_optional(&mut *self.connection)
        .await?
        .ok_or(Error::NotFound)?;

        let table = source.table_sql();
        let geom = ident(&source.geom_column);
        let names: Vec<String> = source.fields.iter().map(|field| ident(&field.name)).collect();
        let past = format!(
            "FROM yergis.feature_history h, jsonb_populate_record(NULL::{table}, h.properties) r WHERE h.id = $1"
        );
        let sql = match self.lock(id, None).await {
            Ok(()) => {
                self.record_change(id, Action::Update).await?;
                // Tarixdan keyin qo'shilgan ustunlar o'z qiymatida qoladi.
                let assignments: String = source
                    .fields
                    .iter()
                    .zip(&names)
                    .map(|(field, name)| {
                        let key = field.name.replace('\'', "''");
                        format!("{name} = CASE WHEN h.properties ? '{key}' THEN r.{name} ELSE t.{name} END, ")
                    })
                    .collect();
                format!(
                    "UPDATE {table} t SET {assignments}{geom} = h.geom {past} AND {} = h.feature_id",
                    source.id_sql()
                )
            }
            Err(Error::NotFound) => {
                let columns: String = names.iter().map(|name| format!("{name}, ")).collect();
                let values: String = names.iter().map(|name| format!("r.{name}, ")).collect();
                format!(
                    "INSERT INTO {table} ({columns}{geom}, {id}) OVERRIDING SYSTEM VALUE
                     SELECT {values}h.geom, h.feature_id {past}",
                    id = ident(&source.id_column),
                )
            }
            Err(error) => return Err(error),
        };
        let is_insert = sql.starts_with("INSERT");
        sqlx::query(&sql).bind(history_id).execute(&mut *self.connection).await?;
        if is_insert {
            self.record_creation(id).await?;
        }
        Ok(id)
    }

    /// Yozuvni tranzaksiya oxirigacha band qiladi va u kutilgan holatdaligini tekshiradi.
    async fn lock(&mut self, id: i64, revision: Option<&str>) -> Result<()> {
        let sql = format!("{} WHERE {} = $1 FOR UPDATE", revision_sql(self.source), self.source.id_sql());
        let current: String = sqlx::query_scalar(&sql)
            .bind(id)
            .fetch_optional(&mut *self.connection)
            .await?
            .ok_or(Error::NotFound)?;
        if revision.is_some_and(|revision| revision != current) {
            return Err(Error::Conflict(
                "bu obyektni siz ochganingizdan keyin boshqa foydalanuvchi o'zgartirdi, uni qayta oching"
                    .into(),
            ));
        }
        Ok(())
    }

    /// O'zgarishdan oldin chaqiriladi: hozirgi holatni tarixga ko'chiradi.
    async fn record_change(&mut self, id: i64, action: Action) -> Result<()> {
        sqlx::query(&format!(
            "INSERT INTO yergis.feature_history (layer_id, feature_id, username, action, properties, geom)
             SELECT $1, $2, $3, $4, {properties}, {geom} FROM {table} t WHERE {id} = $2",
            properties = properties_sql(self.source),
            geom = self.source.geom_sql(),
            table = self.source.table_sql(),
            id = self.source.id_sql(),
        ))
        .bind(self.source.layer_id)
        .bind(id)
        .bind(self.username)
        .bind(action.name())
        .execute(&mut *self.connection)
        .await?;
        self.announce(id, action).await
    }

    async fn record_creation(&mut self, id: i64) -> Result<()> {
        sqlx::query(
            "INSERT INTO yergis.feature_history (layer_id, feature_id, username, action)
             VALUES ($1, $2, $3, 'create')",
        )
        .bind(self.source.layer_id)
        .bind(id)
        .bind(self.username)
        .execute(&mut *self.connection)
        .await?;
        self.announce(id, Action::Create).await
    }

    async fn announce(&mut self, id: i64, action: Action) -> Result<()> {
        let target = format!("{}/{id}", self.source.layer_name);
        let action = format!("feature.{}", action.name());
        audit::record(&mut *self.connection, self.username, &action, &target).await?;
        bump_version(self.connection, self.source.layer_id).await
    }
}

fn known_columns(source: &VectorSource, properties: &Map<String, Value>) -> Result<Vec<String>> {
    properties
        .keys()
        .map(|name| match source.field(name) {
            Some(field) => Ok(ident(&field.name)),
            None => Err(Error::BadRequest(format!("`{name}` ustuni yo'q"))),
        })
        .collect()
}

/// `GeoJSON` parametrini qatlam tizimi va turiga o'giradigan ifoda.
fn geometry_sql(source: &VectorSource, input: &str, srid: i32) -> String {
    let geometry =
        format!("ST_Transform(ST_SetSRID(ST_GeomFromGeoJSON({input}::jsonb), {srid}), {})", source.srid);
    if source.geometry_type.to_ascii_uppercase().starts_with("MULTI") {
        format!("ST_Multi({geometry})")
    } else {
        geometry
    }
}

/// O'zini kesib o'tgan poligon kabi buzuq shakllarni bazaga o'tkazmaydi.
async fn validate_geometry(
    connection: &mut PgConnection,
    source: &VectorSource,
    geometry: &Value,
) -> Result<()> {
    let kind = geometry.get("type").and_then(Value::as_str).unwrap_or_default();
    let expected = source.geometry_type.to_ascii_uppercase();
    let given = kind.to_ascii_uppercase();
    if expected != "GEOMETRY" && given != expected && format!("MULTI{given}") != expected {
        return Err(Error::BadRequest(format!("bu qatlam {expected} turini kutadi, kelgani: {kind}")));
    }
    let reason: Option<String> = sqlx::query_scalar(
        "SELECT CASE WHEN ST_IsEmpty(g) THEN 'bo''sh geometriya'
                     WHEN NOT ST_IsValid(g) THEN ST_IsValidReason(g) END
         FROM (SELECT ST_GeomFromGeoJSON($1::jsonb) AS g) s",
    )
    .bind(geometry)
    .fetch_one(connection)
    .await
    .map_err(|error| match error {
        // PostGIS GeoJSON xatolarini umumiy XX000 kodi bilan qaytaradi.
        sqlx::Error::Database(cause) => Error::BadRequest(format!("GeoJSON noto'g'ri: {}", cause.message())),
        other => other.into(),
    })?;
    match reason {
        Some(reason) => Err(Error::BadRequest(format!("geometriya yaroqsiz: {reason}"))),
        None => Ok(()),
    }
}
