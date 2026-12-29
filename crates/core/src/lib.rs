//! Server va veb-interfeys o'rtasidagi umumiy API tiplari.

/// Matn ko'rinishida saqlanadigan enum: serde, bazaga yozish va o'qish bitta nomdan foydalanadi.
macro_rules! text_enum {
    ($(#[$meta:meta])* $name:ident { $($(#[$vmeta:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
        #[serde(into = "&'static str", try_from = "String")]
        pub enum $name { $($(#[$vmeta])* $variant),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl From<$name> for &'static str {
            fn from(value: $name) -> Self { value.as_str() }
        }

        impl std::str::FromStr for $name {
            type Err = String;
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    other => Err(format!("noma'lum qiymat: {other}")),
                }
            }
        }

        impl TryFrom<String> for $name {
            type Error = String;
            fn try_from(text: String) -> Result<Self, Self::Error> { text.parse() }
        }
    };
}

mod access;
mod layer;
pub mod measure;
mod route;

pub use access::*;
pub use layer::*;
pub use route::*;

use serde::{Deserialize, Serialize};

/// API qaytaradigan xato tanasi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorBody {
    pub error: String,
}

/// Interfeys ishga tushishi uchun kerakli sozlamalar.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientConfig {
    pub version: String,
    /// `None` bo'lsa, asos xarita ko'rsatilmaydi.
    pub basemap: Option<Basemap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Basemap {
    pub kind: BasemapKind,
    /// `{z}/{x}/{y}` shabloni.
    pub url: String,
    pub attribution: String,
    pub max_zoom: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BasemapKind {
    Raster,
    /// OpenMapTiles sxemasidagi vector tile.
    Vector,
}
