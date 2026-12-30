use crate::{AppState, state::DEFAULT_THEME};
use dioxus::{
    document::{Script, Stylesheet},
    prelude::*,
};

/// The root of every window: provides [`AppState`], styles and error messages.
#[component]
pub fn Shell(children: Element) -> Element {
    let state = use_hook(|| {
        AppState::load()
            .map(provide_context)
            .map_err(|e| e.to_string())
    });
    let theme = state.as_ref().map_or(DEFAULT_THEME, AppState::theme);

    rsx! {
        style { {font_faces()} }
        Stylesheet { href: asset!("public/global.css") }
        Stylesheet { href: asset!("public/daisyui.css") }
        Stylesheet { href: asset!("public/daisy_themes.css") }
        Script { src: asset!("public/tailwind.js") }
        div {
            "data-theme": theme,
            class: "bg-base-200 flex flex-col h-screen w-screen overflow-x-clip",
            match state {
                Ok(state) => rsx! {
                    {children}
                    Messages { messages: state.messages() }
                },
                Err(message) => rsx! {
                    p { class: "m-auto p-8 text-error", "{message}" }
                },
            }
        }
    }
}

#[component]
fn Messages(messages: Vec<String>) -> Element {
    let state = use_context::<AppState>();
    if messages.is_empty() {
        return rsx! {};
    }
    rsx! {
        div {
            role: "alert",
            class: "alert alert-error fixed bottom-4 inset-x-4 z-50 flex flex-row items-center",
            ul {
                class: "flex-grow max-h-40 overflow-y-auto break-words",
                for message in messages {
                    li { "{message}" }
                }
            }
            button {
                class: "btn btn-sm",
                onclick: move |_| state.dismiss_messages(),
                "Dismiss"
            }
        }
    }
}

/// Bundled files are renamed, so stylesheets can't refer to fonts themselves.
fn font_faces() -> String {
    let fonts = [
        ("Inter", asset!("public/Inter-VariableFont.ttf")),
        ("Outfit", asset!("public/Outfit-VariableFont.ttf")),
        (
            "Material Symbols Outlined",
            asset!("public/material_symbols_outlined.woff2"),
        ),
    ];
    fonts
        .iter()
        .map(|(family, file)| {
            format!(
                "@font-face {{ font-family: \"{family}\"; font-weight: 100 900; src: url(\"{file}\"); }}\n"
            )
        })
        .collect()
}
