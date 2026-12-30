use crate::AppState;
use dioxus::prelude::*;
use sprout_core::{
    LinkHandler,
    nexus::{API_KEYS_PAGE, ApiKey, Nexus},
};

/// Lets the user add the key that Nexus Mods downloads need.
#[component]
pub fn NexusAccount() -> Element {
    let state = use_context::<AppState>();
    let mut has_key = use_signal(|| matches!(ApiKey::load(&state.data()), Ok(Some(_))));
    let mut checking = use_signal(|| false);
    // Settings cover the app's usual messages, so this shows its own.
    let mut message = use_signal(|| None::<Result<String, String>>);

    let connect = move |evt: FormEvent| async move {
        evt.prevent_default();
        let Some(FormValue::Text(key)) = evt.get_first("key") else {
            return;
        };
        checking.set(true);
        let result = connect(state, ApiKey::new(&key)).await;
        checking.set(false);
        if result.is_ok() {
            has_key.set(true);
            // Other mod managers keep the links until the user says otherwise.
            if state.link_handler() == LinkHandler::Nothing {
                let _ = state.receive_links();
            }
        }
        message.set(Some(
            result
                .map(|name| format!("Connected as {name}"))
                .map_err(|e| e.to_string()),
        ));
    };
    let disconnect = move |_| match ApiKey::forget(&state.data()) {
        Ok(()) => {
            has_key.set(false);
            message.set(None);
        }
        Err(e) => message.set(Some(Err(e.to_string()))),
    };

    rsx! {
        div {
            class: "flex flex-col gap-2 text-base-content",
            p { "Nexus Mods" }
            if has_key() {
                div {
                    class: "flex flex-row items-center justify-between",
                    p { class: "text-sm text-base-content/70", "API key saved" }
                    button { class: "btn btn-sm", onclick: disconnect, "Disconnect" }
                }
                if state.link_handler() != LinkHandler::Sprout {
                    div {
                        class: "flex flex-row items-center justify-between gap-4",
                        p {
                            class: "text-sm text-base-content/70",
                            if state.link_handler() == LinkHandler::Other {
                                "The site's download buttons open another app"
                            } else {
                                "The site's download buttons don't open Sprout yet"
                            }
                        }
                        button {
                            class: "btn btn-sm",
                            onclick: move |_| {
                                let result = state.receive_links();
                                message.set(result.err().map(|e| Err(e.to_string())));
                            },
                            "Use Sprout"
                        }
                    }
                }
            } else {
                p {
                    class: "text-sm text-base-content/70",
                    "Paste your "
                    a { class: "link", href: API_KEYS_PAGE, "personal API key" }
                    " to install mods with the site's \"Mod Manager Download\" button."
                }
                form {
                    class: "flex flex-row gap-2",
                    onsubmit: connect,
                    input {
                        r#type: "password",
                        name: "key",
                        class: "input flex-1",
                        "aria-label": "Nexus Mods API key",
                        autocomplete: "off",
                        required: true,
                    }
                    button { class: "btn btn-primary", disabled: checking(), "Connect" }
                }
            }
            match message() {
                Some(Ok(text)) => rsx! { p { class: "text-sm", "{text}" } },
                Some(Err(text)) => rsx! { p { class: "text-sm text-error", "{text}" } },
                None => rsx! {},
            }
        }
    }
}

/// Saves the key if it works, and returns the name of its account.
async fn connect(state: AppState, key: ApiKey) -> sprout_core::Result<String> {
    let name = Nexus::new(key.clone())?.user_name().await?;
    key.save(&state.data())?;
    Ok(name)
}
