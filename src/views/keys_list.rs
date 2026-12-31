use crate::{AppState, views::mod_screen::Icon};
use dioxus::prelude::*;
use sprout_core::{Key as ModKey, KeyUse, Scan};

/// Shows every key that mods use, with those that several share first.
#[component]
pub fn KeysButton(scan: Signal<Scan>) -> Element {
    let mut is_open = use_signal(|| false);
    rsx! {
        button {
            class: "btn btn-sm h-9 btn-quiet",
            title: "Which keys your mods use",
            onclick: move |_| is_open.set(true),
            Icon { name: "keyboard" }
            "Keys"
        }
        if is_open() {
            KeysList { scan, on_close: move |()| is_open.set(false) }
        }
    }
}

/// Finds keys by their name, or by the mods that use them.
fn search_keys<'a>(keys: &'a [ModKey], wanted: &str) -> Vec<&'a ModKey> {
    let wanted = wanted.trim().to_lowercase();
    let contains = |text: &str| text.to_lowercase().contains(&wanted);
    let has_part = |key: &&ModKey| key.parts.iter().any(|part| part.to_lowercase() == wanted);
    // Someone looking for "b" or "up" wants to know about that key, not about
    // all mods with that in their names.
    let exact: Vec<_> = keys.iter().filter(has_part).collect();
    if !exact.is_empty() || wanted.chars().count() == 1 {
        return exact;
    }
    let in_use = |u: &KeyUse| contains(&u.mod_name) || contains(&u.label);
    keys.iter()
        .filter(|key| contains(&key.name()) || key.uses.iter().any(in_use))
        .collect()
}

#[component]
fn KeysList(scan: Signal<Scan>, on_close: EventHandler<()>) -> Element {
    let state = use_context::<AppState>();
    let mut search = use_signal(String::new);
    let keys = use_resource(move || async move {
        let library = state.library()?;
        let scan = scan();
        let work = move || library.keys(&scan);
        tokio::task::spawn_blocking(work).await.ok()
    });
    let keys = keys.read();
    let ignored = state.settings().ignored_keys;
    let all = keys.as_ref().and_then(Option::as_deref).unwrap_or_default();
    let found = search_keys(all, &search.read()).into_iter();
    let is_ignored = |key: &ModKey| ignored.contains(&key.share_id());
    let (shared, rest): (Vec<_>, Vec<_>) =
        found.partition(|key| key.is_shared() && !is_ignored(key));

    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            "aria-label": "Keys",
            onkeydown: move |evt| {
                if evt.key() == Key::Escape {
                    on_close.call(());
                }
            },
            div {
                class: "modal-box max-w-3xl flex flex-col gap-3 overflow-hidden",
                div {
                    class: "flex flex-row items-center gap-3",
                    p { class: "flex-1 font-semibold text-lg", "Keys" }
                    label {
                        class: "input h-9 w-64",
                        Icon { name: "search" }
                        input {
                            r#type: "search",
                            placeholder: "Find a key or a mod",
                            "aria-label": "Find a key or a mod",
                            value: "{search}",
                            oninput: move |evt| search.set(evt.value()),
                            onmounted: move |evt| async move {
                                let _ = evt.set_focus(true).await;
                            },
                        }
                    }
                }
                div {
                    class: "min-h-0 h-96 overflow-y-auto flex flex-col gap-3 text-sm",
                    if !shared.is_empty() {
                        p {
                            class: "caution",
                            "Several mods use these. That's fine if they only work in different menus."
                        }
                        ul {
                            class: "frame shrink-0 bg-base-300 rounded-box border border-base-content/20",
                            for (i, key) in shared.iter().enumerate() {
                                SharedKey { key: "{key.share_id()}", shared: (*key).clone(), is_first: i == 0 }
                            }
                        }
                    }
                    if !rest.is_empty() {
                        if !shared.is_empty() {
                            p { class: "text-base-content/60", "All other keys" }
                        }
                        ul {
                            class: "frame shrink-0 bg-base-300 rounded-box border border-base-content/20",
                            for (i, key) in rest.iter().enumerate() {
                                OtherKey { key: "{key.name()}", other: (*key).clone(), is_odd: i % 2 == 1 }
                            }
                        }
                    }
                    if keys.is_some() && shared.is_empty() && rest.is_empty() {
                        p {
                            class: "p-8 text-center text-base-content/60",
                            if all.is_empty() { "None of your mods have keys in their settings yet" } else { "No mod uses that" }
                        }
                    }
                }
                p {
                    class: "text-sm text-base-content/60",
                    "Mods show up here once they've run in the game. Sprout can miss keys that a mod keeps elsewhere."
                }
                div {
                    class: "modal-action mt-0",
                    button { class: "btn", onclick: move |_| on_close.call(()), "Close" }
                }
            }
        }
    }
}

#[component]
fn Combo(parts: Vec<String>) -> Element {
    rsx! {
        span {
            class: "w-40 shrink-0 flex flex-row flex-wrap items-center gap-1",
            for (i, part) in parts.iter().enumerate() {
                if i > 0 {
                    span { "+" }
                }
                kbd { class: "kbd kbd-sm bg-base-100", "{part}" }
            }
        }
    }
}

#[component]
fn SharedKey(shared: ModKey, is_first: bool) -> Element {
    let state = use_context::<AppState>();
    let id = shared.share_id();
    let border = if is_first {
        ""
    } else {
        "border-t border-base-content/10"
    };
    rsx! {
        li {
            class: "flex flex-row items-start gap-3 px-4 py-3 {border}",
            Combo { parts: shared.parts.clone() }
            div {
                class: "flex-1 min-w-0 flex flex-col gap-2",
                for u in &shared.uses {
                    div {
                        p {
                            class: "text-base-content",
                            "{u.mod_name}"
                            span { class: "ml-2 text-base-content/60", "{u.label}" }
                        }
                        if let Some(description) = &u.description {
                            p { class: "text-xs text-base-content/50", "{description}" }
                        }
                    }
                }
            }
            button {
                class: "btn btn-xs btn-quiet",
                title: "This is fine. Show it with the other keys, unless another mod starts to use it.",
                "aria-label": "Ignore that several mods use {shared.name()}",
                onclick: move |_| {
                    let id = id.clone();
                    state.update_settings(|settings| {
                        if !settings.ignored_keys.contains(&id) {
                            settings.ignored_keys.push(id);
                        }
                    });
                },
                "Ignore"
            }
        }
    }
}

#[component]
fn OtherKey(other: ModKey, is_odd: bool) -> Element {
    let state = use_context::<AppState>();
    let id = other.share_id();
    let stripe = if is_odd { "bg-base-200" } else { "" };
    rsx! {
        li {
            class: "flex flex-row items-start gap-3 px-4 py-2 {stripe}",
            Combo { parts: other.parts.clone() }
            div {
                class: "flex-1 min-w-0",
                for u in &other.uses {
                    p {
                        class: "text-base-content",
                        title: u.description.clone(),
                        "{u.mod_name}"
                        span { class: "ml-2 text-base-content/60", "{u.label}" }
                    }
                }
            }
            if other.is_shared() {
                button {
                    class: "btn btn-xs btn-quiet",
                    "aria-label": "Stop ignoring that several mods use {other.name()}",
                    onclick: move |_| {
                        state.update_settings(|settings| settings.ignored_keys.retain(|key| *key != id));
                    },
                    "Stop Ignoring"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_for_keys_before_mods() {
        let key = |parts: &[&str]| ModKey {
            parts: parts.iter().map(|part| part.to_string()).collect(),
            uses: vec![],
        };
        let keys = [key(&["Up"]), key(&["Page Up"]), key(&["Left Shift", "B"])];
        let search = |wanted| {
            let found = search_keys(&keys, wanted).into_iter();
            found.map(ModKey::name).collect::<Vec<_>>()
        };
        assert_eq!(search("").len(), 3);
        assert_eq!(search(" up "), ["Up"]);
        assert_eq!(search("page"), ["Page Up"]);
        assert_eq!(search("b"), ["Left Shift + B"]);
        assert_eq!(search("shift + b"), ["Left Shift + B"]);
        assert!(search("p").is_empty());
        assert!(search("numpad").is_empty());
    }
}
