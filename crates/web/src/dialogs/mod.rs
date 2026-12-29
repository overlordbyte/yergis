//! Alohida oynalar: ma'lumot qo'shish, qatlam xossalari, chop etish, parol.

mod add_data;
mod print;
mod properties;

use leptos::prelude::*;

use self::properties::Section;

use crate::{
    icons::Icon,
    login::{LoginDialog, PasswordDialog},
    shell::layout::{Dialog, Layout},
    state::App,
};

#[component]
pub fn Dialogs() -> impl IntoView {
    let app = App::get();
    let layout: Layout = expect_context();
    view! {
        {move || layout.dialog.get().map(|dialog| match dialog {
            Dialog::AddData(source) => view! { <add_data::AddData source/> }.into_any(),
            Dialog::Properties(id) => view! { <properties::Properties id section=Section::General/> }.into_any(),
            Dialog::Access(id) => view! { <properties::Properties id section=Section::Access/> }.into_any(),
            Dialog::Print => view! { <print::PrintDialog/> }.into_any(),
            Dialog::Password => view! { <PasswordDialog/> }.into_any(),
        })}
        <Show when=move || app.login_open.get()><LoginDialog/></Show>
        <div class="toasts" role="status">
            {move || app.toast.get().map(|toast| view! {
                <p class="toast" class:is-error=toast.is_error>{toast.text}</p>
            })}
        </div>
    }
}

/// Sarlavhali oyna, chap tomonida bo'limlar ro'yxati bilan.
#[component]
fn Window(
    #[prop(into)] title: String,
    /// Bo'limlar ro'yxati.
    #[prop(into)]
    sections: ViewFn,
    children: Children,
) -> impl IntoView {
    let layout: Layout = expect_context();
    let label = title.clone();
    // Klaviatura bilan ishlaganda fokus oyna ichidan boshlanadi.
    let window = NodeRef::<leptos::html::Div>::new();
    window.on_load(|element| {
        let _ = element.focus();
    });
    view! {
        <div class="overlay">
            <div class="window" node_ref=window tabindex="-1" role="dialog" aria-modal="true" aria-label=label>
                <header>
                    <h2>{title}</h2>
                    <button class="icon" aria-label="Yopish" on:click=move |_| layout.dialog.set(None)>
                        {Icon::Close.view()}</button>
                </header>
                <nav role="tablist">{sections.run()}</nav>
                <div class="window-body">{children()}</div>
            </div>
        </div>
    }
}

/// Oyna chap tomonidagi bitta bo'lim tugmasi.
fn section<T: Copy + PartialEq + Send + Sync + 'static>(
    current: RwSignal<T>,
    value: T,
    icon: Icon,
    label: &'static str,
) -> impl IntoView {
    view! {
        <button type="button" role="tab" aria-selected=move || (current.get() == value).to_string()
            on:click=move |_| current.set(value)>{icon.view()} {label}</button>
    }
}
