//! Prometheus uchun ko'rsatkichlar: so'rovlar, davomiyligi, tile kesh va baza ulanishlari.

use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
    time::Instant,
};

use axum::{
    extract::{Request, State},
    http::{HeaderMap, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

use crate::{
    error::{Error, Result},
    state::AppState,
};

/// So'rov manzilining birinchi bo'lagi bo'yicha guruhlar; qolgan hammasi `web`.
const AREAS: [&str; 8] = ["api", "tiles", "basemap", "wms", "wfs", "ogc", "arcgis", "web"];
const STATUS_CLASSES: usize = 5;
/// Soniya.
const BUCKETS: [f64; 8] = [0.005, 0.025, 0.1, 0.25, 0.5, 1.0, 5.0, 30.0];

#[derive(Default)]
struct Area {
    statuses: [AtomicU64; STATUS_CLASSES],
    buckets: [AtomicU64; BUCKETS.len()],
    count: AtomicU64,
    microseconds: AtomicU64,
}

#[derive(Default)]
pub struct Metrics {
    areas: [Area; AREAS.len()],
    pub tile_requests: AtomicU64,
    pub tile_renders: AtomicU64,
}

pub async fn track(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let started = Instant::now();
    let segment = request.uri().path().split('/').nth(1).unwrap_or_default();
    let index = AREAS.iter().position(|area| *area == segment).unwrap_or(AREAS.len() - 1);
    let response = next.run(request).await;

    let elapsed = started.elapsed();
    let area = &state.metrics.areas[index];
    let class = usize::from(response.status().as_u16() / 100).clamp(1, STATUS_CLASSES) - 1;
    area.statuses[class].fetch_add(1, Relaxed);
    area.count.fetch_add(1, Relaxed);
    area.microseconds.fetch_add(u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX), Relaxed);
    if let Some(bucket) = BUCKETS.iter().position(|limit| elapsed.as_secs_f64() <= *limit) {
        area.buckets[bucket].fetch_add(1, Relaxed);
    }
    response
}

/// Token sozlanmagan bo'lsa, manzil umuman yo'qdek javob beradi.
pub async fn report(State(state): State<AppState>, headers: HeaderMap) -> Result<Response> {
    let expected =
        state.config.metrics_token.as_deref().filter(|token| !token.is_empty()).ok_or(Error::NotFound)?;
    let given =
        headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    if given != Some(expected) {
        return Err(Error::Unauthorized);
    }
    let text = render(&state);
    Ok(([(header::CONTENT_TYPE, "text/plain; version=0.0.4")], text).into_response())
}

fn render(state: &AppState) -> String {
    let mut text = String::new();
    // `String` ga yozish xato bermaydi.
    let mut line = |content: std::fmt::Arguments<'_>| {
        let _ = writeln!(text, "{content}");
    };
    line(format_args!("# TYPE yergis_http_requests_total counter"));
    for (name, area) in AREAS.iter().zip(&state.metrics.areas) {
        for (class, count) in (1..).zip(&area.statuses) {
            let count = count.load(Relaxed);
            line(format_args!("yergis_http_requests_total{{area=\"{name}\",status=\"{class}xx\"}} {count}"));
        }
    }
    line(format_args!("# TYPE yergis_http_request_duration_seconds histogram"));
    for (name, area) in AREAS.iter().zip(&state.metrics.areas) {
        let mut total = 0;
        for (limit, count) in BUCKETS.iter().zip(&area.buckets) {
            total += count.load(Relaxed);
            line(format_args!(
                "yergis_http_request_duration_seconds_bucket{{area=\"{name}\",le=\"{limit}\"}} {total}"
            ));
        }
        let count = area.count.load(Relaxed);
        let sum = area.microseconds.load(Relaxed) as f64 / 1e6;
        line(format_args!(
            "yergis_http_request_duration_seconds_bucket{{area=\"{name}\",le=\"+Inf\"}} {count}"
        ));
        line(format_args!("yergis_http_request_duration_seconds_sum{{area=\"{name}\"}} {sum}"));
        line(format_args!("yergis_http_request_duration_seconds_count{{area=\"{name}\"}} {count}"));
    }
    line(format_args!("# TYPE yergis_tile_requests_total counter"));
    line(format_args!("yergis_tile_requests_total {}", state.metrics.tile_requests.load(Relaxed)));
    line(format_args!("# TYPE yergis_tile_renders_total counter"));
    line(format_args!("yergis_tile_renders_total {}", state.metrics.tile_renders.load(Relaxed)));
    line(format_args!("# TYPE yergis_db_connections gauge"));
    line(format_args!("yergis_db_connections{{state=\"open\"}} {}", state.pool.size()));
    line(format_args!("yergis_db_connections{{state=\"idle\"}} {}", state.pool.num_idle()));
    text
}
