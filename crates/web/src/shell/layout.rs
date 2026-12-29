//! Panellar holati. O'lchamlar va mavzu shu brauzerda saqlanadi.

use leptos::{ev::PointerEvent, prelude::*};
use serde::{Deserialize, Serialize};
use wasm_bindgen::JsCast;
use web_sys::Element;

use crate::bridge;

const STORAGE_KEY: &str = "yergis.layout";
const NARROW_SCREEN: f64 = 760.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RibbonTab {
    Map,
    Edit,
    Analysis,
    View,
    Admin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftPanel {
    Contents,
    Browser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightPanel {
    Object,
    Toolbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Map,
    Users,
    Roles,
    Audit,
}

impl Page {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Map => "Xarita",
            Self::Users => "Foydalanuvchilar",
            Self::Roles => "Rollar",
            Self::Audit => "Jurnal",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    File,
    Table,
    Raster,
    Empty,
    Group,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialog {
    AddData(Source),
    Properties(i64),
    /// Xossalar oynasi, «Ruxsatlar» bo'limi ochiq holda.
    Access(i64),
    Print,
    Password,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    Buffer,
    Intersection,
    Dissolve,
    Centroid,
    ConvexHull,
    Route,
}

/// Qatlam ustida o'ng tugma bosilgan joy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuAt {
    pub x: i32,
    pub y: i32,
    pub layer_id: i64,
}

#[derive(Clone, Copy)]
pub struct Layout {
    pub ribbon: RwSignal<RibbonTab>,
    pub left: RwSignal<bool>,
    pub left_tab: RwSignal<LeftPanel>,
    pub left_width: RwSignal<f64>,
    pub right: RwSignal<bool>,
    pub right_tab: RwSignal<RightPanel>,
    pub right_width: RwSignal<f64>,
    pub bottom_height: RwSignal<f64>,
    pub dark: RwSignal<bool>,
    pub dialog: RwSignal<Option<Dialog>>,
    pub process: RwSignal<Option<Process>>,
    pub menu: RwSignal<Option<MenuAt>>,
    pub page: RwSignal<Page>,
    pub pages: RwSignal<Vec<Page>>,
}

#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    left: bool,
    left_width: f64,
    right_width: f64,
    bottom_height: f64,
    dark: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Self { left: true, left_width: 270.0, right_width: 320.0, bottom_height: 260.0, dark: false }
    }
}

fn load() -> Saved {
    let storage = window().local_storage().ok().flatten();
    let text = storage.and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

impl Layout {
    pub fn provide() -> Self {
        let saved = load();
        let width = window().inner_width().ok().and_then(|width| width.as_f64()).unwrap_or(1280.0);
        let layout = Self {
            ribbon: RwSignal::new(RibbonTab::Map),
            left: RwSignal::new(saved.left && width > NARROW_SCREEN),
            left_tab: RwSignal::new(LeftPanel::Contents),
            left_width: RwSignal::new(saved.left_width),
            right: RwSignal::new(false),
            right_tab: RwSignal::new(RightPanel::Object),
            right_width: RwSignal::new(saved.right_width),
            bottom_height: RwSignal::new(saved.bottom_height),
            dark: RwSignal::new(saved.dark),
            dialog: RwSignal::new(None),
            process: RwSignal::new(None),
            menu: RwSignal::new(None),
            page: RwSignal::new(Page::Map),
            pages: RwSignal::new(vec![Page::Map]),
        };
        Effect::new(move || layout.save());
        Effect::new(move || {
            let theme = if layout.dark.get() { "dark" } else { "light" };
            if let Some(root) = document().document_element() {
                let _ = root.set_attribute("data-theme", theme);
            }
        });
        provide_context(layout);
        layout
    }

    fn save(self) {
        let saved = Saved {
            left: self.left.get(),
            left_width: self.left_width.get(),
            right_width: self.right_width.get(),
            bottom_height: self.bottom_height.get(),
            dark: self.dark.get(),
        };
        // Maxfiy oynada xotira yopiq bo'lishi mumkin; unda sozlama shu seansgacha yashaydi.
        if let (Ok(Some(storage)), Ok(text)) = (window().local_storage(), serde_json::to_string(&saved)) {
            let _ = storage.set_item(STORAGE_KEY, &text);
        }
    }

    pub fn open_page(self, page: Page) {
        self.pages.update(|pages| {
            if !pages.contains(&page) {
                pages.push(page);
            }
        });
        self.page.set(page);
    }

    pub fn close_page(self, page: Page) {
        self.pages.update(|pages| pages.retain(|open| *open != page));
        self.page.set(Page::Map);
    }

    pub fn reset_pages(self) {
        self.pages.set(vec![Page::Map]);
        self.page.set(Page::Map);
        self.ribbon.set(RibbonTab::Map);
        self.left_tab.set(LeftPanel::Contents);
        self.right_tab.set(RightPanel::Object);
        self.dialog.set(None);
    }

    pub fn open_process(self, process: Option<Process>) {
        self.process.set(process);
        self.right_tab.set(RightPanel::Toolbox);
        self.right.set(true);
    }
}

/// Panelning suriladigan qirrasi.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Left,
    Right,
    Top,
}

const MIN_SIZE: f64 = 180.0;
const MAX_SIZE: f64 = 640.0;

#[component]
pub fn Splitter(edge: Edge, size: RwSignal<f64>) -> impl IntoView {
    // Surish boshlangan nuqta va o'sha paytdagi o'lcham.
    let start = RwSignal::new(None::<(f64, f64)>);
    let position = move |event: &PointerEvent| {
        f64::from(if edge == Edge::Top { event.client_y() } else { event.client_x() })
    };
    let resize = move |value: f64| {
        size.set(value.clamp(MIN_SIZE, MAX_SIZE));
        request_animation_frame(bridge::resize);
    };
    let begin = move |event: PointerEvent| {
        start.set(Some((position(&event), size.get_untracked())));
        if let Some(target) = event.target().and_then(|target| target.dyn_into::<Element>().ok()) {
            let _ = target.set_pointer_capture(event.pointer_id());
        }
    };
    let drag = move |event: PointerEvent| {
        if let Some((origin, initial)) = start.get_untracked() {
            let moved = position(&event) - origin;
            resize(initial + if edge == Edge::Right { moved } else { -moved });
        }
    };
    let step = move |event: leptos::ev::KeyboardEvent| {
        let change = match event.key().as_str() {
            "ArrowLeft" | "ArrowUp" => -16.0,
            "ArrowRight" | "ArrowDown" => 16.0,
            _ => return,
        };
        event.prevent_default();
        resize(size.get_untracked() + if edge == Edge::Right { change } else { -change });
    };
    let (class, orientation) = match edge {
        Edge::Left => ("splitter at-left", "vertical"),
        Edge::Right => ("splitter at-right", "vertical"),
        Edge::Top => ("splitter at-top", "horizontal"),
    };
    view! {
        <div class=class role="separator" aria-orientation=orientation aria-label="Panel o'lchami" tabindex="0"
            on:pointerdown=begin on:pointermove=drag on:pointerup=move |_| start.set(None)
            on:pointercancel=move |_| start.set(None) on:keydown=step></div>
    }
}
