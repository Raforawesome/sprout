use crate::{AppState, components::TitleHeader, launch_config, views::DownloadWindow};
use dioxus::{desktop::window, prelude::*};
use rfd::AsyncFileDialog;
use sprout_core::{ModId, ModLibrary, Result, Scan, Update, Updates, updates};
use std::collections::HashSet;

/// The mods on screen and what's happening to them.
#[derive(Clone, Copy, PartialEq)]
struct ModList {
    scan: Signal<Scan>,
    selected: Signal<HashSet<ModId>>,
    busy: Signal<bool>,
    /// `None` until the user checks for updates.
    updates: Signal<Option<Updates>>,
    checking: Signal<bool>,
}

impl ModList {
    fn toggle(mut self, id: &ModId) {
        let mut selected = self.selected.write();
        if !selected.remove(id) {
            selected.insert(id.clone());
        }
    }

    /// The selected mods, in the order they're listed.
    fn selected_ids(&self) -> Vec<ModId> {
        let selected = self.selected.read();
        let scan = self.scan.read();
        let ids = scan.mods.iter().map(|m| &m.id);
        ids.filter(|id| selected.contains(*id)).cloned().collect()
    }

    fn rescan(mut self, state: AppState) {
        let Some(library) = state.library() else {
            return;
        };
        match library.scan() {
            Ok(scan) => {
                self.selected
                    .write()
                    .retain(|id| scan.mods.iter().any(|m| m.id == *id));
                self.scan.set(scan);
            }
            Err(e) => state.report([e.to_string()]),
        }
    }

    /// Runs file operations off the UI thread, then shows what changed.
    async fn run(
        mut self,
        state: AppState,
        work: impl FnOnce(&ModLibrary) -> Vec<Result<()>> + Send + 'static,
    ) {
        let Some(library) = state.library() else {
            return;
        };
        self.busy.set(true);
        match tokio::task::spawn_blocking(move || work(&library)).await {
            Ok(results) => {
                state.report(
                    results
                        .into_iter()
                        .filter_map(|r| Some(r.err()?.to_string())),
                );
            }
            Err(e) => state.report([e.to_string()]),
        }
        self.rescan(state);
        self.busy.set(false);
    }

    async fn check_for_updates(mut self, state: AppState) {
        self.checking.set(true);
        // Mods may have been updated by hand since the last scan.
        self.rescan(state);
        let scan = self.scan.cloned();
        match updates::check(&scan).await {
            Ok(updates) => self.updates.set(Some(updates)),
            Err(e) => state.report([e.to_string()]),
        }
        self.checking.set(false);
    }

    /// Like [`Self::run`], for each selected mod. One failing doesn't stop
    /// the others.
    async fn run_for_selected(
        self,
        state: AppState,
        work: impl Fn(&ModLibrary, &ModId) -> Result<()> + Send + 'static,
    ) {
        let ids = self.selected_ids();
        self.run(state, move |library| {
            ids.iter().map(|id| work(library, id)).collect()
        })
        .await;
    }
}

#[component]
pub fn ModScreen() -> Element {
    let state = use_context::<AppState>();
    let list = ModList {
        scan: use_signal(Scan::default),
        selected: use_signal(HashSet::new),
        busy: use_signal(|| false),
        updates: use_signal(|| None),
        checking: use_signal(|| false),
    };
    use_hook(|| list.rescan(state));

    rsx! {
        TitleHeader { sub_title: "Mod List" }
        div {
            class: "overflow-y-auto flex flex-row flex-grow",
            div { // left: mods table
                class: "w-3/4 h-full flex flex-col gap-4 p-5",
                div {
                    class: "flex flex-row flex-wrap justify-between gap-x-4 text-sm text-base-content/60",
                    SmapiVersion { list }
                    UpdateSummary { list }
                }
                ModTable { list }
                Problems { list }
                Unchecked { list }
            }
            Controls { list }
        }
    }
}

#[component]
fn Controls(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let mut confirming_delete = use_signal(|| false);
    let busy = (list.busy)();
    let nothing_to_do = busy || list.selected.read().is_empty();

    let import = move |_| async move {
        let picked = AsyncFileDialog::new()
            .add_filter("zip", &["zip"])
            .pick_file()
            .await;
        let Some(file) = picked else { return };
        list.run(state, move |library| vec![library.import_zip(file.path())])
            .await;
    };
    let export = move |_| async move {
        let ids = list.selected_ids();
        let picked = AsyncFileDialog::new()
            .add_filter("zip", &["zip"])
            .set_file_name("mods.zip")
            .save_file()
            .await;
        let Some(file) = picked else { return };
        list.run(state, move |library| {
            vec![library.export_zip(&ids, file.path())]
        })
        .await;
    };

    rsx! {
        div {
            class: "w-1/4 flex flex-col p-5 gap-4",
            p { class: "text-xs text-base-content opacity-50 font-black", "CONTROLS" }

            div {
                class: "flex flex-col gap-2",
                button {
                    class: "btn btn-primary",
                    disabled: nothing_to_do,
                    onclick: move |_| list.run_for_selected(state, |lib, id| lib.set_enabled(id, true)),
                    "Enable"
                }
                button {
                    class: "btn btn-primary",
                    disabled: nothing_to_do,
                    onclick: move |_| list.run_for_selected(state, |lib, id| lib.set_enabled(id, false)),
                    "Disable"
                }
                button {
                    class: "btn btn-error btn-outline",
                    disabled: nothing_to_do,
                    onclick: move |_| confirming_delete.set(true),
                    "Delete"
                }
            }

            div {
                class: "flex flex-col gap-2",
                button {
                    class: "btn btn-primary",
                    onclick: |_| {
                        window().new_window(VirtualDom::new(DownloadWindow), launch_config());
                    },
                    "Download Mods"
                }
                button {
                    class: "btn btn-primary",
                    disabled: busy || (list.checking)(),
                    onclick: move |_| list.check_for_updates(state),
                    if (list.checking)() {
                        span { class: "loading loading-spinner loading-sm" }
                    }
                    "Check for Updates"
                }
            }

            div {
                class: "flex flex-col gap-2",
                button { class: "btn btn-primary", disabled: busy, onclick: import, "Import Mods" }
                button {
                    class: "btn btn-primary",
                    disabled: nothing_to_do,
                    onclick: export,
                    "Export Mods"
                }
            }

            button {
                class: "btn btn-ghost",
                disabled: busy,
                onclick: |_| {
                    navigator().push("/import");
                },
                "Change Game Folder"
            }
            if busy {
                span { class: "loading loading-spinner self-center" }
            }
        }
        if confirming_delete() {
            ConfirmDelete {
                names: selected_names(list),
                on_cancel: move |()| confirming_delete.set(false),
                on_confirm: move |()| {
                    confirming_delete.set(false);
                    list.run_for_selected(state, ModLibrary::trash)
                },
            }
        }
    }
}

fn selected_names(list: ModList) -> Vec<String> {
    let selected = list.selected.read();
    let scan = list.scan.read();
    let mods = scan.mods.iter().filter(|m| selected.contains(&m.id));
    mods.map(|m| m.manifest.name.clone()).collect()
}

#[component]
fn ConfirmDelete(
    names: Vec<String>,
    on_cancel: EventHandler<()>,
    on_confirm: Callback<(), ()>,
) -> Element {
    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            div {
                class: "modal-box",
                p { class: "font-semibold text-lg", "Move to the trash?" }
                ul {
                    class: "my-4 max-h-60 overflow-y-auto list-disc list-inside",
                    for name in names {
                        li { "{name}" }
                    }
                }
                div {
                    class: "modal-action",
                    button { class: "btn", onclick: move |_| on_cancel.call(()), "Cancel" }
                    button {
                        class: "btn btn-error",
                        onclick: move |_| on_confirm.call(()),
                        "Move to Trash"
                    }
                }
            }
        }
    }
}

#[component]
fn SmapiVersion(list: ModList) -> Element {
    let scan = list.scan.read();
    let updates = list.updates.read();
    let update = scan.smapi.as_ref().and_then(|smapi| {
        let found = updates
            .as_ref()
            .and_then(|updates| updates.for_smapi(smapi));
        found.or(smapi.known_update.as_ref())
    });
    rsx! {
        p {
            if let Some(smapi) = &scan.smapi {
                "Installed SMAPI version: "
                span { class: "font-semibold text-base-content", "{smapi.version}" }
                if let Some(update) = update {
                    " "
                    UpdateLink { update: update.clone() }
                }
            } else {
                span { class: "text-warning", "SMAPI wasn't found in the game folder" }
            }
        }
    }
}

/// Opens the page to get it from in the default browser.
#[component]
fn UpdateLink(update: Update) -> Element {
    rsx! {
        a {
            class: "badge badge-sm badge-info font-semibold whitespace-nowrap hover:underline",
            href: "{update.url}",
            title: "Get version {update.version} from {update.url}",
            // The row behind this selects the mod.
            onclick: |evt| evt.stop_propagation(),
            "{update.version} ↗"
        }
    }
}

#[component]
fn UpdateSummary(list: ModList) -> Element {
    let scan = list.scan.read();
    let updates = list.updates.read();
    let Some(updates) = updates.as_ref() else {
        return rsx! {};
    };
    let mods = scan.mods.iter();
    let count = mods
        .filter(|m| updates.for_mod(&m.manifest).is_some())
        .count();
    let summary = match count {
        0 if updates.unchecked.is_empty() => "All mods are up to date".to_string(),
        0 => "No mod updates found".to_string(),
        1 => "1 mod update available".to_string(),
        _ => format!("{count} mod updates available"),
    };
    rsx! {
        p { role: "status", "{summary}" }
    }
}

/// Mods that may have updates that weren't found.
#[component]
fn Unchecked(list: ModList) -> Element {
    let updates = list.updates.read();
    let unchecked = updates
        .as_ref()
        .map_or(&[][..], |updates| &updates.unchecked);
    if unchecked.is_empty() {
        return rsx! {};
    }
    rsx! {
        details {
            class: "text-sm text-warning",
            summary { "Mods that couldn't be checked for updates: {unchecked.len()}" }
            ul {
                class: "max-h-32 overflow-y-auto break-words",
                for m in unchecked {
                    li { "{m.name}: {m.reason}" }
                }
            }
        }
    }
}

#[component]
fn ModTable(list: ModList) -> Element {
    let scan = list.scan.read();
    let selected = list.selected.read();
    let updates = list.updates.read();

    let rows = scan.mods.iter().enumerate().map(|(i, m)| {
        let id = m.id.clone();
        let min_api = m.manifest.minimum_api_version.as_deref().unwrap_or("None");
        let update = updates.as_ref().and_then(|updates| updates.for_mod(&m.manifest));
        // The installed version, if it's too old for this mod.
        let too_old = scan.smapi.as_ref().filter(|smapi| !smapi.satisfies(min_api));
        let class = if selected.contains(&m.id) {
            // A tint, so that the text colours stay readable on top of it.
            "bg-primary/20"
        } else if i % 2 == 1 {
            "bg-base-200 hover:bg-base-100"
        } else {
            "hover:bg-base-100"
        };
        rsx! {
            tr {
                key: "{m.id:?}",
                class: "{class}",
                onclick: move |_| list.toggle(&id),

                th { class: "w-1 text-xs text-base-content/60", "{i + 1}" }
                td { class: "text-base-content", "{m.manifest.name}" }
                td {
                    class: "font-semibold text-base-content",
                    "{m.manifest.version}"
                    if let Some(update) = update {
                        " "
                        UpdateLink { update: update.clone() }
                    }
                }
                if let Some(smapi) = too_old {
                    td {
                        class: "font-semibold text-error",
                        title: "This mod needs SMAPI {min_api} or newer, and you have {smapi.version}",
                        "{min_api} ⚠"
                    }
                } else {
                    td { class: "font-semibold text-base-content", "{min_api}" }
                }
                if m.is_enabled() {
                    td { span { class: "badge badge-sm badge-success font-semibold", "enabled" } }
                } else {
                    td { span { class: "badge badge-sm badge-outline border-base-content/40 text-base-content/70 font-semibold", "disabled" } }
                }
            }
        }
    });

    rsx! {
        div {
            class: "overflow-auto flex-1 min-h-0 rounded-box border bg-base-300",
            table {
                class: "table",
                thead {
                    tr {
                        class: "sticky top-0 bg-base-300",
                        th {} // line numbers
                        th { "Name" }
                        th { "Version" }
                        th { "Min SMAPI" }
                        th { "Status" }
                    }
                }
                tbody { {rows} }
            }
        }
    }
}

/// Folders that look like mods but can't be loaded.
#[component]
fn Problems(list: ModList) -> Element {
    let scan = list.scan.read();
    if scan.problems.is_empty() {
        return rsx! {};
    }
    rsx! {
        details {
            class: "text-sm text-warning",
            summary { "Mods that couldn't be read: {scan.problems.len()}" }
            ul {
                class: "max-h-32 overflow-y-auto break-words",
                for problem in &scan.problems {
                    li { "{problem.path.display()}: {problem.message}" }
                }
            }
        }
    }
}
