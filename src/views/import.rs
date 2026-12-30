use crate::{AppState, components::TitleHeader};
use dioxus::prelude::*;

#[component]
pub fn ImportScreen() -> Element {
    let state = use_context::<AppState>();
    let mut error = use_signal(|| None::<String>);

    let choose_folder = move |_| async move {
        let picked = rfd::AsyncFileDialog::new()
            .set_title("Select your Stardew Valley folder")
            .pick_folder()
            .await;
        let Some(folder) = picked else { return };
        match state.open_game(folder.path()) {
            Ok(()) => {
                state.dismiss_messages();
                navigator().replace("/mods");
            }
            Err(e) => error.set(Some(e.to_string())),
        }
    };

    rsx! {
        TitleHeader { sub_title: "Import" }

        div { // content frame for the rest of the page
            class: "flex items-center justify-center flex-grow",

            fieldset {
                class: "w-md fieldset -mt-20",
                legend { class: "w-md text-base fieldset-legend", "Select game directory:" }
                button {
                    class: "btn w-md",
                    class: if error().is_some() { "btn-error" } else { "btn-primary" },
                    onclick: choose_folder,
                    "Choose Folder"
                }
                if state.library().is_some() {
                    button {
                        class: "btn btn-ghost w-md",
                        onclick: |_| {
                            navigator().replace("/mods");
                        },
                        "Cancel"
                    }
                }
                label {
                    class: "w-md text-base fieldset-label break-words",
                    if let Some(error) = error() {
                        "{error}"
                    } else {
                        if cfg!(target_os = "macos") {
                            "Pick the Stardew Valley folder, or the one containing Stardew Valley.app."
                        } else {
                            "Pick the Stardew Valley folder."
                        }
                    }
                }
            }
        }
    }
}
