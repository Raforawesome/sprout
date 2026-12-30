use crate::{AppState, components::NexusAccount, state::THEMES};
use dioxus::{
    desktop::window,
    document::{Stylesheet, eval},
    prelude::*,
};

#[component]
pub fn TitleHeader(sub_title: String) -> Element {
    let state = use_context::<AppState>();
    let settings = state.settings();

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
            class: "relative w-full flex flex-row items-center justify-center gap-4 p-4",

            div {
                class: "mx-2",
                class: if !settings.opened_settings { "tooltip tooltip-open tooltip-bottom tooltip-primary" },
                "data-tip": "Click me for settings",
                button {
                    class: "block cursor-pointer transition-transform hover:scale-110 active:scale-95",
                    title: "Settings",
                    "aria-label": "Settings",
                    // The header behind this drags the window.
                    onmousedown: |evt| evt.stop_propagation(),
                    onclick: move |_| open_settings(state),
                    img { class: "sprout-icon h-15", src: asset!("public/sprout@1x-opt.webp") }
                }
            }
            SettingsModal {}

            h1 { class: "text-5xl font-semibold text-base-content", "Sprout" }
            h1 { class: "text-5xl font-normal text-base-content", "|" }
            h1 { class: "text-5xl font-light text-base-content", "{sub_title}" }

            button {
                class: "btn btn-ghost btn-circle absolute",
                // Elsewhere the window buttons are in this corner.
                class: if cfg!(target_os = "macos") { "right-4" } else { "right-20" },
                title: "Settings",
                "aria-label": "Settings",
                // The header behind this drags the window.
                onmousedown: |evt| evt.stop_propagation(),
                onclick: move |_| open_settings(state),
                span { class: "material-symbols-outlined", "aria-hidden": true, "settings" }
            }
        }

        if settings.header_rule {
            hr { class: "h-px border-accent my-1 opacity-50 drop-shadow-sm" }
        }
    }
}

fn open_settings(state: AppState) {
    eval("document.getElementById('settings_modal').showModal()");
    if !state.settings().opened_settings {
        state.update_settings(|s| s.opened_settings = true);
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
                class: "modal-box max-w-xl flex flex-col gap-5",
                h2 { class: "text-base-content font-semibold text-lg", "Settings" }

                label {
                    class: "flex flex-row items-center justify-between text-base-content cursor-pointer",
                    "Line under the header"
                    input {
                        r#type: "checkbox",
                        checked: state.settings().header_rule,
                        class: "toggle toggle-primary",
                        oninput: move |evt| {
                            let checked = evt.checked();
                            state.update_settings(|s| s.header_rule = checked);
                        },
                    }
                }

                // Windows without a game, such as the mod browser, can't change it.
                if let Some(game) = state.game() {
                    div {
                        class: "flex flex-row items-center justify-between gap-4 text-base-content",
                        div {
                            class: "min-w-0",
                            p { "Game folder" }
                            p {
                                class: "text-xs text-base-content/60 truncate",
                                title: "{game.path().display()}",
                                "{game.path().display()}"
                            }
                        }
                        button {
                            class: "btn btn-sm",
                            // This would interrupt a download.
                            disabled: state.is_busy() || state.is_downloading(),
                            onclick: |_| {
                                eval("document.getElementById('settings_modal').close()");
                                navigator().push("/import");
                            },
                            "Change"
                        }
                    }
                }

                // Only macOS passes the site's links on to Sprout so far.
                if cfg!(target_os = "macos") {
                    NexusAccount {}
                }

                div {
                    class: "flex flex-col gap-2",
                    p { class: "text-base-content", "Theme" }
                    div {
                        class: "grid grid-cols-3 gap-2 p-2 max-h-64 overflow-y-auto rounded-box border border-base-content/20 bg-base-300",
                        for theme in THEMES {
                            ThemeTile { theme }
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

/// Drawn in the theme's own colours, as a preview.
#[component]
fn ThemeTile(theme: &'static str) -> Element {
    let state = use_context::<AppState>();
    let is_current = state.theme() == theme;

    rsx! {
        button {
            "data-theme": theme,
            "aria-pressed": is_current,
            class: "flex flex-row items-center justify-between rounded-field px-3 py-2 bg-base-100 text-base-content text-sm capitalize whitespace-nowrap cursor-pointer outline-offset-1",
            class: if is_current { "outline-2 outline-primary" } else { "hover:outline-1" },
            onclick: move |_| state.update_settings(|s| s.theme = Some(theme.to_string())),
            "{theme}"
            span {
                class: "flex flex-row gap-1",
                span { class: "size-2 rounded-full bg-primary" }
                span { class: "size-2 rounded-full bg-secondary" }
                span { class: "size-2 rounded-full bg-accent" }
            }
        }
    }
}
