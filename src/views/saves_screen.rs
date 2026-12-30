use crate::{
    AppState,
    util::{ago, counted, open_file},
    views::{farm_view::FarmView, mod_screen::Icon},
};
use dioxus::{document::eval, prelude::*};
use sprout_core::{Backup, Details, Result, Save, Saves};

/// What the user is being asked.
#[derive(Clone, PartialEq)]
pub enum Asking {
    Restore(Save, Backup),
    Delete(Save, Backup),
}

/// The farms on screen and what's happening to them.
#[derive(Clone, Copy, PartialEq)]
pub struct Farms {
    /// `None` until they've been read.
    pub saves: Signal<Option<Vec<Save>>>,
    asking: Signal<Option<Asking>>,
}

impl Farms {
    pub fn open(state: AppState) -> Option<Saves> {
        Saves::open_default(&state.data())
            .map_err(|e| state.report([e.to_string()]))
            .ok()
    }

    async fn refresh(mut self, state: AppState) {
        let Some(saves) = Self::open(state) else {
            return;
        };
        match tokio::task::spawn_blocking(move || saves.list()).await {
            Ok(Ok(found)) => self.saves.set(Some(found)),
            Ok(Err(e)) => state.report([e.to_string()]),
            Err(e) => state.report([e.to_string()]),
        }
    }

    /// Runs file operations off the UI thread, then shows what changed.
    fn run(self, state: AppState, work: impl FnOnce(&Saves) -> Vec<Result<()>> + Send + 'static) {
        let Some(saves) = Self::open(state) else {
            return;
        };
        spawn(async move {
            state.begin_work();
            match tokio::task::spawn_blocking(move || work(&saves)).await {
                Ok(results) => {
                    let errors = results.into_iter().filter_map(Result::err);
                    state.report(errors.map(|e| e.to_string()));
                }
                Err(e) => state.report([e.to_string()]),
            }
            self.refresh(state).await;
            state.end_work();
        });
    }

    pub fn back_up(self, state: AppState, ids: Vec<String>) {
        self.run(state, move |saves| {
            ids.iter().map(|id| saves.back_up(id)).collect()
        });
    }
}

/// The user probably comes back from the game with a newer save.
const WINDOW_FOCUS: &str = r#"
    window.removeEventListener("focus", window.savesFocus);
    window.savesFocus = () => dioxus.send(true);
    window.addEventListener("focus", window.savesFocus);
    await new Promise(() => {});
"#;

/// Shows the user's farms, with their backups.
#[component]
pub fn SavesScreen() -> Element {
    let state = use_context::<AppState>();
    let farms = Farms {
        saves: use_signal(|| None),
        asking: use_signal(|| None),
    };
    // The farm that the user is looking at.
    let mut open = use_signal(|| None::<String>);
    use_future(move || async move {
        farms.refresh(state).await;
        let mut focus = eval(WINDOW_FOCUS);
        while focus.recv::<bool>().await.is_ok() {
            farms.refresh(state).await;
        }
    });

    let saves = farms.saves.read();
    let Some(saves) = saves.as_ref() else {
        return rsx! {
            div { class: "flex-1" }
        };
    };
    let shown = saves
        .iter()
        .find(|save| open.read().as_ref() == Some(&save.id));
    if let Some(save) = shown {
        return rsx! {
            FarmView { key: "{save.id}", farms, save: save.clone(), on_close: move |()| open.set(None) }
            Question { farms }
        };
    }
    let busy = state.is_busy();
    let existing = saves.iter().filter(|save| save.exists);
    let existing: Vec<String> = existing.map(|save| save.id.clone()).collect();

    rsx! {
        div {
            class: "flex flex-row items-center gap-2",
            button {
                class: "btn btn-sm h-9 btn-tint tint-primary",
                disabled: busy || existing.is_empty(),
                onclick: move |_| farms.back_up(state, existing.clone()),
                Icon { name: "archive" }
                "Back Up All"
            }
            button {
                class: "btn btn-sm h-9 btn-quiet",
                disabled: !Farms::open(state).is_some_and(|saves| saves.folder().is_dir()),
                onclick: move |_| {
                    if let Some(saves) = Farms::open(state)
                        && let Err(e) = open_file(saves.folder())
                    {
                        state.report([format!("Couldn't open {}: {e}", saves.folder().display())]);
                    }
                },
                Icon { name: "folder_open" }
                "Open Folder"
            }
            if busy {
                span { class: "loading loading-spinner loading-sm text-base-content/60" }
            }
        }
        div {
            class: "frame flex-1 min-h-0 overflow-y-auto bg-base-300 rounded-box border border-base-content/20",
            if saves.is_empty() {
                p {
                    class: "p-8 text-center text-base-content/60",
                    "No saves yet. A farm shows up here after its first night in the game."
                }
            }
            for (i, save) in saves.iter().enumerate() {
                Farm { key: "{save.id}", farms, save: save.clone(), is_odd: i % 2 == 1, on_open: move |id| open.set(Some(id)) }
            }
        }
        Question { farms }
    }
}

pub fn name(save: &Save) -> String {
    match &save.details {
        Some(details) => format!("{} Farm", details.farm),
        None => save.id.clone(),
    }
}

fn date(details: Option<&Details>) -> String {
    details.map_or("Unknown date".to_string(), |details| details.date.clone())
}

pub fn summary(details: &Details) -> String {
    let hours = details.played.as_secs() / 3600;
    let played = match hours {
        0 => "under an hour played".to_string(),
        _ => format!("{} played", counted(hours, "hour")),
    };
    let money = with_commas(details.money);
    format!(
        "{} · {} · {money}g · {played}",
        details.farmer, details.date
    )
}

pub fn with_commas(number: u64) -> String {
    let digits = number.to_string();
    let mut result = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result
}

/// When a save was last played, if it says so.
fn played(save: &Save) -> Option<String> {
    let saved = save.details.as_ref()?.saved?;
    Some(format!("played {}", ago(saved)))
}

#[component]
fn Farm(farms: Farms, save: Save, is_odd: bool, on_open: EventHandler<String>) -> Element {
    let state = use_context::<AppState>();
    let busy = state.is_busy();
    let count = save.backups.len() as u64;
    let id = save.id.clone();

    rsx! {
        section {
            class: "px-5 py-3 border-b border-base-content/10",
            class: if is_odd { "bg-base-200" },
            div {
                class: "flex flex-row items-center gap-4",
                button {
                    class: "group flex-1 min-w-0 text-left cursor-pointer",
                    title: "Show more about this farm",
                    onclick: {
                        let id = save.id.clone();
                        move |_| on_open.call(id.clone())
                    },
                    h2 {
                        class: "flex flex-row items-center gap-1 text-lg font-medium text-base-content group-hover:text-primary",
                        span { class: "truncate", "{name(&save)}" }
                        Icon { name: "chevron_right" }
                    }
                    p {
                        class: "text-sm text-base-content/60 truncate",
                        if let Some(details) = &save.details {
                            {summary(details)}
                        } else {
                            "Sprout can't read the details of this save"
                        }
                    }
                }
                if !save.exists {
                    span { class: "text-sm caution whitespace-nowrap", "No longer in the game" }
                } else {
                    if let Some(played) = played(&save) {
                        span {
                            class: "text-sm text-base-content/60 whitespace-nowrap first-letter:uppercase inline-block",
                            "{played}"
                        }
                    }
                    button {
                        class: "btn btn-sm h-9 btn-tint tint-primary",
                        disabled: busy,
                        onclick: move |_| farms.back_up(state, vec![id.clone()]),
                        "Back Up"
                    }
                }
            }
            if let Some(newest) = save.backups.first() {
                details {
                    class: "mt-1 text-sm",
                    summary {
                        class: "w-fit cursor-pointer text-base-content/60 hover:text-base-content",
                        if count == 1 {
                            "1 backup, {ago(newest.created)}"
                        } else {
                            "{count} backups, newest {ago(newest.created)}"
                        }
                    }
                    ul {
                        class: "ml-4 mt-1",
                        for backup in save.backups.clone() {
                            BackupRow {
                                key: "{backup.created:?}{backup.is_automatic}",
                                farms,
                                save: save.clone(),
                                backup,
                            }
                        }
                    }
                }
            } else {
                p { class: "mt-1 text-sm text-base-content/60", "No backups" }
            }
        }
    }
}

#[component]
pub fn BackupRow(farms: Farms, save: Save, backup: Backup) -> Element {
    let state = use_context::<AppState>();
    let mut asking = farms.asking;
    let busy = state.is_busy();
    let when = ago(backup.created);
    let label = format!("{}, {when}", date(backup.details.as_ref()));

    rsx! {
        li {
            class: "flex flex-row items-center gap-3 py-1.5 border-t border-base-content/10",
            span { class: "w-40 text-base-content", "{date(backup.details.as_ref())}" }
            span {
                class: "flex-1 text-base-content/60",
                "{when}"
                if backup.is_automatic {
                    " · Before a restore"
                }
            }
            button {
                class: "btn btn-xs btn-tint tint-primary",
                "aria-label": "Restore {label}",
                disabled: busy,
                onclick: {
                    let (save, backup) = (save.clone(), backup.clone());
                    move |_| asking.set(Some(Asking::Restore(save.clone(), backup.clone())))
                },
                "Restore"
            }
            button {
                class: "btn btn-ghost btn-xs btn-square",
                title: "Delete this backup",
                "aria-label": "Delete {label}",
                disabled: busy,
                onclick: move |_| asking.set(Some(Asking::Delete(save.clone(), backup.clone()))),
                Icon { name: "delete" }
            }
        }
    }
}

/// Asks before restoring or deleting a backup.
#[component]
fn Question(farms: Farms) -> Element {
    let state = use_context::<AppState>();
    let mut asking = farms.asking;

    let content = match asking() {
        None => return rsx! {},
        Some(Asking::Restore(save, backup)) => {
            let now = match played(&save) {
                _ if !save.exists => "Not in the game".to_string(),
                Some(played) => format!("{} · {played}", date(save.details.as_ref())),
                None => date(save.details.as_ref()),
            };
            let then = date(backup.details.as_ref());
            rsx! {
                p { class: "font-semibold text-lg break-words", "Restore {name(&save)}?" }
                dl {
                    class: "grid grid-cols-[auto_1fr] gap-x-6 gap-y-1 text-sm",
                    dt { class: "text-base-content/60", "Now" }
                    dd { "{now}" }
                    dt { class: "text-base-content/60", "Goes back to" }
                    dd { class: "caution", "{then} · backed up {ago(backup.created)}" }
                }
                if save.exists {
                    p {
                        class: "text-sm text-base-content/70",
                        "Sprout backs up the farm as it is now first, so you can undo this."
                    }
                }
                div {
                    class: "modal-action mt-1",
                    button { class: "btn", onclick: move |_| asking.set(None), "Cancel" }
                    button {
                        class: "btn btn-primary",
                        onclick: move |_| {
                            asking.set(None);
                            let backup = backup.clone();
                            farms.run(state, move |saves| vec![saves.restore(&backup)]);
                        },
                        "Restore"
                    }
                }
            }
        }
        Some(Asking::Delete(save, backup)) => rsx! {
            p { class: "font-semibold text-lg break-words", "Delete this backup of {name(&save)}?" }
            p {
                class: "text-sm",
                "{date(backup.details.as_ref())} · backed up {ago(backup.created)}. It goes to the trash, and the farm itself stays as it is."
            }
            div {
                class: "modal-action mt-1",
                button { class: "btn", onclick: move |_| asking.set(None), "Cancel" }
                button {
                    class: "btn btn-error",
                    onclick: move |_| {
                        asking.set(None);
                        let backup = backup.clone();
                        farms.run(state, move |saves| vec![saves.trash_backup(&backup)]);
                    },
                    "Delete"
                }
            }
        },
    };
    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            div { class: "modal-box flex flex-col gap-3", {content} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn sums_up_a_farm() {
        let mut details = Details {
            farm: "Willow".into(),
            farmer: "Robin".into(),
            date: "Spring 9, Year 2".into(),
            money: 1_234_567,
            played: Duration::from_secs(59 * 3600),
            saved: None,
        };
        assert_eq!(
            summary(&details),
            "Robin · Spring 9, Year 2 · 1,234,567g · 59 hours played"
        );
        (details.money, details.played) = (500, Duration::from_secs(60));
        assert_eq!(
            summary(&details),
            "Robin · Spring 9, Year 2 · 500g · under an hour played"
        );
    }
}
