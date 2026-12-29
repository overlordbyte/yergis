//! Rasm hududi: tile yoki WMS so'rovi.

use crate::layers::publish::WEB_MERCATOR;

pub const EARTH_RADIUS: f64 = 6_378_137.0;
/// Web Mercator qamraydigan eng katta kenglik.
pub const MAX_LATITUDE: f64 = 85.051_128;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// `[g'arb, janub, sharq, shimol]`, `srid` tizimida (3857 yoki 4326).
    pub bounds: [f64; 4],
    pub srid: i32,
    pub width: u32,
    pub height: u32,
}

impl Viewport {
    /// Bitta pikselning o'lchami, xarita birligida.
    pub fn pixel(&self) -> [f64; 2] {
        let [west, south, east, north] = self.bounds;
        [(east - west) / f64::from(self.width), (north - south) / f64::from(self.height)]
    }

    pub fn with_margin(&self, pixels: f64) -> [f64; 4] {
        let [x, y] = self.pixel().map(|size| size * pixels);
        let [west, south, east, north] = self.bounds;
        [west - x, south - y, east + x, north + y]
    }

    /// Chegarani shu tizimdan Web Mercator'ga o'giradi.
    pub fn mercator_from_local(&self, bounds: [f64; 4]) -> [f64; 4] {
        if self.srid == WEB_MERCATOR { bounds } else { to_mercator(bounds) }
    }

    /// Web Mercator chegarasini shu tizimga o'giradi.
    pub fn local_from_mercator(&self, bounds: [f64; 4]) -> [f64; 4] {
        if self.srid == WEB_MERCATOR { bounds } else { to_degrees(bounds) }
    }

    /// MapLibre'dagi masshtab raqami (512 pikselli tile): qatlam chegaralari veb-xarita bilan bir xil ishlaydi.
    pub fn zoom(&self) -> f64 {
        let [west, _, east, _] = self.mercator_from_local(self.bounds);
        let resolution = (east - west) / f64::from(self.width);
        (std::f64::consts::TAU * EARTH_RADIUS / 512.0 / resolution).log2()
    }
}

fn to_mercator([west, south, east, north]: [f64; 4]) -> [f64; 4] {
    let x = |longitude: f64| EARTH_RADIUS * longitude.clamp(-180.0, 180.0).to_radians();
    let y =
        |latitude: f64| EARTH_RADIUS * latitude.clamp(-MAX_LATITUDE, MAX_LATITUDE).to_radians().tan().asinh();
    [x(west), y(south), x(east), y(north)]
}

pub fn to_degrees([west, south, east, north]: [f64; 4]) -> [f64; 4] {
    let longitude = |x: f64| (x / EARTH_RADIUS).to_degrees();
    let latitude = |y: f64| (y / EARTH_RADIUS).sinh().atan().to_degrees();
    [longitude(west), latitude(south), longitude(east), latitude(north)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_matches_the_web_map() {
        let half = std::f64::consts::PI * EARTH_RADIUS;
        let world =
            Viewport { bounds: [-half, -half, half, half], srid: WEB_MERCATOR, width: 1024, height: 1024 };
        assert!((world.zoom() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn conversions_are_inverse() {
        let bounds = [69.0, 41.0, 70.0, 42.0];
        let back = to_degrees(to_mercator(bounds));
        assert!(bounds.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-9));
    }
}
