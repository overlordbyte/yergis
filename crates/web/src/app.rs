use leptos::prelude::*;
use yergis_core::Capability;

use crate::{
    admin::AdminPage,
    api, bridge,
    login::{LoginDialog, PasswordDialog},
    map::MapPage,
    state::{self, Page},
};

#[component]
pub fn App() -> impl IntoView {
    let app = state::App::provide();
    app.run(app.reload_session());

    let show_page = move |page| {
        app.page.set(page);
        // Yashirilgan xarita qayta ochilganda o'lchamini yangilaydi.
        request_animation_frame(bridge::resize);
    };
    let logout = move |_| {
        app.run(async move {
            api::post_unit("/auth/logout", &()).await?;
            app.page.set(Page::Map);
            app.reload_session().await
        });
    };
    let password_open = RwSignal::new(false);
    let is_admin = move || app.can(Capability::ManageLayers) || app.can(Capability::ManageUsers);
    let tab = move |page, label| {
        view! {
            <button class="tab" aria-pressed=move || (app.page.get() == page).to_string()
                on:click=move |_| show_page(page)>{label}</button>
        }
    };
    view! {
        <header class="topbar">
            <img src="/icon.svg" alt="" width="26" height="26"/>
            <strong>"YerGIS"</strong>
            <nav>
                <Show when=is_admin>{tab(Page::Map, "Xarita")} {tab(Page::Admin, "Boshqaruv")}</Show>
            </nav>
            <div class="account">
                {move || match app.profile.get() {
                    Some(profile) => view! {
                        <button class="who" title="Parolni almashtirish" on:click=move |_| password_open.set(true)>
                            {profile.username} <small>{profile.role_name}</small>
                        </button>
                        <button on:click=logout>"Chiqish"</button>
                    }.into_any(),
                    None => view! {
                        <button on:click=move |_| app.login_open.set(true)>"Kirish"</button>
                    }.into_any(),
                }}
            </div>
        </header>
        <main>
            // Xarita holati yo'qolmasligi uchun sahifa almashganda yashiriladi, o'chirilmaydi.
            <div class="page" hidden=move || app.page.get() != Page::Map><MapPage/></div>
            <Show when=move || app.page.get() == Page::Admin && is_admin()><AdminPage/></Show>
        </main>
        <Show when=move || app.login_open.get()><LoginDialog/></Show>
        <Show when=move || password_open.get()><PasswordDialog open=password_open/></Show>
        <div class="toasts" role="status">
            {move || app.toast.get().map(|toast| view! {
                <p class="toast" class:is-error=toast.is_error>{toast.text}</p>
            })}
        </div>
    }
}
