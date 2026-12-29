//! Lenta: vazifalar bo'yicha varaqlar, ularda nomlangan guruhlar.

use leptos::prelude::*;
use yergis_core::{Capability, GeometryKind};

use super::layout::{Dialog, Layout, LeftPanel, Page, Process, RibbonTab, RightPanel, Source};
use crate::{
    bridge,
    icons::Icon,
    map::{MapState, Tool},
    state::App,
};

#[component]
pub fn Ribbon() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let tab = move |value: RibbonTab, label: &'static str| {
        view! {
            <button role="tab" aria-selected=move || (layout.ribbon.get() == value).to_string()
                on:click=move |_| layout.ribbon.set(value)>{label}</button>
        }
    };
    view! {
        <div class="ribbon">
            <div class="ribbon-tabs" role="tablist" aria-label="Lenta">
                {tab(RibbonTab::Map, "Xarita")}
                <Show when=move || app.can(Capability::EditFeatures)>{tab(RibbonTab::Edit, "Tahrirlash")}</Show>
                <Show when=move || app.profile.with(Option::is_some)>{tab(RibbonTab::Analysis, "Tahlil")}</Show>
                {tab(RibbonTab::View, "Ko'rinish")}
                <Show when=move || app.can(Capability::ManageUsers)>{tab(RibbonTab::Admin, "Boshqaruv")}</Show>
            </div>
            <div class="ribbon-body" role="tabpanel">
                {move || match layout.ribbon.get() {
                    RibbonTab::Map => view! { <MapTab/> }.into_any(),
                    RibbonTab::Edit => view! { <EditTab/> }.into_any(),
                    RibbonTab::Analysis => view! { <AnalysisTab/> }.into_any(),
                    RibbonTab::View => view! { <ViewTab/> }.into_any(),
                    RibbonTab::Admin => view! { <AdminTab/> }.into_any(),
                }}
            </div>
        </div>
    }
}

#[component]
fn Group(label: &'static str, children: Children) -> impl IntoView {
    view! {
        <section class="ribbon-group" aria-label=label>
            <div>{children()}</div>
            <span>{label}</span>
        </section>
    }
}

/// Bitta buyruq. `active` – bosilgan holat, `disabled` – hozir ishlatib bo'lmaydi.
#[component]
fn Command(
    icon: Icon,
    label: &'static str,
    #[prop(optional)] hint: &'static str,
    #[prop(optional, into)] active: Option<Signal<bool>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    run: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button class="command" title=if hint.is_empty() { label } else { hint } disabled=disabled
            aria-pressed=move || active.map(|active| active.get().to_string()) on:click=move |_| run()>
            {icon.view()}<span>{label}</span>
        </button>
    }
}

#[component]
fn MapTab() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    let measuring = move |shape| Signal::derive(move || map.tool.get() == Some(Tool::Measure(shape)));
    let no_layer = Signal::derive(move || map.active.get().is_none());
    let no_table = Signal::derive(move || map.active_layer().is_none());
    view! {
        <Group label="Navigatsiya">
            <Command icon=Icon::Cursor label="Tanlash" hint="Obyektni bosib, ma'lumotini ko'rish"
                active=Signal::derive(move || map.tool.get().is_none()) run=move || map.stop_tool()/>
            <Command icon=Icon::ZoomIn label="Yaqinlash" run=move || bridge::zoom_by(1.0)/>
            <Command icon=Icon::ZoomOut label="Uzoqlash" run=move || bridge::zoom_by(-1.0)/>
            <Command icon=Icon::Globe label="To'liq" hint="Boshlang'ich ko'rinish" run=bridge::home/>
            <Command icon=Icon::ZoomLayer label="Qatlamga" hint="Tanlangan qatlamga o'tish" disabled=no_layer
                run=move || if let Some(id) = map.active.get_untracked() { map.zoom_to_layer(id) }/>
            <Command icon=Icon::Back label="Oldingi" hint="Oldingi ko'rinish" run=move || bridge::travel(-1)/>
            <Command icon=Icon::Forward label="Keyingi" hint="Keyingi ko'rinish" run=move || bridge::travel(1)/>
        </Group>
        <Show when=move || app.can(Capability::ManageLayers)>
            <Group label="Qatlam">
                <Command icon=Icon::Add label="Ma'lumot" hint="Fayl, jadval yoki rastrdan qatlam qo'shish"
                    run=move || layout.dialog.set(Some(Dialog::AddData(Source::File)))/>
                <Command icon=Icon::Polygon label="Yangi" hint="Bo'sh qatlam yaratish"
                    run=move || layout.dialog.set(Some(Dialog::AddData(Source::Empty)))/>
                <Command icon=Icon::Settings label="Xossalar" hint="Qatlam xossalari" disabled=no_layer
                    run=move || layout.dialog.set(map.active.get_untracked().map(Dialog::Properties))/>
            </Group>
        </Show>
        <Group label="Atributlar">
            <Command icon=Icon::Table label="Jadval" hint="Atributlar jadvali" disabled=no_table active=map.table_open
                run=move || map.table_open.update(|open| *open = !*open)/>
        </Group>
        <Group label="O'lchash">
            <Command icon=Icon::Distance label="Masofa" active=measuring(GeometryKind::Line)
                run=move || map.start_tool(Tool::Measure(GeometryKind::Line))/>
            <Command icon=Icon::Area label="Maydon" active=measuring(GeometryKind::Polygon)
                run=move || map.start_tool(Tool::Measure(GeometryKind::Polygon))/>
        </Group>
        <Group label="Chiqarish">
            <Command icon=Icon::Print label="Chop etish" hint="Chop etish yoki PDF"
                run=move || layout.dialog.set(Some(Dialog::Print))/>
        </Group>
    }
}

#[component]
fn EditTab() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    // Qatlam turiga to'g'ri kelmaydigan shakl tugmasi o'chiq turadi.
    let draw = move |shape: GeometryKind, icon: Icon, label: &'static str| {
        let disabled = Signal::derive(move || {
            map.active_layer()
                .filter(|layer| layer.can_edit)
                .and_then(|layer| layer.geometry)
                .is_none_or(|geometry| geometry != shape && geometry != GeometryKind::Mixed)
        });
        let active = Signal::derive(move || map.tool.get() == Some(Tool::Draw(shape)));
        view! { <Command icon label hint="Yangi obyekt chizish" disabled active run=move || map.start_tool(Tool::Draw(shape))/> }
    };
    let editable = move || {
        map.selection.with(|selection| {
            selection.as_ref().filter(|s| s.layer.can_edit && s.id.is_some()).and_then(|s| s.layer.geometry)
        })
    };
    let no_object = Signal::derive(move || editable().is_none());
    let no_shape = Signal::derive(move || editable().is_none_or(|geometry| geometry == GeometryKind::Point));
    let using = move |tool| Signal::derive(move || map.tool.get() == Some(tool));
    let no_layer = Signal::derive(move || !map.active_layer().is_some_and(|layer| layer.can_edit));
    view! {
        <Group label="Yaratish">
            {draw(GeometryKind::Point, Icon::Point, "Nuqta")}
            {draw(GeometryKind::Line, Icon::Lines, "Chiziq")}
            {draw(GeometryKind::Polygon, Icon::Polygon, "Poligon")}
        </Group>
        <Group label="O'zgartirish">
            <Command icon=Icon::Edit label="Tahrirlash" hint="Tanlangan obyekt shakli va atributlari" disabled=no_object
                run=move || map.start_editing()/>
            <Command icon=Icon::Split label="Bo'lish" hint="Tanlangan obyektni chiziq bilan bo'lish" disabled=no_shape
                active=using(Tool::Split) run=move || map.start_tool(Tool::Split)/>
            <Command icon=Icon::Merge label="Birlashtirish" hint="Tanlangan obyektga boshqasini qo'shish" disabled=no_shape
                active=using(Tool::Merge) run=move || map.start_tool(Tool::Merge)/>
        </Group>
        <Group label="Nazorat">
            <Command icon=Icon::History label="O'chirilganlar" hint="O'chirilgan obyektlarni tiklash" disabled=no_layer
                active=map.deleted_open run=move || {
                    map.table_open.set(true);
                    map.deleted_open.update(|open| *open = !*open);
                }/>
        </Group>
        <p class="ribbon-tip">{move || match (map.active_layer(), no_object.get()) {
            (None, _) => "Chizish uchun chap paneldan qatlam tanlang.",
            (Some(layer), _) if !layer.can_edit && !app.can(Capability::ManageLayers) => {
                "Bu qatlamni tahrirlash huquqingiz yo'q. Administratorga murojaat qiling."
            }
            (Some(layer), _) if !layer.can_edit => "Bu qatlamda tahrir yopiq. Uni «Ruxsatlar» bo'limida yoqing.",
            (_, true) => "O'zgartirish uchun xaritada obyektni bosing.",
            _ => "",
        }}</p>
        <Show when=move || app.can(Capability::ManageLayers) && map.active_layer().is_some_and(|layer| !layer.can_edit)>
            <Command icon=Icon::Lock label="Ruxsatlar" hint="Qatlam ruxsatlarini ochish"
                run=move || layout.dialog.set(map.active.get_untracked().map(Dialog::Access))/>
        </Show>
    }
}

#[component]
fn AnalysisTab() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let process = move |value: Process, icon: Icon, label: &'static str, hint: &'static str| {
        let active = Signal::derive(move || {
            layout.right.get()
                && layout.right_tab.get() == RightPanel::Toolbox
                && layout.process.get() == Some(value)
        });
        view! { <Command icon label hint active run=move || layout.open_process(Some(value))/> }
    };
    view! {
        <Group label="Tarmoq">{process(Process::Route, Icon::Route, "Marshrut", "Yo'llar qatlami bo'yicha yo'l topish")}</Group>
        <Show when=move || app.can(Capability::ManageLayers)>
        <Group label="Yaqinlik">{process(Process::Buffer, Icon::Buffer, "Bufer", "Obyekt atrofidagi hudud")}</Group>
        <Group label="Ustma-ust">
            {process(Process::Intersection, Icon::Intersect, "Kesishma", "Ikki qatlamning umumiy qismi")}
            {process(Process::Dissolve, Icon::Dissolve, "Yaxlitlash", "Hamma poligonni bitta qilish")}
        </Group>
        <Group label="Geometriya">
            {process(Process::Centroid, Icon::Centroid, "Markaz", "Har bir obyekt markazidagi nuqta")}
            {process(Process::ConvexHull, Icon::Hull, "Qobiq", "Hammasini o'rab turgan qavariq shakl")}
        </Group>
        <Group label="Asboblar">
            <Command icon=Icon::Tools label="Hammasi" hint="Asboblar paneli" run=move || layout.open_process(None)/>
        </Group>
        </Show>
    }
}

#[component]
fn ViewTab() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let map: MapState = expect_context();
    let left = move |panel: LeftPanel, icon: Icon, label: &'static str| {
        let active = Signal::derive(move || layout.left.get() && layout.left_tab.get() == panel);
        let run = move || {
            let is_open = active.get_untracked();
            layout.left_tab.set(panel);
            layout.left.set(!is_open);
        };
        view! { <Command icon label active run/> }
    };
    let right = move |panel: RightPanel, icon: Icon, label: &'static str| {
        let active = Signal::derive(move || layout.right.get() && layout.right_tab.get() == panel);
        let run = move || {
            let is_open = active.get_untracked();
            layout.right_tab.set(panel);
            layout.right.set(!is_open);
        };
        view! { <Command icon label active run/> }
    };
    view! {
        <Group label="Panellar">
            {left(LeftPanel::Contents, Icon::Layers, "Qatlamlar")}
            <Show when=move || app.can(Capability::ManageLayers)>
                {left(LeftPanel::Browser, Icon::Browser, "Brauzer")}
            </Show>
            {right(RightPanel::Object, Icon::Object, "Obyekt")}
            <Show when=move || app.profile.with(Option::is_some)>
                {right(RightPanel::Toolbox, Icon::Tools, "Asboblar")}
            </Show>
            <Command icon=Icon::Table label="Jadval" active=map.table_open
                disabled=Signal::derive(move || map.active_layer().is_none())
                run=move || map.table_open.update(|open| *open = !*open)/>
        </Group>
        <Group label="Xarita">
            <Command icon=Icon::Globe label="Asos xarita" active=map.basemap_shown
                run=move || map.basemap_shown.update(|shown| *shown = !*shown)/>
            <Command icon=Icon::Cube label="3D" hint="Qiya ko'rinish" active=map.tilted
                run=move || map.tilted.update(|tilted| *tilted = !*tilted)/>
        </Group>
        <Group label="Mavzu">
            <Command icon=Icon::Sun label="Yorug'" active=Signal::derive(move || !layout.dark.get())
                run=move || layout.dark.set(false)/>
            <Command icon=Icon::Moon label="Qorong'i" active=layout.dark run=move || layout.dark.set(true)/>
        </Group>
    }
}

#[component]
fn AdminTab() -> impl IntoView {
    let layout: Layout = expect_context();
    let page = move |page: Page, icon: Icon| {
        let active = Signal::derive(move || layout.page.get() == page);
        view! { <Command icon label=page.label() active run=move || layout.open_page(page)/> }
    };
    view! {
        <Group label="Kirish">{page(Page::Users, Icon::Users)} {page(Page::Roles, Icon::Lock)}</Group>
        <Group label="Nazorat">{page(Page::Audit, Icon::History)}</Group>
    }
}
