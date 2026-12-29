use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Visibility;

text_enum! {
    GeometryKind {
        Point => "point",
        Line => "line",
        Polygon => "polygon",
        Mixed => "mixed",
    }
}

impl GeometryKind {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Point => "Nuqta",
            Self::Line => "Chiziq",
            Self::Polygon => "Poligon",
            Self::Mixed => "Aralash",
        }
    }

    /// PostGIS (`MULTIPOLYGON`) yoki GeoJSON (`MultiPolygon`) turidan aniqlaydi.
    #[must_use]
    pub fn from_type_name(name: &str) -> Self {
        let name = name.to_ascii_uppercase();
        if name.contains("POINT") {
            Self::Point
        } else if name.contains("LINESTRING") {
            Self::Line
        } else if name.contains("POLYGON") {
            Self::Polygon
        } else {
            Self::Mixed
        }
    }
}

text_enum! {
    FieldType {
        Integer => "integer",
        Real => "real",
        Boolean => "boolean",
        Text => "text",
        Date => "date",
        /// Boshqa har qanday SQL turi; matn sifatida beriladi.
        Other => "other",
    }
}

impl FieldType {
    #[must_use]
    pub const fn is_numeric(self) -> bool {
        matches!(self, Self::Integer | Self::Real)
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Integer => "Butun son",
            Self::Real => "Kasr son",
            Self::Boolean => "Ha/yo'q",
            Self::Text => "Matn",
            Self::Date => "Sana",
            Self::Other => "Boshqa",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Field {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: FieldType,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LayerStyle {
    /// `#rrggbb`
    pub color: String,
    pub opacity: f64,
    /// Chiziq qalinligi yoki nuqta radiusi, piksel.
    pub size: f64,
    /// Xaritada yozuv bo'lib chiqadigan ustun.
    pub label_field: Option<String>,
    /// Ustun qiymatiga qarab ranglash.
    pub category: Option<CategoryStyle>,
    /// Poligonni 3D ko'tarish uchun balandlik ustuni, metr.
    pub height_field: Option<String>,
}

/// Bitta qatlamdagi ranglar soni.
pub const MAX_CATEGORIES: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryStyle {
    pub field: String,
    pub colors: Vec<CategoryColor>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryColor {
    pub value: String,
    pub color: String,
}

fn is_color(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|digits| digits.len() == 6 && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

impl Default for LayerStyle {
    fn default() -> Self {
        Self {
            color: "#0e7c86".into(),
            opacity: 0.6,
            size: 3.0,
            label_field: None,
            category: None,
            height_field: None,
        }
    }
}

impl LayerStyle {
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let categories = self.category.as_ref().is_none_or(|category| {
            let values: HashSet<&str> = category.colors.iter().map(|entry| entry.value.as_str()).collect();
            // Takroriy qiymat xaritadagi ifodani buzadi.
            values.len() == category.colors.len()
                && values.len() <= MAX_CATEGORIES
                && category.colors.iter().all(|entry| is_color(&entry.color))
        });
        categories
            && is_color(&self.color)
            && (0.0..=1.0).contains(&self.opacity)
            && (0.5..=30.0).contains(&self.size)
    }
}

/// Daraxt tuguni: `geometry` bo'lmasa, bu guruh.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layer {
    pub id: i64,
    pub name: String,
    pub title: String,
    pub description: String,
    pub parent_id: Option<i64>,
    pub sort_order: i32,
    pub visibility: Visibility,
    pub editable: bool,
    pub style: LayerStyle,
    pub min_zoom: i32,
    pub max_zoom: i32,
    pub geometry: Option<GeometryKind>,
    pub is_raster: bool,
    /// `sxema.jadval` yoki rastr fayl nomi; faqat qatlam boshqaruvchilariga ko'rinadi.
    pub table: Option<String>,
    /// Joriy foydalanuvchi obyektlarni o'zgartira oladimi.
    pub can_edit: bool,
    /// Har bir tahrirda oshadi; mijoz tile manzilini shu bilan yangilaydi.
    pub version: i64,
    /// Umumiy qidiruvda ishlatiladigan ustun.
    pub search_field: Option<String>,
}

impl Layer {
    #[must_use]
    pub const fn is_group(&self) -> bool {
        self.geometry.is_none() && !self.is_raster
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerSchema {
    pub fields: Vec<Field>,
    pub feature_count: i64,
    /// `[g'arb, janub, sharq, shimol]`, WGS84.
    pub extent: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case")]
pub enum NewLayer {
    Group {
        title: String,
        parent_id: Option<i64>,
    },
    /// Bazada mavjud PostGIS jadvalini nashr qilish.
    Table {
        title: String,
        parent_id: Option<i64>,
        schema: String,
        table: String,
        geom_column: String,
    },
    /// Serverdagi papkadan GeoTIFF.
    Raster {
        title: String,
        parent_id: Option<i64>,
        file: String,
    },
    /// Yangi bo'sh jadval yaratish.
    Empty {
        title: String,
        parent_id: Option<i64>,
        geometry: GeometryKind,
        fields: Vec<Field>,
    },
}

/// Qatlam sozlamalarini to'liq almashtiradi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LayerSettings {
    pub title: String,
    pub description: String,
    pub parent_id: Option<i64>,
    pub sort_order: i32,
    pub visibility: Visibility,
    pub editable: bool,
    pub style: LayerStyle,
    pub min_zoom: i32,
    pub max_zoom: i32,
    pub search_field: Option<String>,
}

impl From<&Layer> for LayerSettings {
    fn from(layer: &Layer) -> Self {
        Self {
            title: layer.title.clone(),
            description: layer.description.clone(),
            parent_id: layer.parent_id,
            sort_order: layer.sort_order,
            visibility: layer.visibility,
            editable: layer.editable,
            style: layer.style.clone(),
            min_zoom: layer.min_zoom,
            max_zoom: layer.max_zoom,
            search_field: layer.search_field.clone(),
        }
    }
}

/// Daraxtdagi yangi o'rni.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LayerPosition {
    pub id: i64,
    pub parent_id: Option<i64>,
    pub sort_order: i32,
}

/// Hali nashr qilinmagan PostGIS jadvali.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpatialTable {
    /// Taklif qilinadigan nom: oldin nashr qilingan bo'lsa, o'shandagisi.
    pub title: String,
    pub schema: String,
    pub table: String,
    pub geom_column: String,
    pub geometry_type: String,
    pub srid: i32,
    /// Nashr qilishga to'sqinlik qiladigan sabab.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RasterFile {
    pub name: String,
    /// Qatlam qilishga to'sqinlik qiladigan sabab.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Feature {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: Option<i64>,
    pub geometry: Value,
    pub properties: serde_json::Map<String, Value>,
    /// Faqat bitta obyekt so'ralganda beriladi; tahrirda qaytarib yuboriladi.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// Kvadrat metr, ellipsoidda hisoblangan. `revision` kabi faqat bitta obyekt uchun.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<f64>,
    /// Uzunlik yoki perimetr, metr.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: i64,
    pub name: String,
    pub mime: String,
    /// Bayt.
    pub size: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SplitRequest {
    /// Kesuvchi chiziq, GeoJSON.
    pub line: Value,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MergeRequest {
    pub with: Vec<i64>,
    pub revision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    pub layer_id: i64,
    pub layer_title: String,
    pub feature_id: i64,
    pub text: String,
    /// Obyekt ustidagi nuqta: uzunlik va kenglik.
    pub location: [f64; 2],
    /// G'arb, janub, sharq, shimol.
    pub extent: [f64; 4],
    /// 1 – aniq moslik.
    pub score: f64,
}

/// GeoJSON kiritish: `geometry` berilmasa, tahrirda eski geometriya saqlanadi.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct FeatureInput {
    pub geometry: Option<Value>,
    pub properties: serde_json::Map<String, Value>,
    /// Berilsa va obyekt shu orada o'zgargan bo'lsa, server 409 qaytaradi.
    pub revision: Option<String>,
}

text_enum! {
    HistoryAction {
        Create => "create",
        Update => "update",
        Delete => "delete",
    }
}

impl HistoryAction {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Create => "Yaratildi",
            Self::Update => "O'zgartirildi",
            Self::Delete => "O'chirildi",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: i64,
    pub feature_id: i64,
    pub at: String,
    pub username: Option<String>,
    pub action: HistoryAction,
    /// Amaldan oldingi atributlar; yaratishda yo'q.
    pub properties: Option<serde_json::Map<String, Value>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureCollection {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "numberMatched")]
    pub matched: i64,
    #[serde(rename = "numberReturned")]
    pub returned: usize,
    pub features: Vec<Feature>,
}

/// Fazoviy tahlil: natija yangi qatlam bo'lib saqlanadi.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisRequest {
    pub layer_id: i64,
    pub title: String,
    pub operation: Operation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Operation {
    Buffer { meters: f64 },
    Centroid,
    ConvexHull,
    Dissolve,
    Intersection { with: i64 },
}
