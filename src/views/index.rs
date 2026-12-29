use crate::AppState;
use dioxus::prelude::*;

/// Opens the game from last time, or asks for one.
#[component]
pub fn IndexScreen() -> Element {
    let state = use_context::<AppState>();

    use_effect(move || {
        let saved = state.settings().game_path;
        let opened = match saved.map(|path| state.open_game(&path)) {
            Some(Ok(())) => true,
            Some(Err(e)) => {
                state.report([e.to_string()]);
                false
            }
            None => false,
        };
        navigator().replace(if opened { "/mods" } else { "/import" });
    });

    rsx! {}
}
