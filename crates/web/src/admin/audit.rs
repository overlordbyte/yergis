use leptos::prelude::*;
use yergis_core::AuditEntry;

use crate::{api, state::App};

#[component]
pub fn AuditSection() -> impl IntoView {
    let app = App::get();
    let entries = RwSignal::new(Vec::<AuditEntry>::new());
    app.run(async move {
        entries.set(api::get("/audit").await?);
        Ok(())
    });
    view! {
        <h1>"Jurnal"</h1>
        <p class="note">"Oxirgi 200 ta amal, vaqt UTC bo'yicha."</p>
        <table>
            <thead><tr><th>"Vaqt"</th><th>"Foydalanuvchi"</th><th>"Amal"</th><th>"Nima bilan"</th></tr></thead>
            <tbody>
                {move || entries.get().into_iter().map(|entry| view! {
                    <tr>
                        <td class="number">{entry.at}</td>
                        <td>{entry.username}</td>
                        <td>{action_label(&entry.action)}</td>
                        <td>{entry.target}</td>
                    </tr>
                }).collect_view()}
            </tbody>
        </table>
    }
}

fn action_label(action: &str) -> String {
    let label = match action {
        "login" => "Tizimga kirdi",
        "user.password" => "Parolini almashtirdi",
        "user.create" => "Foydalanuvchi qo'shdi",
        "user.update" => "Foydalanuvchini o'zgartirdi",
        "role.create" => "Rol qo'shdi",
        "role.update" => "Rolni o'zgartirdi",
        "role.delete" => "Rolni o'chirdi",
        "group.create" => "Guruh yaratdi",
        "layer.create" => "Bo'sh qatlam yaratdi",
        "layer.publish" => "Qatlam nashr qildi",
        "layer.import" => "Qatlam import qildi",
        "layer.update" => "Qatlam sozlamasini o'zgartirdi",
        "layer.order" => "Qatlamlar tartibini o'zgartirdi",
        "layer.grants" => "Qatlam ruxsatini o'zgartirdi",
        "layer.unpublish" => "Nashrdan oldi",
        "feature.create" => "Obyekt qo'shdi",
        "feature.update" => "Obyektni o'zgartirdi",
        "feature.delete" => "Obyektni o'chirdi",
        "attachment.create" => "Fayl biriktirdi",
        "attachment.delete" => "Faylni o'chirdi",
        "analysis.run" => "Tahlil bajardi",
        other => other,
    };
    label.to_owned()
}
