//! Geometriyani rasmga chizish. Ko'rinishi veb-xaritadagi (`bridge.js`) bilan bir xil.

use tiny_skia::{Color, FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};
use yergis_core::LayerStyle;

use super::{Viewport, wkb};
use crate::error::{Error, Result};

const MAX_EDGE: f32 = 3.0;
const POINT_EXTRA_RADIUS: f32 = 2.0;
const POINT_OUTLINE: f32 = 1.5;

pub struct Canvas {
    pixmap: Pixmap,
    viewport: Viewport,
}

impl Canvas {
    pub fn new(viewport: Viewport, background: Option<[u8; 3]>) -> Result<Self> {
        let mut pixmap = Pixmap::new(viewport.width, viewport.height)
            .ok_or_else(|| Error::bad_request("rasm o'lchami noto'g'ri"))?;
        if let Some([red, green, blue]) = background {
            pixmap.fill(Color::from_rgba8(red, green, blue, 255));
        }
        Ok(Self { pixmap, viewport })
    }

    pub fn draw(&mut self, style: &LayerStyle, shapes: &[Vec<u8>]) {
        let color = |opacity: f64| {
            let channel = |start: usize| {
                style
                    .color
                    .get(start..start + 2)
                    .and_then(|hex| u8::from_str_radix(hex, 16).ok())
                    .unwrap_or(0)
            };
            let mut color = Color::from_rgba8(channel(1), channel(3), channel(5), 255);
            color.set_alpha(opacity as f32);
            paint(color)
        };
        let (soft, solid) = (color(style.opacity), color(1.0));
        let size = style.size as f32;
        for shape in shapes.iter().filter_map(|bytes| wkb::parse(bytes)) {
            for polygon in &shape.polygons {
                let Some(path) = self.path(polygon, true) else { continue };
                self.pixmap.fill_path(&path, &soft, FillRule::EvenOdd, Transform::identity(), None);
                self.stroke(&path, &solid, size.min(MAX_EDGE));
            }
            if let Some(path) = self.path(&shape.lines, false) {
                self.stroke(&path, &soft, size);
            }
            for point in &shape.points {
                let (x, y) = self.pixel(*point);
                let Some(circle) = PathBuilder::from_circle(x, y, size + POINT_EXTRA_RADIUS) else {
                    continue;
                };
                self.pixmap.fill_path(&circle, &soft, FillRule::Winding, Transform::identity(), None);
                self.stroke(&circle, &paint(Color::WHITE), POINT_OUTLINE);
            }
        }
    }

    pub fn into_png(self) -> Result<Vec<u8>> {
        self.pixmap.encode_png().map_err(|error| Error::Internal(error.to_string()))
    }

    fn stroke(&mut self, path: &Path, paint: &Paint<'_>, width: f32) {
        let stroke =
            Stroke { width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Stroke::default() };
        self.pixmap.stroke_path(path, paint, &stroke, Transform::identity(), None);
    }

    fn path(&self, parts: &[Vec<[f64; 2]>], closed: bool) -> Option<Path> {
        let mut builder = PathBuilder::new();
        for part in parts {
            let mut points = part.iter().map(|point| self.pixel(*point));
            let Some((x, y)) = points.next() else { continue };
            builder.move_to(x, y);
            points.for_each(|(x, y)| builder.line_to(x, y));
            if closed {
                builder.close();
            }
        }
        builder.finish()
    }

    fn pixel(&self, [x, y]: [f64; 2]) -> (f32, f32) {
        let [west, _, _, north] = self.viewport.bounds;
        let [width, height] = self.viewport.pixel();
        (((x - west) / width) as f32, ((north - y) / height) as f32)
    }
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Paint::default() };
    paint.set_color(color);
    paint
}
