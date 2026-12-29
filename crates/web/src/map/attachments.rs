use leptos::prelude::*;
use web_sys::HtmlInputElement;
use yergis_core::Attachment;

use crate::{api, state::App};

#[component]
pub fn Attachments(layer_id: i64, feature_id: i64, can_edit: bool) -> impl IntoView {
    let app = App::get();
    let files = RwSignal::new(Vec::<Attachment>::new());
    let busy = RwSignal::new(false);
    let path = move || format!("/layers/{layer_id}/features/{feature_id}/attachments");
    let reload = move || {
        app.run(async move {
            files.set(api::get(&path()).await?);
            Ok(())
        });
    };
    reload();

    let upload = move |input: HtmlInputElement| {
        let Some(file) = input.files().and_then(|files| files.get(0)) else { return };
        // Shu faylni qayta tanlaganda ham hodisa kelishi uchun.
        input.set_value("");
        app.run(async move {
            busy.set(true);
            let target = format!("{}?name={}", path(), api::encode(&file.name()));
            let outcome: api::Result<Attachment> = api::post_file(&target, file).await;
            busy.set(false);
            outcome?;
            reload();
            Ok(())
        });
    };
    let row = move |file: Attachment| {
        let id = file.id;
        let href = format!("/api/layers/{layer_id}/attachments/{id}");
        let remove = move |_| {
            app.run(async move {
                api::delete(&format!("/layers/{layer_id}/attachments/{id}")).await?;
                reload();
                Ok(())
            });
        };
        let is_image = ["image/png", "image/jpeg", "image/webp"].contains(&file.mime.as_str());
        let preview = is_image.then(|| view! { <img src=href.clone() alt="" loading="lazy"/> });
        view! {
            <li>
                <a href=href target="_blank" rel="noopener">
                    {preview}
                    {file.name}
                </a>
                <small>{format!("{} KB", file.size / 1024 + 1)}</small>
                {can_edit.then(|| view! {
                    <button class="icon" aria-label="Faylni o'chirish" on:click=remove>"✕"</button>
                })}
            </li>
        }
    };
    view! {
        <Show when=move || can_edit || !files.with(Vec::is_empty)>
            <section class="attachments">
                <h3>"Fayllar"</h3>
                <ul>{move || files.get().into_iter().map(row).collect_view()}</ul>
                {can_edit.then(|| view! {
                    <label class="upload">
                        <input type="file" disabled=busy on:change:target=move |event| upload(event.target())/>
                        {move || if busy.get() { "Yuklanmoqda…" } else { "Fayl qo'shish" }}
                    </label>
                })}
            </section>
        </Show>
    }
}
