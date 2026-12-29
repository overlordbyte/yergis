use std::time::Duration;

use leptos::prelude::*;
use yergis_core::SearchHit;

use super::MapState;
use crate::{api, bridge, icons::Icon, state::App};

const DELAY: Duration = Duration::from_millis(300);
/// Topilgan koordinata atrofida ko'rsatiladigan hudud, gradus.
const COORDINATE_MARGIN: f64 = 0.002;

/// "41.31, 69.24" – xaritadagi kabi avval kenglik, keyin uzunlik.
fn parse_coordinates(text: &str) -> Option<[f64; 2]> {
    let (latitude, longitude) = text.split_once([',', ' '])?;
    let (latitude, longitude): (f64, f64) = (latitude.trim().parse().ok()?, longitude.trim().parse().ok()?);
    (latitude.abs() <= 85.0 && longitude.abs() <= 180.0).then_some([longitude, latitude])
}

#[component]
pub fn SearchBox() -> impl IntoView {
    let app = App::get();
    let map: MapState = expect_context();
    let text = RwSignal::new(String::new());
    let hits = RwSignal::new(None::<Vec<SearchHit>>);

    let find = move || {
        let query = text.get_untracked().trim().to_owned();
        if query.chars().count() < 2 || parse_coordinates(&query).is_some() {
            hits.set(None);
            return;
        }
        app.run(async move {
            let found = api::get(&format!("/search?q={}", api::encode(&query))).await?;
            // Javob kelguncha matn o'zgargan bo'lishi mumkin.
            if text.get_untracked().trim() == query {
                hits.set(Some(found));
            }
            Ok(())
        });
    };
    let on_input = move |_| {
        let typed = text.get_untracked();
        set_timeout(
            move || {
                if text.get_untracked() == typed {
                    find()
                }
            },
            DELAY,
        );
    };
    let submit = move |event: leptos::ev::SubmitEvent| {
        event.prevent_default();
        match parse_coordinates(text.get_untracked().trim()) {
            Some([x, y]) => bridge::fit_bounds([
                x - COORDINATE_MARGIN,
                y - COORDINATE_MARGIN,
                x + COORDINATE_MARGIN,
                y + COORDINATE_MARGIN,
            ]),
            None => find(),
        }
    };
    let row = move |hit: SearchHit| {
        let open = move |_| {
            hits.set(None);
            map.select(hit.layer_id, hit.feature_id, true);
        };
        view! { <li><button on:click=open>{hit.text} <small>{hit.layer_title}</small></button></li> }
    };
    view! {
        <form class="search" role="search" on:submit=submit>
            {Icon::Search.view()}
            <input type="search" placeholder="Qidirish: nom, raqam yoki koordinata" aria-label="Qidirish"
                bind:value=text on:input=on_input/>
            {move || hits.get().map(|found| if found.is_empty() {
                view! { <p class="note">"Hech narsa topilmadi."</p> }.into_any()
            } else {
                view! { <ul>{found.into_iter().map(row).collect_view()}</ul> }.into_any()
            })}
        </form>
    }
}
