use crate::{AppState, state::THEMES};
use dioxus::{
    desktop::window,
    document::{Stylesheet, eval},
    prelude::*,
};

#[component]
pub fn TitleHeader(sub_title: String) -> Element {
    let state = use_context::<AppState>();
    let header_rule = state.settings().header_rule;

    rsx! {
        Stylesheet { href: asset!("src/components/css/title_header.css") }
        if cfg!(not(target_os = "macos")) {
            div {
                class: "title-buttons",
                button {
                    class: "material-symbols-outlined title-button",
                    style: "color:#ff9f43",
                    onclick: |_| window().set_minimized(true),
                    "close_fullscreen"
                }
                button {
                    class: "material-symbols-outlined title-button",
                    style: "color:#ee5253",
                    onclick: |_| window().close(),
                    "cancel"
                }
            }
        }
        div {
            onmousedown: |_| window().drag(),
            id: "title-header",
            class: "w-full flex flex-row items-center justify-center gap-4 p-4",

            button {
                class: "mx-2",
                onclick: |_| {
                    eval("document.getElementById('settings_modal').showModal()");
                },
                img { class: "sprout-icon h-15", src: asset!("public/sprout@1x-opt.webp") }
            }
            SettingsModal {}

            h1 { class: "text-5xl font-semibold text-base-content", "Sprout" }
            h1 { class: "text-5xl font-normal text-base-content", "|" }
            h1 { class: "text-5xl font-light text-base-content", "{sub_title}" }
        }

        if header_rule {
            hr { class: "h-px border-accent my-1 opacity-50 drop-shadow-sm" }
        }
    }
}

#[component]
fn SettingsModal() -> Element {
    let state = use_context::<AppState>();

    rsx! {
        dialog {
            id: "settings_modal",
            class: "modal",
            // The header behind this drags the window.
            onmousedown: |evt| evt.stop_propagation(),

            div {
                class: "modal-box w-1/3 h-1/2 bg-base-200 flex flex-col items-center",
                p { class: "text-base-content font-semibold text-lg", "Sprout Settings" }
                p { class: "text-base-content text-md", "Current theme: {state.theme()}" }

                div {
                    class: "flex flex-row gap-3 my-4",
                    input {
                        r#type: "checkbox",
                        checked: state.settings().header_rule,
                        class: "checkbox",
                        oninput: move |evt| {
                            let checked = evt.checked();
                            state.update_settings(|s| s.header_rule = checked);
                        },
                    }
                    p { class: "text-md", "Draw header rule" }
                }
                details {
                    class: "dropdown",
                    summary { class: "btn btn-neutral mt-4 btn-wide", "Show Themes" }
                    ul {
                        class: "p-2 shadow menu dropdown-content rounded-box bg-base-100 w-52",
                        for theme in THEMES {
                            li {
                                button {
                                    onclick: move |_| {
                                        state.update_settings(|s| s.theme = Some(theme.to_string()));
                                    },
                                    "{theme}"
                                }
                            }
                        }
                    }
                }
            }

            form {
                method: "dialog",
                class: "modal-backdrop",
                button { "close" }
            }
        }
    }
}
