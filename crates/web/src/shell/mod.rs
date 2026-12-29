//! Oyna tuzilishi: sarlavha, lenta, chap/o'ng/pastki panellar, xarita va holat satri.
//! Joylashuv QGIS va ArcGIS Pro'ga o'rgangan foydalanuvchiga tanish bo'lishi uchun ularnikidek.

pub mod layout;
mod menu;
mod ribbon;
mod status;

use leptos::prelude::*;

use self::{
    layout::{Edge, Layout, LeftPanel, Page, RightPanel, Splitter},
    menu::{LayerMenu, MapMenu},
    ribbon::Ribbon,
    status::StatusBar,
};
use crate::{
    admin::AdminPage,
    dialogs::Dialogs,
    icons::Icon,
    map::{
        MapCanvas, MapState, browser::Browser, contents::Contents, object::ObjectPanel, search::SearchBox,
        table::AttributeTable, toolbox::Toolbox,
    },
    state::App,
};

#[component]
pub fn Shell() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let layout: Layout = expect_context();
    // Obyekt tanlanganda uning paneli ochiladi: ikkala dasturda ham shunday.
    Effect::new(move || {
        if map.selection.with(Option::is_some) {
            layout.right_tab.set(RightPanel::Object);
            layout.right.set(true);
        }
    });
    let is_map = move || layout.page.get() == Page::Map;
    let table_visible = move || map.table_open.get() && map.active_layer().is_some();
    let columns = move || {
        let left = if layout.left.get() { format!("{}px", layout.left_width.get()) } else { "0px".into() };
        let right = if layout.right.get() { format!("{}px", layout.right_width.get()) } else { "0px".into() };
        format!("grid-template-columns: {left} minmax(0, 1fr) {right}")
    };
    view! {
        <TitleBar/>
        <Ribbon/>
        <main class="desk" style=columns>
            <div class="dock left" hidden=move || !layout.left.get()>
                <DockTabs>
                    {dock_tab(layout.left_tab, LeftPanel::Contents, "Qatlamlar")}
                    <Show when=move || app.can(yergis_core::Capability::ManageLayers)>
                        {dock_tab(layout.left_tab, LeftPanel::Browser, "Brauzer")}
                    </Show>
                    <CloseDock open=layout.left/>
                </DockTabs>
                {move || match layout.left_tab.get() {
                    LeftPanel::Contents => view! { <Contents/> }.into_any(),
                    LeftPanel::Browser => view! { <Browser/> }.into_any(),
                }}
                <Splitter edge=Edge::Right size=layout.left_width/>
            </div>
            <div class="center">
                <DocumentTabs/>
                // Xarita holati yo'qolmasligi uchun boshqa sahifada yashiriladi, o'chirilmaydi.
                <div class="canvas" hidden=move || !is_map()><MapCanvas/></div>
                <Show when=move || !is_map()><AdminPage/></Show>
                <Show when=move || is_map() && table_visible()>
                    <div class="dock bottom" style=move || format!("height: {}px", layout.bottom_height.get())>
                        <Splitter edge=Edge::Top size=layout.bottom_height/>
                        <AttributeTable/>
                    </div>
                </Show>
            </div>
            <div class="dock right" hidden=move || !layout.right.get()>
                <DockTabs>
                    {dock_tab(layout.right_tab, RightPanel::Object, "Obyekt")}
                    <Show when=move || app.profile.with(Option::is_some)>
                        {dock_tab(layout.right_tab, RightPanel::Toolbox, "Asboblar")}
                    </Show>
                    <CloseDock open=layout.right/>
                </DockTabs>
                {move || match layout.right_tab.get() {
                    RightPanel::Object => view! { <ObjectPanel/> }.into_any(),
                    RightPanel::Toolbox => view! { <Toolbox/> }.into_any(),
                }}
                <Splitter edge=Edge::Left size=layout.right_width/>
            </div>
        </main>
        <StatusBar/>
        <LayerMenu/>
        <MapMenu/>
        <Dialogs/>
    }
}

#[component]
fn DockTabs(children: Children) -> impl IntoView {
    view! { <div class="dock-tabs" role="tablist">{children()}</div> }
}

fn dock_tab<T: Copy + PartialEq + Send + Sync + 'static>(
    current: RwSignal<T>,
    value: T,
    label: &'static str,
) -> impl IntoView {
    view! {
        <button role="tab" aria-selected=move || (current.get() == value).to_string()
            on:click=move |_| current.set(value)>{label}</button>
    }
}

#[component]
fn CloseDock(open: RwSignal<bool>) -> impl IntoView {
    view! {
        <button class="icon close" title="Panelni yopish" aria-label="Panelni yopish"
            on:click=move |_| open.set(false)>{Icon::Close.view()}</button>
    }
}

#[component]
fn TitleBar() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    let logout = move |_| {
        app.run(async move {
            crate::api::post_unit("/auth/logout", &()).await?;
            layout.reset_pages();
            app.reload_session().await
        });
    };
    view! {
        <header class="titlebar">
            <img src="/icon.svg" alt="" width="20" height="20"/>
            <strong>"YerGIS"</strong>
            <SearchBox/>
            <div class="account">
                {move || match app.profile.get() {
                    Some(profile) => view! {
                        <button class="who" title="Parolni almashtirish"
                            on:click=move |_| layout.dialog.set(Some(layout::Dialog::Password))>
                            {Icon::User.view()} {profile.username} <small>{profile.role_name}</small>
                        </button>
                        <button on:click=logout>"Chiqish"</button>
                    }.into_any(),
                    None => view! {
                        <button class="signin" on:click=move |_| app.login_open.set(true)>"Kirish"</button>
                    }.into_any(),
                }}
            </div>
        </header>
    }
}

/// Ochiq sahifalar: xarita doim birinchi, boshqaruv sahifalari yoniga qo'shiladi.
#[component]
fn DocumentTabs() -> impl IntoView {
    let layout: Layout = expect_context();
    let tab = move |page: Page| {
        let close = (page != Page::Map).then(|| {
            view! {
                <button class="icon" aria-label=format!("{} sahifasini yopish", page.label())
                    on:click=move |_| layout.close_page(page)>{Icon::Close.view()}</button>
            }
        });
        view! {
            <span class="document" class:is-active=move || layout.page.get() == page>
                <button on:click=move |_| layout.open_page(page)>{page.label()}</button>{close}
            </span>
        }
    };
    view! {
        <div class="documents" hidden=move || layout.pages.with(|pages| pages.len() < 2)>
            {move || layout.pages.get().into_iter().map(tab).collect_view()}
        </div>
    }
}
