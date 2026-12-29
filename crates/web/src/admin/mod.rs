//! Boshqaruv sahifasi.

mod audit;
mod create;
mod layers;
mod roles;
mod users;

use leptos::prelude::*;
use yergis_core::{Capability, Role};

use crate::{api, state::App};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Layers,
    Users,
    Roles,
    Audit,
}

/// Bo'limlar o'rtasida umumiy: rollar ro'yxati.
#[derive(Clone, Copy)]
struct Roles(RwSignal<Vec<Role>>);

impl Roles {
    async fn reload(self) -> api::Result<()> {
        self.0.set(api::get("/roles").await?);
        Ok(())
    }

    /// `SelectField` uchun variantlar.
    fn options(self) -> Vec<(String, String)> {
        self.0.with(|roles| roles.iter().map(|role| (role.id.to_string(), role.name.clone())).collect())
    }
}

#[component]
pub fn AdminPage() -> impl IntoView {
    let app = App::get();
    let roles = Roles(RwSignal::new(Vec::new()));
    provide_context(roles);
    app.run(roles.reload());

    let manages_layers = app.can(Capability::ManageLayers);
    let manages_users = app.can(Capability::ManageUsers);
    let section = RwSignal::new(if manages_layers { Section::Layers } else { Section::Users });
    let link = move |target, label| {
        view! {
            <button aria-pressed=move || (section.get() == target).to_string()
                on:click=move |_| section.set(target)>{label}</button>
        }
    };
    view! {
        <div class="admin">
            <nav class="sections">
                {manages_layers.then(|| link(Section::Layers, "Qatlamlar"))}
                {manages_users.then(|| view! {
                    {link(Section::Users, "Foydalanuvchilar")}
                    {link(Section::Roles, "Rollar")}
                    {link(Section::Audit, "Jurnal")}
                })}
            </nav>
            <div class="content">
                {move || match section.get() {
                    Section::Layers => view! { <layers::LayersSection/> }.into_any(),
                    Section::Users => view! { <users::UsersSection/> }.into_any(),
                    Section::Roles => view! { <roles::RolesSection/> }.into_any(),
                    Section::Audit => view! { <audit::AuditSection/> }.into_any(),
                }}
            </div>
        </div>
    }
}

/// Guruhlar: ota tugun tanlash uchun.
fn group_options(app: App, except: Option<i64>) -> Vec<(String, String)> {
    let mut options = vec![(String::new(), "Guruhsiz".to_owned())];
    app.layers.with(|layers| {
        let groups = layers.iter().filter(|layer| layer.is_group() && Some(layer.id) != except);
        options.extend(groups.map(|layer| (layer.id.to_string(), layer.title.clone())));
    });
    options
}
