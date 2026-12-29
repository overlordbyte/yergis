use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{NewUser, User, UserPatch};

use super::Roles;
use crate::{
    api,
    state::App,
    ui::{SelectField, TextField, parse_id},
};

async fn load(users: RwSignal<Vec<User>>) -> api::Result<()> {
    users.set(api::get("/users").await?);
    Ok(())
}

#[component]
pub fn UsersSection() -> impl IntoView {
    let app = App::get();
    let users = RwSignal::new(Vec::<User>::new());
    app.run(load(users));
    let changed = Callback::new(move |()| app.run(load(users)));
    view! {
        <h1>"Foydalanuvchilar"</h1>
        <table>
            <thead><tr><th>"Login"</th><th>"Ism"</th><th>"Rol"</th><th>"Holat"</th><th>"Yangi parol"</th></tr></thead>
            <tbody>
                {move || users.get().into_iter().map(|user| view! { <UserRow user changed/> }).collect_view()}
            </tbody>
        </table>
        <NewUserForm changed/>
    }
}

#[component]
fn UserRow(user: User, changed: Callback<()>) -> impl IntoView {
    let app = App::get();
    let roles: Roles = expect_context();
    let id = user.id;
    let password = RwSignal::new(String::new());
    let patch = move |patch: UserPatch| {
        app.run(async move {
            let outcome = api::patch::<User>(&format!("/users/{id}"), &patch).await;
            // Rad etilganda ham jadval serverdagi holatga qaytadi.
            changed.run(());
            outcome.map(|user| app.notify(&format!("{} yangilandi", user.username)))
        });
    };
    let set_password = move |event: SubmitEvent| {
        event.prevent_default();
        patch(UserPatch { password: Some(password.get_untracked()), ..UserPatch::default() });
    };
    view! {
        <tr class:is-dimmed=!user.active>
            <td>{user.username.clone()}</td>
            <td>{user.full_name}</td>
            <td>
                <select aria-label=format!("{} roli", user.username) on:change:target=move |event| {
                    patch(UserPatch { role_id: parse_id(&event.target().value()), ..UserPatch::default() });
                }>
                    {move || roles.options().into_iter().map(|(key, text)| {
                        let selected = key == user.role_id.to_string();
                        view! { <option value=key selected=selected>{text}</option> }
                    }).collect_view()}
                </select>
            </td>
            <td>
                <button on:click=move |_| patch(UserPatch { active: Some(!user.active), ..UserPatch::default() })>
                    {if user.active { "Bloklash" } else { "Faollashtirish" }}
                </button>
            </td>
            <td>
                <form class="inline" on:submit=set_password>
                    <input type="password" autocomplete="new-password" minlength="10" required
                        aria-label=format!("{} uchun yangi parol", user.username) bind:value=password/>
                    <button type="submit">"O'rnatish"</button>
                </form>
            </td>
        </tr>
    }
}

#[component]
fn NewUserForm(changed: Callback<()>) -> impl IntoView {
    let app = App::get();
    let roles: Roles = expect_context();
    let username = RwSignal::new(String::new());
    let full_name = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let role = RwSignal::new(String::new());
    let options = Signal::derive(move || {
        let mut options = vec![(String::new(), "Tanlang".to_owned())];
        options.extend(roles.options());
        options
    });
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let role_id = parse_id(&role.get_untracked()).ok_or("rolni tanlang")?;
            let user = NewUser {
                username: username.get_untracked(),
                full_name: full_name.get_untracked(),
                password: password.get_untracked(),
                role_id,
            };
            let created: User = api::post("/users", &user).await?;
            for input in [username, full_name, password] {
                input.set(String::new());
            }
            changed.run(());
            app.notify(&format!("{} qo'shildi", created.username));
            Ok(())
        });
    };
    view! {
        <form class="card" on:submit=submit>
            <h2>"Yangi foydalanuvchi"</h2>
            <div class="grid">
                <TextField label="Login" value=username autocomplete="off"/>
                <TextField label="Ism-familiya" value=full_name autocomplete="off"/>
                <TextField label="Parol (kamida 10 belgi)" value=password kind="password" autocomplete="new-password"/>
                <SelectField label="Rol" value=role options/>
            </div>
            <button type="submit" class="primary">"Qo'shish"</button>
        </form>
    }
}
