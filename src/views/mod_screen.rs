use crate::{AppState, components::TitleHeader, launch_config, links, views::DownloadWindow};
use dioxus::{desktop::window, prelude::*};
use rfd::AsyncFileDialog;
use sprout_core::{
    Error, GameDir, Installer, ModId, ModLibrary, Result, Scan, Update, Updates,
    nexus::{ApiKey, Download, DownloadLink, Nexus},
    updates,
};
use std::{collections::HashSet, time::Duration};

/// The mods on screen and what's happening to them.
#[derive(Clone, Copy, PartialEq)]
struct ModList {
    scan: Signal<Scan>,
    selected: Signal<HashSet<ModId>>,
    /// `None` until the user checks for updates.
    updates: Signal<Option<Updates>>,
    checking: Signal<bool>,
    installing_smapi: Signal<bool>,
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
    async fn run<T: Send + 'static>(
        self,
        state: AppState,
        work: impl FnOnce(&ModLibrary) -> Vec<Result<T>> + Send + 'static,
    ) -> Vec<T> {
        let Some(library) = state.library() else {
            return vec![];
        };
        let mut done = vec![];
        state.begin_work();
        match tokio::task::spawn_blocking(move || work(&library)).await {
            Ok(results) => {
                let mut errors = vec![];
                for result in results {
                    match result {
                        Ok(value) => done.push(value),
                        Err(e) => errors.push(e.to_string()),
                    }
                }
                state.report(errors);
            }
            Err(e) => state.report([e.to_string()]),
        }
        self.rescan(state);
        state.end_work();
        done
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

    /// Installs the newest version, or replaces an older one with it.
    async fn install_smapi(mut self, state: AppState) {
        let (Some(game), Some(library)) = (state.game(), state.library()) else {
            return;
        };
        self.installing_smapi.set(true);
        // Also during the download, so that the game isn't started meanwhile.
        state.begin_work();
        if let Err(e) = install_smapi(game, library).await {
            state.report([e.to_string()]);
        }
        self.rescan(state);
        state.end_work();
        self.installing_smapi.set(false);
    }

    /// Selected mods stay selected.
    async fn set_enabled(mut self, state: AppState, ids: Vec<ModId>, enabled: bool) {
        let selected = self.selected.peek().clone();
        let moved = self
            .run(state, move |library| {
                let ids = ids.into_iter();
                ids.map(|id| Ok((library.set_enabled(&id, enabled)?, id)))
                    .collect()
            })
            .await;
        let moved = moved.into_iter().filter(|(_, old)| selected.contains(old));
        self.selected.write().extend(moved.map(|(new, _)| new));
    }

    /// Downloads and installs a mod from Nexus Mods, and leaves it selected.
    async fn install_link(mut self, state: AppState, link: &str) {
        state.set_downloading(true);
        let download = download(state, link).await;
        state.set_downloading(false);
        let download = match download {
            Ok(download) => download,
            Err(e) => return state.report([e.to_string()]),
        };

        let ids = |list: Self| -> HashSet<ModId> {
            let scan = list.scan.peek();
            scan.mods.iter().map(|m| m.id.clone()).collect()
        };
        let before = ids(self);
        self.run(state, move |library| {
            vec![library.import_zip(download.path())]
        })
        .await;
        let installed: HashSet<_> = ids(self).difference(&before).cloned().collect();
        if !installed.is_empty() {
            self.selected.set(installed);
        }
    }
}

async fn download(state: AppState, link: &str) -> Result<Download> {
    let link = DownloadLink::parse(link)?;
    let key = ApiKey::load(&state.data())?.ok_or(Error::NexusKeyMissing)?;
    Nexus::new(key)?.download(&link).await
}

async fn install_smapi(game: GameDir, library: ModLibrary) -> Result<()> {
    let installer = Installer::download(&game).await?;
    let work = move || installer.run(&game, &library);
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or_else(|e| Err(Error::SmapiInstall(e.to_string())))
}

#[component]
pub fn ModScreen() -> Element {
    let state = use_context::<AppState>();
    let list = ModList {
        scan: use_signal(Scan::default),
        selected: use_signal(HashSet::new),
        updates: use_signal(|| None),
        checking: use_signal(|| false),
        installing_smapi: use_signal(|| false),
    };
    use_hook(|| list.rescan(state));
    use_future(move || async move {
        loop {
            list.install_link(state, &links::next().await).await;
        }
    });

    rsx! {
        TitleHeader { sub_title: "Mod List" }
        div {
            class: "flex-1 min-h-0 flex flex-col gap-3 px-5 pt-1 pb-4",
            Toolbar { list }
            ModTable { list }
            Problems { list }
            Unchecked { list }
        }
        div {
            class: "flex flex-row items-center gap-5 plank px-5 py-3 bg-base-300 border-t border-base-content/20",
            div { class: "flex-1 min-w-0", Selection { list } }
            SmapiVersion { list }
            PlayButton {}
        }
    }
}

/// Ways to get mods and updates.
#[component]
fn Toolbar(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let busy = state.is_busy();
    let downloading = state.is_downloading();
    let checking = (list.checking)();

    let import = move |_| async move {
        let picked = AsyncFileDialog::new()
            .add_filter("zip", &["zip"])
            .pick_file()
            .await;
        let Some(file) = picked else { return };
        list.run(state, move |library| vec![library.import_zip(file.path())])
            .await;
    };

    rsx! {
        div {
            class: "flex flex-row items-center gap-2",
            button {
                class: "btn btn-sm h-9 btn-quiet",
                onclick: |_| {
                    window().new_window(VirtualDom::new(DownloadWindow), launch_config());
                },
                Icon { name: "search" }
                "Download Mods"
            }
            button {
                class: "btn btn-sm h-9 btn-quiet",
                disabled: busy || checking,
                onclick: move |_| list.check_for_updates(state),
                if checking {
                    span { class: "loading loading-spinner loading-xs" }
                } else {
                    Icon { name: "refresh" }
                }
                "Check for Updates"
            }
            button {
                class: "btn btn-sm h-9 btn-tint tint-primary",
                disabled: busy,
                onclick: import,
                Icon { name: "place_item" }
                "Import"
            }
            if busy || downloading {
                span { class: "loading loading-spinner loading-sm text-base-content/60" }
            }
            if downloading {
                p {
                    class: "text-sm text-base-content/60 whitespace-nowrap",
                    role: "status",
                    "Downloading from Nexus Mods"
                }
            }
            div {
                class: "flex-1 text-right text-sm text-base-content/60",
                UpdateSummary { list }
            }
        }
    }
}

/// What can be done with the selected mods.
#[component]
fn Selection(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let mut confirming_delete = use_signal(|| false);
    let busy = state.is_busy();
    let count = list.selected.read().len();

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

    if count == 0 {
        return rsx! {
            p { class: "text-sm text-base-content/60", "Select mods to change several at once" }
        };
    }
    let separator = rsx! {
        span { class: "w-px h-3 bg-base-content/20" }
    };
    rsx! {
        div {
            class: "flex flex-row items-center gap-2",
            p { class: "mr-1 text-sm text-base-content/60 whitespace-nowrap", "{count} selected" }
            button {
                class: "btn btn-sm h-9 btn-tint tint-success",
                disabled: busy,
                onclick: move |_| list.set_enabled(state, list.selected_ids(), true),
                "Enable"
            }
            button {
                class: "btn btn-sm h-9 btn-tint tint-error",
                disabled: busy,
                onclick: move |_| list.set_enabled(state, list.selected_ids(), false),
                "Disable"
            }
            {separator.clone()}
            button {
                class: "btn btn-sm h-9 btn-tint tint-primary",
                disabled: busy,
                onclick: export,
                "Export"
            }
            {separator}
            button {
                class: "btn btn-sm h-9 btn-tint tint-error",
                disabled: busy,
                onclick: move |_| confirming_delete.set(true),
                Icon { name: "delete" }
                "Delete"
            }
        }
        if confirming_delete() {
            ConfirmDelete {
                names: selected_names(list),
                on_cancel: move |()| confirming_delete.set(false),
                on_confirm: move |()| async move {
                    confirming_delete.set(false);
                    let ids = list.selected_ids();
                    list.run(state, move |library| {
                        ids.iter().map(|id| library.trash(id)).collect()
                    })
                    .await;
                },
            }
        }
    }
}

#[component]
fn PlayButton() -> Element {
    let state = use_context::<AppState>();
    let mut starting = use_signal(|| false);

    let play = move |_| async move {
        let Some(game) = state.game() else { return };
        starting.set(true);
        let result = tokio::task::spawn_blocking(move || game.launch()).await;
        match result {
            // The game takes a while to appear, so this invites a second click.
            Ok(Ok(())) => tokio::time::sleep(Duration::from_secs(5)).await,
            Ok(Err(e)) => state.report([e.to_string()]),
            Err(e) => state.report([e.to_string()]),
        }
        starting.set(false);
    };

    rsx! {
        button {
            class: "btn btn-primary h-11 min-w-32 text-lg",
            // Moving mods while SMAPI loads them would break them.
            disabled: starting() || state.is_busy(),
            onclick: play,
            if starting() {
                span { class: "loading loading-spinner loading-sm" }
                "Starting"
            } else {
                Icon { name: "play_arrow" }
                "Play"
            }
        }
    }
}

#[component]
fn Icon(name: &'static str) -> Element {
    rsx! {
        span { class: "material-symbols-outlined button-icon", "aria-hidden": true, "{name}" }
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
    let state = use_context::<AppState>();
    if (list.installing_smapi)() {
        return rsx! {
            div {
                class: "flex flex-row items-center gap-2 text-sm text-base-content/60 whitespace-nowrap",
                role: "status",
                span { class: "loading loading-spinner loading-sm" }
                "Installing SMAPI"
            }
        };
    }
    let scan = list.scan.read();
    let updates = list.updates.read();
    let update = scan.smapi.as_ref().and_then(|smapi| {
        let found = updates
            .as_ref()
            .and_then(|updates| updates.for_smapi(smapi));
        found.or(smapi.known_update.as_ref())
    });
    rsx! {
        div {
            class: "flex flex-row items-center gap-3 text-sm text-base-content/60 whitespace-nowrap",
            if let Some(smapi) = &scan.smapi {
                p {
                    "SMAPI "
                    span { class: "font-semibold text-base-content", "{smapi.version}" }
                }
                // The installer only gets finished versions.
                if let Some(update) = update.filter(|update| update.version.contains('-')) {
                    UpdateLink { update: update.clone() }
                } else if let Some(update) = update {
                    button {
                        class: "btn btn-sm h-9 btn-tint tint-primary",
                        title: "Replace SMAPI {smapi.version} with {update.version}",
                        disabled: state.is_busy(),
                        onclick: move |_| list.install_smapi(state),
                        "Update SMAPI"
                    }
                }
            } else {
                p { class: "text-warning", "SMAPI not found" }
                button {
                    class: "btn btn-sm h-9 btn-tint tint-primary",
                    title: "Mods need SMAPI to work",
                    disabled: state.is_busy(),
                    onclick: move |_| list.install_smapi(state),
                    "Install SMAPI"
                }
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
    let state = use_context::<AppState>();
    let busy = state.is_busy();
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
            "row-selected"
        } else if i % 2 == 1 {
            "bg-base-200 hover:bg-base-100"
        } else {
            "hover:bg-base-100"
        };
        rsx! {
            tr {
                key: "{m.id:?}",
                class: "{class}",
                "aria-selected": selected.contains(&m.id),
                onclick: move |_| list.toggle(&id),

                th { class: "w-1 text-xs text-base-content/60", "{i + 1}" }
                td {
                    class: if m.is_enabled() { "text-base-content" } else { "text-base-content/70" },
                    "{m.manifest.name}"
                }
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
                td {
                    button {
                        class: "switch",
                        role: "switch",
                        "aria-checked": m.is_enabled(),
                        "aria-label": "{m.manifest.name}",
                        title: if m.is_enabled() { "Enabled" } else { "Disabled" },
                        disabled: busy,
                        onclick: {
                            let id = m.id.clone();
                            let enabled = m.is_enabled();
                            move |evt: MouseEvent| {
                                // The row behind this selects the mod.
                                evt.stop_propagation();
                                list.set_enabled(state, vec![id.clone()], !enabled)
                            }
                        },
                    }
                }
            }
        }
    });

    rsx! {
        div {
            class: "frame overflow-auto flex-1 min-h-0 rounded-box border border-base-content/20 bg-base-300",
            table {
                class: "table",
                thead {
                    tr {
                        class: "sticky top-0 z-1 bg-base-300",
                        th {} // line numbers
                        th { "Name" }
                        th { "Version" }
                        th { "Min SMAPI" }
                        th { class: "w-1", "Enabled" }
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
