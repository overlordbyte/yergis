//! `GeoTIFF` / COG o'qish: 8 bitli kulrang, RGB, RGBA va YCbCr (JPEG).

use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

use tiff::{
    ColorType, TiffError,
    decoder::{Decoder, DecodingResult},
    tags::Tag,
};

use crate::error::{Error, Result};

/// Undan katta fayl kichraytirilgan nusxalarsiz (overview) juda sekin ochiladi.
const MAX_PLAIN_SIDE: u32 = 4096;
const MAX_CHUNK_PIXELS: u64 = 16 * 1024 * 1024;
const ADVICE: &str =
    "faylni `gdal_translate -of COG -co COMPRESS=JPEG kirish.tif chiqish.tif` bilan tayyorlang";

const REDUCED_IMAGE: u32 = 1;
const MASK_IMAGE: u32 = 4;
const GEOGRAPHIC_CRS_KEY: u16 = 2048;
const PROJECTED_CRS_KEY: u16 = 3072;
const RASTER_TYPE_KEY: u16 = 1025;
const PIXEL_IS_POINT: u16 = 2;
const USER_DEFINED: u16 = 32_767;

#[derive(Debug, Clone, Copy)]
struct Level {
    index: usize,
    width: u32,
    height: u32,
}

/// Faylning tuzilishi; piksellar [`Reader`] orqali o'qiladi.
#[derive(Debug, Clone)]
pub struct GeoTiff {
    path: PathBuf,
    pub srid: i32,
    /// Chap yuqori burchak.
    origin: [f64; 2],
    /// Pikselning eni va bo'yi, ikkalasi ham musbat.
    pixel: [f64; 2],
    /// To'liq o'lchamdan eng kichigigacha.
    levels: Vec<Level>,
    nodata: Option<u8>,
}

fn unreadable(error: &TiffError) -> Error {
    Error::BadRequest(format!("TIFF o'qilmadi: {error}"))
}

fn open(path: &Path) -> Result<Decoder<BufReader<File>>> {
    let file = File::open(path).map_err(Error::Io)?;
    Decoder::new(BufReader::new(file)).map_err(|error| unreadable(&error))
}

impl GeoTiff {
    pub fn open(path: &Path) -> Result<Self> {
        let mut decoder = open(path)?;
        let (origin, pixel) = placement(&mut decoder)?;
        let (srid, is_point) = coordinate_system(&mut decoder)?;
        let color = decoder.colortype().map_err(|error| unreadable(&error))?;
        channels(color).ok_or_else(|| {
            Error::BadRequest(format!("{color:?} ranglar qo'llanmaydi, 8 bitli rasm kerak: {ADVICE} (16 bitli fayl uchun `-ot Byte -scale` ham qo'shing)"))
        })?;
        if decoder.find_tag_unsigned::<u16>(Tag::PlanarConfiguration).ok().flatten() == Some(2) {
            return Err(Error::BadRequest(format!("kanallari alohida saqlangan: {ADVICE}")));
        }
        let nodata = decoder.get_tag_ascii_string(Tag::GdalNodata).ok();
        let nodata = nodata.and_then(|text| text.trim_matches(['\0', ' ']).parse::<f64>().ok());
        let levels = levels(&mut decoder)?;

        // Siqish usuli qo'llanishini oldindan bilib olamiz: eng kichik nusxaning bitta bo'lagini o'qib ko'ramiz.
        if let Some(level) = levels.last() {
            decoder.seek_to_image(level.index).map_err(|error| unreadable(&error))?;
            if let Err(error @ TiffError::UnsupportedError(_)) = decoder.read_chunk(0) {
                return Err(Error::BadRequest(format!("{error}; {ADVICE}")));
            }
        }
        let smallest = levels.last().map_or(0, |level| level.width.max(level.height));
        if smallest > MAX_PLAIN_SIDE {
            return Err(Error::BadRequest(format!("katta faylda kichraytirilgan nusxalar yo'q: {ADVICE}")));
        }
        // Ayrim fayllarda koordinata piksel burchagini emas, markazini bildiradi.
        let shift = if is_point { 0.5 } else { 0.0 };
        Ok(Self {
            path: path.to_owned(),
            srid,
            origin: [origin[0] - pixel[0] * shift, origin[1] + pixel[1] * shift],
            pixel,
            levels,
            nodata: nodata.filter(|value| (0.0..=255.0).contains(value)).map(|value| value as u8),
        })
    }

    /// `[g'arb, janub, sharq, shimol]`, faylning o'z tizimida.
    pub fn bounds(&self) -> [f64; 4] {
        let Some(full) = self.levels.first() else { return [0.0; 4] };
        let [x, y] = self.origin;
        [x, y - f64::from(full.height) * self.pixel[1], x + f64::from(full.width) * self.pixel[0], y]
    }

    /// Berilgan aniqlikka (xarita birligi / piksel) yetadigan eng kichik nusxani ochadi.
    pub fn reader(&self, resolution: f64) -> Result<Reader> {
        let full = self.levels.first().ok_or(Error::NotFound)?;
        let scale = |level: &Level| f64::from(full.width) / f64::from(level.width);
        let wanted = resolution / self.pixel[0] * 1.01;
        let level = self.levels.iter().rev().find(|level| scale(level) <= wanted).unwrap_or(full);

        let mut decoder = open(&self.path)?;
        let failed = |error: TiffError| unreadable(&error);
        decoder.seek_to_image(level.index).map_err(failed)?;
        let color = decoder.colortype().map_err(failed)?;
        let (chunk_width, chunk_height) = decoder.chunk_dimensions();
        if u64::from(chunk_width) * u64::from(chunk_height) > MAX_CHUNK_PIXELS {
            return Err(Error::BadRequest(format!("fayl bo'laklarga bo'linmagan: {ADVICE}")));
        }
        Ok(Reader {
            decoder,
            size: [level.width, level.height],
            chunk: [chunk_width, chunk_height],
            channels: channels(color).ok_or(Error::NotFound)?,
            is_ycbcr: matches!(color, ColorType::YCbCr(_)),
            nodata: self.nodata,
            origin: self.origin,
            pixel: [
                self.pixel[0] * f64::from(full.width) / f64::from(level.width),
                self.pixel[1] * f64::from(full.height) / f64::from(level.height),
            ],
            chunks: HashMap::new(),
        })
    }
}

fn channels(color: ColorType) -> Option<usize> {
    match color {
        ColorType::Gray(8) => Some(1),
        ColorType::GrayA(8) => Some(2),
        ColorType::RGB(8) | ColorType::YCbCr(8) => Some(3),
        ColorType::RGBA(8) => Some(4),
        _ => None,
    }
}

fn placement(decoder: &mut Decoder<BufReader<File>>) -> Result<([f64; 2], [f64; 2])> {
    let mut numbers = |tag| decoder.get_tag_f64_vec(tag).unwrap_or_default();
    let (scale, tie) = (numbers(Tag::ModelPixelScaleTag), numbers(Tag::ModelTiepointTag));
    let ([width, height, ..], [column, row, _, x, y, ..]) = (scale.as_slice(), tie.as_slice()) else {
        return Err(Error::BadRequest(format!(
            "faylda joylashuv ma'lumoti yo'q yoki rasm burilgan: {ADVICE}"
        )));
    };
    if !(*width > 0.0 && *height > 0.0) {
        return Err(Error::bad_request("piksel o'lchami noto'g'ri"));
    }
    Ok(([x - column * width, y + row * height], [*width, *height]))
}

/// EPSG raqami va koordinata piksel markaziga tegishli ekani.
fn coordinate_system(decoder: &mut Decoder<BufReader<File>>) -> Result<(i32, bool)> {
    let keys = decoder.get_tag_u16_vec(Tag::GeoKeyDirectoryTag).unwrap_or_default();
    // Birinchi to'rtta son – sarlavha, keyin: kalit, joyi (0 – qiymat shu yerda), soni, qiymat.
    let key = |wanted: u16| {
        let entry =
            keys.as_chunks::<4>().0.iter().skip(1).find(|entry| entry[0] == wanted && entry[1] == 0)?;
        Some(entry[3])
    };
    let code =
        key(PROJECTED_CRS_KEY).or_else(|| key(GEOGRAPHIC_CRS_KEY)).filter(|code| *code != USER_DEFINED);
    let code = code.ok_or_else(|| {
        Error::BadRequest(
            "koordinata tizimining EPSG raqami yo'q: `gdal_translate -a_srs EPSG:…` bilan belgilang".into(),
        )
    })?;
    Ok((code.into(), key(RASTER_TYPE_KEY) == Some(PIXEL_IS_POINT)))
}

fn levels(decoder: &mut Decoder<BufReader<File>>) -> Result<Vec<Level>> {
    let mut levels = Vec::new();
    for index in 0.. {
        let kind = decoder.find_tag_unsigned::<u32>(Tag::NewSubfileType).ok().flatten().unwrap_or(0);
        let (width, height) = decoder.dimensions().map_err(|error| unreadable(&error))?;
        let is_overview = kind & REDUCED_IMAGE != 0;
        if width > 0 && height > 0 && kind & MASK_IMAGE == 0 && (index == 0 || is_overview) {
            levels.push(Level { index, width, height });
        }
        if !decoder.more_images() {
            break;
        }
        decoder.next_image().map_err(|error| unreadable(&error))?;
    }
    levels.sort_by_key(|level| std::cmp::Reverse(level.width));
    Ok(levels)
}

/// Bitta nusxadan piksel o'qiydi. O'qilgan bo'laklar shu so'rov davomida saqlanadi.
pub struct Reader {
    decoder: Decoder<BufReader<File>>,
    size: [u32; 2],
    chunk: [u32; 2],
    channels: usize,
    is_ycbcr: bool,
    nodata: Option<u8>,
    origin: [f64; 2],
    pixel: [f64; 2],
    chunks: HashMap<u32, Vec<u8>>,
}

type Rgba = [u8; 4];

impl Reader {
    /// To'rt qo'shni pikselning o'rtachasi; shaffof piksellar rangga ta'sir qilmaydi.
    pub fn sample(&mut self, [x, y]: [f64; 2]) -> Result<Rgba> {
        let column = (x - self.origin[0]) / self.pixel[0] - 0.5;
        let row = (self.origin[1] - y) / self.pixel[1] - 0.5;
        let [width, height] = self.size.map(f64::from);
        if !(-0.5..width - 0.5).contains(&column) || !(-0.5..height - 0.5).contains(&row) {
            return Ok([0; 4]);
        }
        let (left, top) = (column.floor(), row.floor());
        let (right_share, bottom_share) = (column - left, row - top);
        let mut sum = [0.0; 4];
        for (dx, dy, weight) in [
            (0.0, 0.0, (1.0 - right_share) * (1.0 - bottom_share)),
            (1.0, 0.0, right_share * (1.0 - bottom_share)),
            (0.0, 1.0, (1.0 - right_share) * bottom_share),
            (1.0, 1.0, right_share * bottom_share),
        ] {
            let x = (left + dx).clamp(0.0, width - 1.0) as u32;
            let y = (top + dy).clamp(0.0, height - 1.0) as u32;
            let [red, green, blue, alpha] = self.pixel(x, y)?.map(f64::from);
            let share = weight * alpha;
            for (total, value) in sum.iter_mut().zip([red, green, blue]) {
                *total += value * share;
            }
            sum[3] += share;
        }
        if sum[3] <= 0.0 {
            return Ok([0; 4]);
        }
        let color = |value: f64| (value / sum[3]).round() as u8;
        Ok([color(sum[0]), color(sum[1]), color(sum[2]), sum[3].round() as u8])
    }

    fn pixel(&mut self, x: u32, y: u32) -> Result<Rgba> {
        let [chunk_width, chunk_height] = self.chunk;
        let index = y / chunk_height * self.size[0].div_ceil(chunk_width) + x / chunk_width;
        if !self.chunks.contains_key(&index) {
            let data = match self.decoder.read_chunk(index) {
                Ok(DecodingResult::U8(data)) => data,
                // GDAL butunlay bo'sh bo'laklarni yozmasligi mumkin (SPARSE_OK).
                Err(TiffError::FormatError(_)) => Vec::new(),
                Ok(_) => return Err(Error::bad_request("8 bitli rasm kerak")),
                Err(error) => return Err(unreadable(&error)),
            };
            self.chunks.insert(index, data);
        }
        let row_width = self.decoder.chunk_data_dimensions(index).0 as usize;
        let start = ((y % chunk_height) as usize * row_width + (x % chunk_width) as usize) * self.channels;
        let samples = self.chunks.get(&index).and_then(|data| data.get(start..start + self.channels));
        let Some(samples) = samples else { return Ok([0; 4]) };

        let is_empty =
            |colors: &[u8]| self.nodata.is_some_and(|nodata| colors.iter().all(|value| *value == nodata));
        let opaque = |colors: &[u8]| if is_empty(colors) { 0 } else { 255 };
        Ok(match *samples {
            [gray] => [gray, gray, gray, opaque(samples)],
            [gray, alpha] => [gray, gray, gray, alpha],
            [luma, blue, red] if self.is_ycbcr => {
                let [red, green, blue] = rgb_from_ycbcr(luma, blue, red);
                [red, green, blue, opaque(&[red, green, blue])]
            }
            [red, green, blue] => [red, green, blue, opaque(samples)],
            [red, green, blue, alpha] => [red, green, blue, alpha],
            _ => [0; 4],
        })
    }
}

fn rgb_from_ycbcr(luma: u8, blue: u8, red: u8) -> [u8; 3] {
    let (y, cb, cr) = (f32::from(luma), f32::from(blue) - 128.0, f32::from(red) - 128.0);
    [y + 1.402 * cr, y - 0.344_136 * cb - 0.714_136 * cr, y + 1.772 * cb]
        .map(|value| value.round().clamp(0.0, 255.0) as u8)
}
