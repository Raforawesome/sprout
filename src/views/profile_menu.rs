use crate::AppState;
use dioxus::prelude::*;
use sprout_core::{DataDir, ModLibrary, Profiles, Result};

type Change = Box<dyn FnOnce(&DataDir, &ModLibrary) -> Result<Profiles> + Send>;

/// What the user is being asked.
#[derive(Clone, PartialEq)]
enum Asking {
    NewName,
    Rename(String),
    Delete(String),
}

/// Shows the active profile, and a menu to switch to another or change them.
#[component]
pub fn ProfileMenu(on_switch: EventHandler<()>) -> Element {
    let state = use_context::<AppState>();
    let mut profiles = use_signal(|| match Profiles::load(&state.data()) {
        Ok(profiles) => Some(profiles),
        Err(e) => {
            state.report([e.to_string()]);
            None
        }
    });
    let mut is_open = use_signal(|| false);
    let mut asking = use_signal(|| None::<Asking>);
    let mut ask = move |question| {
        is_open.set(false);
        asking.set(Some(question));
    };

    // Runs file operations off the UI thread.
    let change = move |work: Change| {
        let Some(library) = state.library() else {
            return;
        };
        is_open.set(false);
        asking.set(None);
        spawn(async move {
            state.begin_work();
            let data = state.data();
            match tokio::task::spawn_blocking(move || work(&data, &library)).await {
                Ok(Ok(changed)) => profiles.set(Some(changed)),
                Ok(Err(e)) => state.report([e.to_string()]),
                Err(e) => state.report([e.to_string()]),
            }
            on_switch.call(());
            state.end_work();
        });
    };
    let change = use_callback(change);

    let shown = profiles.read();
    let Some(shown) = shown.as_ref() else {
        return rsx! {};
    };
    let active = shown.active().to_string();
    let names: Vec<String> = shown.names().map(str::to_string).collect();

    rsx! {
        div {
            class: "relative",
            onkeydown: move |evt| {
                if evt.key() == Key::Escape && is_open() {
                    is_open.set(false);
                }
            },
            button {
                class: "btn btn-sm h-9 btn-quiet max-w-56 flex-nowrap",
                title: "Each profile has its own set of enabled mods",
                "aria-haspopup": "menu",
                "aria-expanded": is_open(),
                disabled: state.is_busy(),
                onclick: move |_| is_open.toggle(),
                span { class: "font-normal text-base-content/60", "Profile" }
                span { class: "truncate", "{active}" }
                span { class: "material-symbols-outlined button-icon", "aria-hidden": true, "expand_more" }
            }
            if is_open() && !state.is_busy() {
                // Closes the menu on a click anywhere else.
                div { class: "fixed inset-0 z-10", onclick: move |_| is_open.set(false) }
                div {
                    class: "absolute left-0 top-full mt-1 z-20 w-64 p-1 rounded-box border border-base-content/20 bg-base-100 shadow-lg text-sm",
                    role: "menu",
                    div {
                        class: "max-h-60 overflow-y-auto",
                        for name in names.clone() {
                            Row {
                                key: "{name}",
                                name: name.clone(),
                                is_active: name == active,
                                on_pick: {
                                    let name = name.clone();
                                    move |()| {
                                        let name = name.clone();
                                        change.call(Box::new(move |data, library| {
                                            Profiles::switch(data, library, &name)
                                        }));
                                    }
                                },
                                on_delete: move |()| ask(Asking::Delete(name.clone())),
                            }
                        }
                    }
                    div { class: "h-px my-1 bg-base-content/20" }
                    button {
                        class: "menu-row",
                        role: "menuitem",
                        onclick: move |_| ask(Asking::NewName),
                        "New Profile…"
                    }
                    button {
                        class: "menu-row",
                        role: "menuitem",
                        onclick: {
                            let active = active.clone();
                            move |_| ask(Asking::Rename(active.clone()))
                        },
                        span { class: "truncate", "Rename “{active}”…" }
                    }
                }
            }
        }
        match asking() {
            None => rsx! {},
            Some(Asking::NewName) => rsx! {
                AskName {
                    title: "New profile",
                    note: "It starts with the mods that are enabled now. After that, each profile keeps its own.",
                    action: "Create",
                    initial: "",
                    taken: names,
                    on_cancel: move |()| asking.set(None),
                    on_done: move |name: String| {
                        change.call(Box::new(move |data, library| Profiles::create(data, library, &name)));
                    },
                }
            },
            Some(Asking::Rename(from)) => rsx! {
                AskName {
                    title: "Rename profile",
                    note: "",
                    action: "Rename",
                    initial: from.clone(),
                    taken: names.into_iter().filter(|name| *name != from).collect::<Vec<_>>(),
                    on_cancel: move |()| asking.set(None),
                    on_done: move |name: String| {
                        let from = from.clone();
                        change.call(Box::new(move |data, _| Profiles::rename(data, &from, &name)));
                    },
                }
            },
            Some(Asking::Delete(name)) => rsx! {
                div {
                    class: "modal modal-open",
                    role: "dialog",
                    div {
                        class: "modal-box",
                        p { class: "font-semibold text-lg break-words", "Delete the profile “{name}”?" }
                        p { class: "my-4", "Its mods stay installed." }
                        div {
                            class: "modal-action",
                            button { class: "btn", onclick: move |_| asking.set(None), "Cancel" }
                            button {
                                class: "btn btn-error",
                                onclick: move |_| {
                                    let name = name.clone();
                                    change.call(Box::new(move |data, _| Profiles::delete(data, &name)));
                                },
                                "Delete"
                            }
                        }
                    }
                }
            },
        }
    }
}

#[component]
fn Row(
    name: String,
    is_active: bool,
    on_pick: EventHandler<()>,
    on_delete: EventHandler<()>,
) -> Element {
    rsx! {
        div {
            class: "flex flex-row items-center",
            button {
                class: "menu-row",
                role: "menuitemradio",
                "aria-checked": is_active,
                onclick: move |_| on_pick.call(()),
                span {
                    class: "material-symbols-outlined button-icon",
                    class: if !is_active { "invisible" },
                    "aria-hidden": true,
                    "check"
                }
                span { class: "truncate", "{name}" }
            }
            // Another one has to be active first.
            if !is_active {
                button {
                    class: "btn btn-ghost btn-xs btn-square",
                    title: "Delete {name}",
                    "aria-label": "Delete {name}",
                    onclick: move |_| on_delete.call(()),
                    span { class: "material-symbols-outlined button-icon", "aria-hidden": true, "delete" }
                }
            }
        }
    }
}

#[component]
fn AskName(
    title: &'static str,
    note: &'static str,
    action: &'static str,
    initial: String,
    taken: Vec<String>,
    on_cancel: EventHandler<()>,
    on_done: EventHandler<String>,
) -> Element {
    let mut name = use_signal(|| initial);
    let trimmed = name.read().trim().to_string();
    let is_taken = taken
        .iter()
        .any(|other| other.to_lowercase() == trimmed.to_lowercase());
    let can_finish = !trimmed.is_empty() && !is_taken;

    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            onkeydown: move |evt| {
                if evt.key() == Key::Escape {
                    on_cancel.call(());
                }
            },
            form {
                class: "modal-box flex flex-col gap-3",
                onsubmit: move |evt| {
                    evt.prevent_default();
                    if can_finish {
                        on_done.call(trimmed.clone());
                    }
                },
                p { class: "font-semibold text-lg", "{title}" }
                if !note.is_empty() {
                    p { class: "text-sm text-base-content/70", "{note}" }
                }
                input {
                    class: "input w-full",
                    "aria-label": "Name",
                    placeholder: "Name",
                    maxlength: 40,
                    value: "{name}",
                    oninput: move |evt| name.set(evt.value()),
                    onmounted: move |evt| async move {
                        let _ = evt.set_focus(true).await;
                    },
                }
                p {
                    class: "text-sm caution",
                    class: if !is_taken { "invisible" },
                    "There's already a profile with that name"
                }
                div {
                    class: "modal-action mt-0",
                    button { class: "btn", r#type: "button", onclick: move |_| on_cancel.call(()), "Cancel" }
                    button { class: "btn btn-primary", r#type: "submit", disabled: !can_finish, "{action}" }
                }
            }
        }
    }
}
