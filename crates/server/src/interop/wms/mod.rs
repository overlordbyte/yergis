//! WMS 1.1.1 va 1.3.0: tayyor xarita rasmi. Vector tile'ni tushunmaydigan dasturlar uchun.

mod capabilities;
mod render;

use std::collections::HashMap;

use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;
use sqlx::PgPool;
use tokio::task::spawn_blocking;

use self::render::Canvas;
use super::base_url;
use crate::{
    auth::Principal,
    error::{Error, Result},
    extent::{ExtentCache, SearchBox},
    features::store::{self, BoundingBox, Selection},
    layers::{
        LayerRecord, VectorSource,
        publish::{WEB_MERCATOR, WGS84},
        record,
    },
    sql::ident,
    state::AppState,
};

const MAX_SIDE: u32 = 4096;
const MAX_LAYERS: usize = 32;
const MAX_FEATURES: i64 = 100_000;
/// Rasm chetidagi chiziq va belgilar kesilib qolmasligi uchun zaxira, piksel.
const MARGIN: f64 = 40.0;
const CLICK_TOLERANCE: f64 = 5.0;
const EARTH_RADIUS: f64 = 6_378_137.0;
const MAX_LATITUDE: f64 = 85.051_128;

/// Kalitlari kichik harfga o'girilgan parametrlar: WMS ularning registrini farqlamaydi.
struct Parameters(HashMap<String, String>);

impl Parameters {
    fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(|value| value.trim()).filter(|value| !value.is_empty())
    }

    fn require(&self, name: &str) -> Result<&str> {
        self.get(name).ok_or_else(|| Error::BadRequest(format!("{} parametri kerak", name.to_uppercase())))
    }

    fn number(&self, name: &str) -> Result<u32> {
        self.require(name)?
            .parse()
            .map_err(|_| Error::BadRequest(format!("{} butun son bo'lishi kerak", name.to_uppercase())))
    }

    fn is_legacy(&self) -> bool {
        self.get("version").is_some_and(|version| version.starts_with("1.1") || version.starts_with("1.0"))
    }
}

/// So'ralgan rasm hududi.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Viewport {
    /// `[g'arb, janub, sharq, shimol]`, `srid` tizimida.
    bounds: [f64; 4],
    srid: i32,
    width: u32,
    height: u32,
}

impl Viewport {
    fn parse(parameters: &Parameters) -> Result<Self> {
        let legacy = parameters.is_legacy();
        let name = parameters.require(if legacy { "srs" } else { "crs" })?.to_uppercase();
        let srid = match name.as_str() {
            "EPSG:3857" | "EPSG:900913" => WEB_MERCATOR,
            "EPSG:4326" | "CRS:84" => WGS84,
            _ => {
                return Err(Error::BadRequest(format!(
                    "{name} qo'llanmaydi: EPSG:3857 yoki EPSG:4326 kerak"
                )));
            }
        };
        let mut bounds = BoundingBox::parse(parameters.require("bbox")?, srid)?.corners;
        // WMS 1.3.0 da EPSG:4326 o'qlari teskari: avval kenglik, keyin uzunlik.
        if !legacy && name == "EPSG:4326" {
            bounds = [bounds[1], bounds[0], bounds[3], bounds[2]];
        }
        let (width, height) = (parameters.number("width")?, parameters.number("height")?);
        if !(1..=MAX_SIDE).contains(&width) || !(1..=MAX_SIDE).contains(&height) {
            return Err(Error::BadRequest(format!("rasm o'lchami 1–{MAX_SIDE} piksel bo'lsin")));
        }
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
            return Err(Error::bad_request("BBOX noto'g'ri"));
        }
        Ok(Self { bounds, srid, width, height })
    }

    /// Bitta pikselning o'lchami, xarita birligida.
    fn pixel(&self) -> [f64; 2] {
        let [west, south, east, north] = self.bounds;
        [(east - west) / f64::from(self.width), (north - south) / f64::from(self.height)]
    }

    fn with_margin(&self, pixels: f64) -> [f64; 4] {
        let [x, y] = self.pixel().map(|size| size * pixels);
        let [west, south, east, north] = self.bounds;
        [west - x, south - y, east + x, north + y]
    }

    /// Chegarani Web Mercator'da qaytaradi.
    fn mercator(&self, bounds: [f64; 4]) -> [f64; 4] {
        if self.srid == WEB_MERCATOR {
            return bounds;
        }
        let x = |longitude: f64| EARTH_RADIUS * longitude.clamp(-180.0, 180.0).to_radians();
        let y = |latitude: f64| {
            EARTH_RADIUS * latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians().tan().asinh()
        };
        [x(bounds[0]), y(bounds[1]), x(bounds[2]), y(bounds[3])]
    }

    /// MapLibre'dagi masshtab raqami (512 pikselli tile): qatlam chegaralari veb-xarita bilan bir xil ishlaydi.
    fn zoom(&self) -> f64 {
        let [west, _, east, _] = self.mercator(self.bounds);
        let resolution = (east - west) / f64::from(self.width);
        (std::f64::consts::TAU * EARTH_RADIUS / 512.0 / resolution).log2()
    }
}

pub async fn handle(
    State(state): State<AppState>,
    principal: Principal,
    Query(raw): Query<HashMap<String, String>>,
    headers: HeaderMap,
) -> Response {
    let parameters = Parameters(raw.into_iter().map(|(name, value)| (name.to_lowercase(), value)).collect());
    let request = parameters.get("request").unwrap_or_default().to_lowercase();
    let outcome = match request.as_str() {
        "getcapabilities" => describe(&state, &principal, &parameters, &headers).await,
        "getmap" => map(&state, &principal, &parameters).await,
        "getfeatureinfo" => feature_info(&state, &principal, &parameters).await,
        _ => Err(Error::bad_request("REQUEST: GetCapabilities, GetMap yoki GetFeatureInfo")),
    };
    outcome.unwrap_or_else(|error| exception(&error, parameters.is_legacy()))
}

fn exception(error: &Error, legacy: bool) -> Response {
    let (status, message) = error.status_and_message();
    ([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], capabilities::exception(&message, legacy))
        .into_response()
        .with_status(status)
}

trait WithStatus {
    fn with_status(self, status: StatusCode) -> Self;
}

impl WithStatus for Response {
    fn with_status(mut self, status: StatusCode) -> Self {
        *self.status_mut() = status;
        self
    }
}

async fn describe(
    state: &AppState,
    principal: &Principal,
    parameters: &Parameters,
    headers: &HeaderMap,
) -> Result<Response> {
    let mut layers = record::list(&state.pool, principal).await?;
    layers.retain(LayerRecord::is_vector);
    let url = format!("{}/wms?", base_url(headers));
    let xml = capabilities::document(&url, &layers, parameters.is_legacy());
    Ok(([(header::CONTENT_TYPE, "text/xml; charset=utf-8")], xml).into_response())
}

async fn map(state: &AppState, principal: &Principal, parameters: &Parameters) -> Result<Response> {
    let viewport = Viewport::parse(parameters)?;
    if let Some(format) = parameters.get("format").filter(|format| !format.starts_with("image/png")) {
        return Err(Error::BadRequest(format!("{format} qo'llanmaydi, faqat image/png")));
    }
    let transparent = parameters.get("transparent").is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let background = if transparent { None } else { Some(background(parameters.get("bgcolor"))?) };

    let layers = requested_layers(&state.pool, principal, parameters.require("layers")?).await?;
    let zoom = viewport.zoom();
    let mut drawings = Vec::with_capacity(layers.len());
    for layer in layers {
        if zoom < f64::from(layer.min_zoom) || zoom >= f64::from(layer.max_zoom) {
            continue;
        }
        let source = layer.source(&state.pool).await?;
        let shapes = shapes(&state.pool, &state.extents, &layer, &source, viewport).await?;
        drawings.push((layer.style.0, shapes));
    }
    // Chizish protsessorni band qiladi, boshqa so'rovlarni to'xtatib qo'ymasin.
    let png = spawn_blocking(move || {
        let mut canvas = Canvas::new(viewport, background)?;
        for (style, shapes) in &drawings {
            canvas.draw(style, shapes);
        }
        canvas.into_png()
    })
    .await
    .map_err(|error| Error::Internal(error.to_string()))??;
    let headers = [(header::CONTENT_TYPE, "image/png"), (header::CACHE_CONTROL, "private, no-cache")];
    Ok((headers, png).into_response())
}

fn background(text: Option<&str>) -> Result<[u8; 3]> {
    let Some(text) = text else { return Ok([255; 3]) };
    let digits = text.trim_start_matches("0x").trim_start_matches("0X");
    let bytes = hex::decode(digits).ok().and_then(|bytes| <[u8; 3]>::try_from(bytes).ok());
    bytes.ok_or_else(|| Error::bad_request("BGCOLOR 0xRRGGBB ko'rinishida bo'lsin"))
}

/// Ro'yxatdagi birinchi qatlam eng pastda chiziladi.
async fn requested_layers(pool: &PgPool, principal: &Principal, names: &str) -> Result<Vec<LayerRecord>> {
    let names: Vec<&str> = names.split(',').map(str::trim).collect();
    if names.len() > MAX_LAYERS {
        return Err(Error::BadRequest(format!("bir so'rovda {MAX_LAYERS} tadan ko'p qatlam bo'lmasin")));
    }
    let mut layers = Vec::with_capacity(names.len());
    for name in names {
        let layer = record::find_by_name(pool, principal, name).await?;
        if !layer.is_vector() {
            return Err(Error::NotFound);
        }
        layers.push(layer);
    }
    Ok(layers)
}

/// Rasm hududidagi geometriyalar, WKB ko'rinishida: pikselgacha soddalashtirilgan va qirqilgan.
async fn shapes(
    pool: &PgPool,
    extents: &ExtentCache,
    layer: &LayerRecord,
    source: &VectorSource,
    viewport: Viewport,
) -> Result<Vec<render::Shape>> {
    let clip = viewport.with_margin(MARGIN);
    let Some(search_box) = extents.search_box(pool, layer, source, viewport.mercator(clip)).await? else {
        return Ok(Vec::new());
    };
    // Ranglash ustuni keyin jadvaldan olib tashlangan bo'lsa, qatlam bitta rangda chiziladi.
    let field = layer.style.category.as_ref().and_then(|category| source.field(&category.field));
    let category =
        field.map_or_else(|| "NULL::text".into(), |field| format!("t.{}::text", ident(&field.name)));
    let sql = format!(
        "SELECT category, ST_AsBinary(ST_ClipByBox2D(ST_Simplify(g, $5, true), ST_MakeEnvelope($1, $2, $3, $4)::box2d), 'NDR')
         FROM (SELECT ST_Transform(ST_CurveToLine(ST_Force2D({geom})), {srid}) AS g, {category} AS category
               FROM {table} t WHERE {search} ORDER BY {id} LIMIT {MAX_FEATURES}) s
         WHERE g IS NOT NULL",
        geom = source.geom_sql(),
        srid = viewport.srid,
        category = category,
        table = source.table_sql(),
        search = SearchBox::sql(source, 6),
        id = source.id_sql(),
    );
    let [x, y] = viewport.pixel();
    let mut query = sqlx::query_as(&sql);
    for number in clip.into_iter().chain([x.min(y) / 2.0]).chain(search_box.parameters()) {
        query = query.bind(number);
    }
    Ok(query.fetch_all(pool).await?)
}

async fn feature_info(state: &AppState, principal: &Principal, parameters: &Parameters) -> Result<Response> {
    let viewport = Viewport::parse(parameters)?;
    let (column, row) = if parameters.is_legacy() { ("x", "y") } else { ("i", "j") };
    let (column, row) = (f64::from(parameters.number(column)?), f64::from(parameters.number(row)?));
    let limit =
        parameters.get("feature_count").and_then(|text| text.parse().ok()).unwrap_or(1_i64).clamp(1, 50);

    let [width, height] = viewport.pixel();
    let [west, _, _, north] = viewport.bounds;
    let corners = [
        west + (column - CLICK_TOLERANCE) * width,
        north - (row + CLICK_TOLERANCE) * height,
        west + (column + CLICK_TOLERANCE) * width,
        north - (row - CLICK_TOLERANCE) * height,
    ];
    let bbox = Some(BoundingBox { corners, srid: viewport.srid });
    let mut found = Vec::new();
    for layer in requested_layers(&state.pool, principal, parameters.require("query_layers")?).await? {
        let source = layer.source(&state.pool).await?;
        let selection = Selection { bbox, limit, ..Selection::default() };
        found.push((layer, store::select(&state.pool, &source, &selection).await?));
    }

    let format = parameters.get("info_format").unwrap_or("text/plain");
    if format.contains("json") {
        let features: Vec<_> = found.into_iter().flat_map(|(_, features)| features).collect();
        let body = json!({ "type": "FeatureCollection", "features": features });
        return Ok(([(header::CONTENT_TYPE, "application/json")], body.to_string()).into_response());
    }
    if format != "text/plain" {
        return Err(Error::BadRequest(format!("{format} qo'llanmaydi: text/plain yoki application/json")));
    }
    let mut text = String::new();
    for (layer, features) in found {
        for feature in features {
            text.push_str(&format!("{} · {}\n", layer.title, feature.id.unwrap_or_default()));
            for (name, value) in &feature.properties {
                let value = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
                text.push_str(&format!("  {name} = {value}\n"));
            }
        }
    }
    Ok(([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], text).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viewport(query: &[(&str, &str)]) -> Result<Viewport> {
        let size = [("width", "200"), ("height", "100")];
        let all = query.iter().chain(&size).map(|(name, value)| ((*name).to_owned(), (*value).to_owned()));
        Viewport::parse(&Parameters(all.collect()))
    }

    #[test]
    fn axis_order_depends_on_the_version() {
        let expected = Some([60.0, 37.0, 70.0, 42.0]);
        let bounds = |query: &[(&str, &str)]| viewport(query).ok().map(|viewport| viewport.bounds);
        assert_eq!(bounds(&[("version", "1.3.0"), ("crs", "EPSG:4326"), ("bbox", "37,60,42,70")]), expected);
        assert_eq!(bounds(&[("version", "1.3.0"), ("crs", "CRS:84"), ("bbox", "60,37,70,42")]), expected);
        assert_eq!(bounds(&[("version", "1.1.1"), ("srs", "EPSG:4326"), ("bbox", "60,37,70,42")]), expected);
    }

    #[test]
    fn zoom_matches_the_web_map() {
        let half = std::f64::consts::PI * EARTH_RADIUS;
        let world =
            Viewport { bounds: [-half, -half, half, half], srid: WEB_MERCATOR, width: 1024, height: 1024 };
        assert!((world.zoom() - 1.0).abs() < 1e-9);
    }
}
