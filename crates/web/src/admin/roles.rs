use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{Capability, Role, RoleInput};

use super::Roles;
use crate::{
    api,
    state::App,
    ui::{CheckField, ConfirmButton, TextField},
};

#[component]
pub fn RolesSection() -> impl IntoView {
    let roles: Roles = expect_context();
    let editing = RwSignal::new(None::<Role>);
    view! {
        <h1>"Rollar"</h1>
        <table>
            <thead><tr><th>"Nomi"</th><th>"Imkoniyatlari"</th><th></th></tr></thead>
            <tbody>
                {move || roles.0.get().into_iter().map(|role| {
                    let capabilities: Vec<_> = role.capabilities.iter().map(|item| item.label()).collect();
                    let capabilities =
                        if capabilities.is_empty() { "Faqat ko'rish".to_owned() } else { capabilities.join(", ") };
                    let builtin = role.builtin;
                    let name = role.name.clone();
                    view! {
                        <tr>
                            <td>{name}</td>
                            <td>{capabilities}</td>
                            <td>{if builtin {
                                view! { <small>"tizim roli"</small> }.into_any()
                            } else {
                                view! { <button on:click=move |_| editing.set(Some(role.clone()))>"O'zgartirish"</button> }
                                    .into_any()
                            }}</td>
                        </tr>
                    }
                }).collect_view()}
            </tbody>
        </table>
        {move || view! { <RoleForm role=editing.get() editing/> }}
    }
}

#[component]
fn RoleForm(role: Option<Role>, editing: RwSignal<Option<Role>>) -> impl IntoView {
    let app = App::get();
    let roles: Roles = expect_context();
    let id = role.as_ref().map(|role| role.id);
    let name = RwSignal::new(role.as_ref().map(|role| role.name.clone()).unwrap_or_default());
    let choices: Vec<(Capability, RwSignal<bool>)> = Capability::ALL
        .iter()
        .map(|item| {
            (*item, RwSignal::new(role.as_ref().is_some_and(|role| role.capabilities.contains(item))))
        })
        .collect();
    let checks = choices
        .iter()
        .map(|(item, value)| view! { <CheckField label=item.label() value=*value/> })
        .collect_view();
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        let capabilities =
            choices.iter().filter(|(_, value)| value.get_untracked()).map(|(item, _)| *item).collect();
        let input = RoleInput { name: name.get_untracked(), capabilities };
        app.run(async move {
            let saved: Role = match id {
                Some(id) => api::put(&format!("/roles/{id}"), &input).await?,
                None => api::post("/roles", &input).await?,
            };
            app.notify(&format!("«{}» roli saqlandi", saved.name));
            editing.set(None);
            name.try_set(String::new());
            roles.reload().await
        });
    };
    let delete = move || {
        app.run(async move {
            if let Some(id) = id {
                api::delete(&format!("/roles/{id}")).await?;
            }
            editing.set(None);
            roles.reload().await
        });
    };
    view! {
        <form class="card" on:submit=submit>
            <h2>{if id.is_some() { "Rolni o'zgartirish" } else { "Yangi rol" }}</h2>
            <TextField label="Nomi" value=name/>
            <fieldset><legend>"Imkoniyatlar"</legend>{checks}</fieldset>
            <div class="actions">
                <button type="submit" class="primary">"Saqlash"</button>
                {id.map(|_| view! {
                    <button type="button" on:click=move |_| editing.set(None)>"Bekor qilish"</button>
                    <ConfirmButton label="O'chirish" confirm="Rostdan o'chirilsinmi?" on_confirm=delete/>
                })}
            </div>
        </form>
    }
}
