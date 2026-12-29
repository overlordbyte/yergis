//! Yo'llar qatlami bo'yicha marshrut.

mod graph;

use std::{sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{State, rejection::JsonRejection},
    routing::post,
};
use futures_util::TryStreamExt;
use moka::future::Cache;
use serde_json::json;
use sqlx::PgPool;
use yergis_core::{GeometryKind, Route, RouteLeg, RouteRequest};

use self::graph::{Direction, Graph, Path, Road};
use crate::{
    auth::Principal,
    error::{Error, Result},
    extent::shared_error,
    layers::{VectorSource, record},
    sql::ident,
    state::AppState,
    wkb,
};

const MAX_STOPS: usize = 25;
/// Bundan uzoqdagi nuqta tarmoqqa tegishli emas deb hisoblanadi, metr.
const MAX_OFFSET: f64 = 5_000.0;
/// Tezligi yozilmagan yo'l uchun, km/soat.
const DEFAULT_SPEED: f64 = 50.0;
const MAX_SPEED: f64 = 200.0;
/// Xotira chegarasi: butun O'zbekiston yo'llari bundan bir necha barobar kichik.
const MAX_VERTICES: usize = 20_000_000;
const CACHED_NETWORKS: u64 = 4;
/// Baza chetdan o'zgarsa, tarmoq shu muddatda yangilanadi. YerGIS orqali tahrir darhol ko'rinadi.
const NETWORK_TTL: Duration = Duration::from_secs(600);
const TIME_LIMIT: &str = "SET LOCAL statement_timeout = '5min'";

#[derive(Clone, PartialEq, Eq, Hash)]
struct NetworkKey {
    layer_id: i64,
    version: i64,
    speed: Option<String>,
    direction: Option<String>,
}

#[derive(Clone)]
pub struct NetworkCache(Cache<NetworkKey, Arc<Graph>>);

impl NetworkCache {
    pub fn new() -> Self {
        Self(Cache::builder().max_capacity(CACHED_NETWORKS).time_to_live(NETWORK_TTL).build())
    }
}

pub fn routes() -> Router<AppState> {
    Router::new().route("/route", post(find))
}

async fn find(
    State(state): State<AppState>,
    principal: Principal,
    body: Result<Json<RouteRequest>, JsonRejection>,
) -> Result<Json<Route>> {
    // Katta tarmoqni yuklash qimmat, shuning uchun mehmonlarga yopiq.
    if principal.user().is_none() {
        return Err(Error::Unauthorized);
    }
    let Json(request) = body?;
    if !(2..=MAX_STOPS).contains(&request.stops.len()) {
        return Err(Error::bad_request(format!("marshrutda 2 tadan {MAX_STOPS} tagacha nuqta bo'lsin")));
    }
    if request.stops.iter().any(|[x, y]| !(x.abs() <= 180.0 && y.abs() <= 90.0)) {
        return Err(Error::bad_request("koordinata noto'g'ri"));
    }
    let layer = record::find(&state.pool, &principal, request.layer_id).await?;
    let source = layer.source(&state.pool).await?;
    if source.kind() != GeometryKind::Line {
        return Err(Error::bad_request("marshrut uchun chiziqli qatlam (yo'llar) kerak"));
    }
    let is_timed = request.speed_field.is_some();
    let key = NetworkKey {
        layer_id: layer.id,
        version: layer.version,
        speed: request.speed_field,
        direction: request.direction_field,
    };
    let load = load(&state.pool, &source, key.speed.as_deref(), key.direction.as_deref());
    let graph = state.networks.0.try_get_with_by_ref(&key, load).await.map_err(shared_error)?;
    let route = tokio::task::spawn_blocking(move || trace(&graph, &request.stops, is_timed))
        .await
        .map_err(|error| Error::Internal(error.to_string()))??;
    Ok(Json(route))
}

async fn load(
    pool: &PgPool,
    source: &VectorSource,
    speed: Option<&str>,
    direction: Option<&str>,
) -> Result<Arc<Graph>> {
    let column = |name: Option<&str>| match name {
        None => Ok("NULL::text".to_owned()),
        Some(name) if source.field(name).is_some() => Ok(format!("t.{}::text", ident(name))),
        Some(name) => Err(Error::bad_request(format!("«{name}» ustuni yo'q"))),
    };
    let sql = format!(
        "SELECT ST_AsBinary(ST_Transform(ST_Force2D({geom}), 4326), 'NDR'), {speed}, {direction}
         FROM {table} t WHERE {geom} IS NOT NULL",
        geom = source.geom_sql(),
        speed = column(speed)?,
        direction = column(direction)?,
        table = source.table_sql(),
    );
    let mut transaction = pool.begin().await?;
    sqlx::query(TIME_LIMIT).execute(&mut *transaction).await?;
    let mut roads = Vec::new();
    let mut vertices = 0;
    {
        let mut rows =
            sqlx::query_as::<_, (Vec<u8>, Option<String>, Option<String>)>(&sql).fetch(&mut *transaction);
        while let Some((shape, limit, oneway)) = rows.try_next().await? {
            let speed = if speed.is_some() { parse_speed(limit.as_deref()) / 3.6 } else { 1.0 };
            let direction = oneway.as_deref().map_or(Direction::Both, Direction::parse);
            for points in wkb::parse(&shape).map(|shapes| shapes.lines).unwrap_or_default() {
                vertices += points.len();
                roads.push(Road { points, speed, direction });
            }
            if vertices > MAX_VERTICES {
                return Err(Error::bad_request("yo'llar qatlami marshrut uchun juda katta"));
            }
        }
    }
    let graph = tokio::task::spawn_blocking(move || Graph::build(roads))
        .await
        .map_err(|error| Error::Internal(error.to_string()))?;
    if graph.is_empty() {
        return Err(Error::bad_request("qatlamda yo'l yo'q"));
    }
    Ok(Arc::new(graph))
}

/// `60` yoki `60 km/h`; bo'sh, nol yoki tushunarsiz qiymatda standart tezlik.
fn parse_speed(text: Option<&str>) -> f64 {
    let first = text.and_then(|text| text.split_whitespace().next()?.parse::<f64>().ok());
    first.filter(|speed| *speed >= 1.0).map_or(DEFAULT_SPEED, |speed| speed.min(MAX_SPEED))
}

fn trace(graph: &Graph, stops: &[[f64; 2]], is_timed: bool) -> Result<Route> {
    let mut positions = Vec::with_capacity(stops.len());
    for (number, stop) in (1..).zip(stops) {
        let position = graph.snap(*stop).filter(|position| position.offset <= MAX_OFFSET);
        let missing = || Error::bad_request(format!("{number}-nuqta yaqinida yo'l topilmadi"));
        positions.push(position.ok_or_else(missing)?);
    }
    let mut line: Vec<[f64; 2]> = Vec::new();
    let mut legs = Vec::with_capacity(stops.len() - 1);
    for (number, pair) in (1..).zip(positions.windows(2)) {
        let Path { points, meters, cost } = graph.route(pair[0], pair[1]).ok_or_else(|| {
            Error::bad_request(format!("{number}- va {}-nuqtalar orasida ulangan yo'l yo'q", number + 1))
        })?;
        line.extend(points);
        legs.push(RouteLeg { meters, seconds: is_timed.then_some(cost) });
    }
    line.dedup();
    // GeoJSON chizig'ida kamida ikki nuqta bo'ladi.
    if let [only] = line[..] {
        line.push(only);
    }
    Ok(Route {
        geometry: json!({ "type": "LineString", "coordinates": line }),
        meters: legs.iter().map(|leg| leg.meters).sum(),
        seconds: legs.iter().map(|leg| leg.seconds).sum(),
        legs,
    })
}
