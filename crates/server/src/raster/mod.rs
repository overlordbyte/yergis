//! Rastr qatlamlar: papkadagi `GeoTIFF` fayllar xarita proyeksiyasiga o'girib chiziladi.
//!
//! Koordinatalarni `PostGIS` o'giradi, lekin har bir pikselni emas: siyrak to'r nuqtalari o'giriladi,
//! oralig'i chiziqli to'ldiriladi. Bitta tile ichida bu xato pikseldan ancha kichik.

mod geotiff;

use std::path::{Path, PathBuf};

use sqlx::PgPool;
use tiny_skia::{ColorU8, IntSize, Pixmap};
use tokio::task::spawn_blocking;
use yergis_core::RasterFile;

use self::geotiff::{GeoTiff, Reader};
use crate::{
    error::{Error, Result},
    layers::publish::WEB_MERCATOR,
    viewport::Viewport,
};

/// To'rning bir tomondagi oraliqlari soni.
const GRID: usize = 16;
const JPEG_QUALITY: u8 = 85;

async fn blocking<T: Send + 'static>(job: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    spawn_blocking(job).await.map_err(|error| Error::Internal(error.to_string()))?
}

fn is_tiff(name: &str) -> bool {
    let extension = Path::new(name).extension().map(|extension| extension.to_ascii_lowercase());
    extension.is_some_and(|extension| extension == "tif" || extension == "tiff")
}

/// Papkadagi fayl. Nom ichida yo'l bo'lsa (`../`), rad etiladi.
fn locate(directory: Option<&Path>, name: &str) -> Result<PathBuf> {
    let directory = directory.ok_or_else(|| Error::bad_request("YERGIS_RASTER_DIR sozlanmagan"))?;
    let is_plain = Path::new(name).file_name().is_some_and(|file_name| file_name == name);
    if is_plain && is_tiff(name) { Ok(directory.join(name)) } else { Err(Error::NotFound) }
}

/// Papkadagi barcha TIFF fayllar va ularni nima uchun ulab bo'lmasligi.
pub async fn list(directory: Option<PathBuf>) -> Result<Vec<RasterFile>> {
    let Some(directory) = directory else { return Ok(Vec::new()) };
    blocking(move || {
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&directory).map_err(Error::Io)? {
            let entry = entry.map_err(Error::Io)?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            if is_tiff(&name) {
                let problem = GeoTiff::open(&entry.path()).err().map(|error| error.to_string());
                files.push(RasterFile { name, problem });
            }
        }
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    })
    .await
}

/// Faylni tekshiradi va uning Web Mercator'dagi qamrovini qaytaradi.
pub async fn inspect(pool: &PgPool, directory: Option<&Path>, name: &str) -> Result<[f64; 4]> {
    let path = locate(directory, name)?;
    let image = blocking(move || GeoTiff::open(&path)).await?;
    let [west, south, east, north] = image.bounds();
    let step = (east - west).max(north - south) / GRID as f64;
    let (west, south, east, north): (f64, f64, f64, f64) = sqlx::query_as(
        "SELECT ST_XMin(e), ST_YMin(e), ST_XMax(e), ST_YMax(e) FROM (
            SELECT ST_Transform(ST_Segmentize(ST_MakeEnvelope($1, $2, $3, $4, $5), $6::float8), 3857) AS e) s",
    )
    .bind(west)
    .bind(south)
    .bind(east)
    .bind(north)
    .bind(image.srid)
    .bind(step)
    .fetch_one(pool)
    .await?;
    Ok([west, south, east, north])
}

/// Rasmni so'ralgan hududga moslab chizadi; u yerda rastr bo'lmasa, `None`.
pub async fn draw(
    pool: &PgPool,
    directory: Option<&Path>,
    name: &str,
    extent: [f64; 4],
    viewport: Viewport,
) -> Result<Option<Pixmap>> {
    let path = locate(directory, name)?;
    let Some(area) = intersect(viewport.bounds, viewport.local_from_mercator(extent)) else {
        return Ok(None);
    };
    let image = blocking(move || GeoTiff::open(&path)).await?;
    let grid = Grid::new(pool, area, viewport.srid, image.srid).await?;
    blocking(move || render(&image, &grid, viewport)).await
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let area = [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])];
    (area[0] < area[2] && area[1] < area[3]).then_some(area)
}

/// Xarita koordinatasidan rastr koordinatasiga o'tkazadigan to'r.
struct Grid {
    area: [f64; 4],
    /// `GRID + 1` ta qator, har birida `GRID + 1` ta nuqta.
    nodes: Vec<[f64; 2]>,
}

impl Grid {
    async fn new(pool: &PgPool, area: [f64; 4], from: i32, to: i32) -> Result<Self> {
        let [west, south, east, north] = area;
        let share = |index: usize| index as f64 / GRID as f64;
        let nodes: Vec<[f64; 2]> = (0..=GRID)
            .flat_map(|row| (0..=GRID).map(move |column| (row, column)))
            .map(|(row, column)| [west + (east - west) * share(column), south + (north - south) * share(row)])
            .collect();
        if from == to {
            return Ok(Self { area, nodes });
        }
        let (xs, ys): (Vec<f64>, Vec<f64>) = nodes.iter().map(|[x, y]| (*x, *y)).unzip();
        let nodes: Vec<(f64, f64)> = sqlx::query_as(
            "SELECT ST_X(p), ST_Y(p) FROM (
                SELECT ST_Transform(ST_SetSRID(ST_MakePoint(x, y), $3), $4) AS p, n
                FROM unnest($1::float8[], $2::float8[]) WITH ORDINALITY AS u (x, y, n)) s
             ORDER BY n",
        )
        .bind(xs)
        .bind(ys)
        .bind(from)
        .bind(to)
        .fetch_all(pool)
        .await?;
        Ok(Self { area, nodes: nodes.into_iter().map(|(x, y)| [x, y]).collect() })
    }

    fn at(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [west, south, east, north] = self.area;
        let cell = |share: f64| {
            let position = share.clamp(0.0, 1.0) * GRID as f64;
            let index = (position as usize).min(GRID - 1);
            (index, position - index as f64)
        };
        let (column, right) = cell((x - west) / (east - west));
        let (row, up) = cell((y - south) / (north - south));
        let node = |row: usize, column: usize| self.nodes[row * (GRID + 1) + column];
        let (a, b) = (node(row, column), node(row, column + 1));
        let (c, d) = (node(row + 1, column), node(row + 1, column + 1));
        [0, 1].map(|axis| {
            let bottom = a[axis] + (b[axis] - a[axis]) * right;
            let top = c[axis] + (d[axis] - c[axis]) * right;
            bottom + (top - bottom) * up
        })
    }
}

fn render(image: &GeoTiff, grid: &Grid, viewport: Viewport) -> Result<Option<Pixmap>> {
    let [width, height] = viewport.pixel();
    let [west, _, _, north] = viewport.bounds;
    let [area_west, area_south, area_east, area_north] = grid.area;
    let middle = [f64::midpoint(area_west, area_east), f64::midpoint(area_south, area_north)];
    let (here, beside) = (grid.at(middle), grid.at([middle[0] + width, middle[1]]));
    let mut reader: Reader = image.reader((beside[0] - here[0]).hypot(beside[1] - here[1]))?;

    let mut pixels = Vec::with_capacity(viewport.width as usize * viewport.height as usize * 4);
    let mut is_visible = false;
    for row in 0..viewport.height {
        let y = north - (f64::from(row) + 0.5) * height;
        for column in 0..viewport.width {
            let x = west + (f64::from(column) + 0.5) * width;
            let is_inside = (area_west..=area_east).contains(&x) && (area_south..=area_north).contains(&y);
            let [red, green, blue, alpha] = if is_inside { reader.sample(grid.at([x, y]))? } else { [0; 4] };
            is_visible |= alpha > 0;
            let color = ColorU8::from_rgba(red, green, blue, alpha).premultiply();
            pixels.extend([color.red(), color.green(), color.blue(), color.alpha()]);
        }
    }
    let size = IntSize::from_wh(viewport.width, viewport.height);
    Ok(size.filter(|_| is_visible).and_then(|size| Pixmap::from_vec(pixels, size)))
}

/// To'liq yopilgan tile JPEG bo'ladi (bir necha barobar yengil), shaffof joyi bori – PNG.
pub fn encode(pixmap: &Pixmap) -> Result<Vec<u8>> {
    let failed = |error: String| Error::Internal(format!("rasm yaratilmadi: {error}"));
    if pixmap.pixels().iter().any(|pixel| pixel.alpha() < 255) {
        return pixmap.encode_png().map_err(|error| failed(error.to_string()));
    }
    let side = |length: u32| u16::try_from(length).map_err(|error| failed(error.to_string()));
    let (width, height) = (side(pixmap.width())?, side(pixmap.height())?);
    let mut bytes = Vec::new();
    jpeg_encoder::Encoder::new(&mut bytes, JPEG_QUALITY)
        .encode(pixmap.data(), width, height, jpeg_encoder::ColorType::Rgba)
        .map_err(|error| failed(error.to_string()))?;
    Ok(bytes)
}

/// Tile o'lchami: 256 piksel, Web Mercator.
pub const fn tile_viewport(bounds: [f64; 4]) -> Viewport {
    Viewport { bounds, srid: WEB_MERCATOR, width: 256, height: 256 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_tiff_names_are_allowed() {
        let directory = Some(Path::new("/data"));
        assert_eq!(locate(directory, "orto.TIF").ok(), Some(PathBuf::from("/data/orto.TIF")));
        for name in ["../a.tif", "/etc/a.tif", "b/a.tif", "a.txt", "..", ""] {
            assert!(locate(directory, name).is_err(), "{name}");
        }
    }

    #[test]
    fn grid_interpolates_linearly() {
        let share = |index: usize| index as f64 / GRID as f64;
        let nodes = (0..=GRID)
            .flat_map(|row| (0..=GRID).map(move |column| [share(column) * 100.0, share(row) * 10.0]));
        let grid = Grid { area: [0.0, 0.0, 1.0, 1.0], nodes: nodes.collect() };
        let [x, y] = grid.at([0.33, 0.77]);
        assert!((x - 33.0).abs() < 1e-9 && (y - 7.7).abs() < 1e-9);
    }
}
