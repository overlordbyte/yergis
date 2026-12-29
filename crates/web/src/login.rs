use leptos::{ev::SubmitEvent, prelude::*};
use yergis_core::{Credentials, PasswordChange};

use crate::{api, state::App, ui::TextField};

#[component]
pub fn LoginDialog() -> impl IntoView {
    let app = App::get();
    let username = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let busy = RwSignal::new(false);

    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        busy.set(true);
        error.set(None);
        app.run(async move {
            let credentials =
                Credentials { username: username.get_untracked(), password: password.get_untracked() };
            let outcome = api::post_unit("/auth/login", &credentials).await;
            busy.set(false);
            match outcome {
                Ok(()) => {
                    app.login_open.set(false);
                    app.reload_session().await
                }
                Err(message) => {
                    error.set(Some(message));
                    Ok(())
                }
            }
        });
    };
    view! {
        <div class="overlay" on:keydown=move |event| if event.key() == "Escape" { app.login_open.set(false) }>
            <form class="dialog" role="dialog" aria-label="Tizimga kirish" on:submit=submit>
                <h2>"Tizimga kirish"</h2>
                <TextField label="Login" value=username autocomplete="username"/>
                <TextField label="Parol" value=password kind="password" autocomplete="current-password"/>
                {move || error.get().map(|text| view! { <p class="error" role="alert">{text}</p> })}
                <div class="actions">
                    <button type="submit" class="primary" disabled=busy>"Kirish"</button>
                    <button type="button" on:click=move |_| app.login_open.set(false)>"Bekor qilish"</button>
                </div>
            </form>
        </div>
    }
}

#[component]
pub fn PasswordDialog(open: RwSignal<bool>) -> impl IntoView {
    let app = App::get();
    let current = RwSignal::new(String::new());
    let new = RwSignal::new(String::new());
    let error = RwSignal::new(None::<String>);
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        app.run(async move {
            let change = PasswordChange { current: current.get_untracked(), new: new.get_untracked() };
            match api::post_unit("/auth/password", &change).await {
                Ok(()) => {
                    open.set(false);
                    app.notify("Parol almashtirildi");
                }
                Err(message) => error.set(Some(message)),
            }
            Ok(())
        });
    };
    view! {
        <div class="overlay" on:keydown=move |event| if event.key() == "Escape" { open.set(false) }>
            <form class="dialog" role="dialog" aria-label="Parolni almashtirish" on:submit=submit>
                <h2>"Parolni almashtirish"</h2>
                <TextField label="Hozirgi parol" value=current kind="password" autocomplete="current-password"/>
                <TextField label="Yangi parol (kamida 10 belgi)" value=new kind="password" autocomplete="new-password"/>
                {move || error.get().map(|text| view! { <p class="error" role="alert">{text}</p> })}
                <div class="actions">
                    <button type="submit" class="primary">"Almashtirish"</button>
                    <button type="button" on:click=move |_| open.set(false)>"Bekor qilish"</button>
                </div>
            </form>
        </div>
    }
}
