//! Boshqaruv sahifalari: foydalanuvchilar, rollar va jurnal.

mod audit;
mod roles;
mod users;

use leptos::prelude::*;

use crate::shell::layout::{Layout, Page};

#[component]
pub fn AdminPage() -> impl IntoView {
    let layout: Layout = expect_context();
    view! {
        <div class="content">
            {move || match layout.page.get() {
                Page::Map => ().into_any(),
                Page::Users => view! { <users::UsersSection/> }.into_any(),
                Page::Roles => view! { <roles::RolesSection/> }.into_any(),
                Page::Audit => view! { <audit::AuditSection/> }.into_any(),
            }}
        </div>
    }
}
