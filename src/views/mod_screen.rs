use crate::{
    AppState,
    components::TitleHeader,
    downloads::{self, Downloads, Event, Progress, open_in_browser, open_page},
    launch_config,
    util::{ago, open_file},
    views::{
        DownloadWindow, keys_list::KeysButton, profile_menu::ProfileMenu, saves_screen::SavesScreen,
    },
};
use dioxus::{desktop::window, document::eval, prelude::*};
use rfd::AsyncFileDialog;
use sprout_core::{
    Error, GameDir, GameLog, Import, Installer, LinkHandler, ModId, ModLibrary, Reason,
    Replacement, Result, Scan, Trouble, Unmet, Update, Updates, catalog,
    nexus::{self, ApiKey, Download},
    updates,
};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

const LOG_INTERVAL: Duration = Duration::from_secs(3);

/// The screens that the title switches between.
#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Mods,
    Saves,
}

/// A zip with mods.
#[derive(Clone)]
enum Source {
    File(PathBuf),
    /// Shared, because the file is deleted along with this.
    Download(Arc<Download>),
}

impl Source {
    fn path(&self) -> &Path {
        match self {
            Self::File(path) => path,
            Self::Download(download) => download.path(),
        }
    }
}

/// A zip that would replace mods with versions that aren't newer.
#[derive(Clone)]
struct Question {
    source: Source,
    replacements: Rc<[Replacement]>,
}

/// Mods to disable, although others need them.
#[derive(Clone)]
struct Disabling {
    ids: Vec<ModId>,
    /// With their names.
    dependents: Vec<(ModId, String)>,
}

/// The mods on screen and what's happening to them.
#[derive(Clone, Copy, PartialEq)]
struct ModList {
    scan: Signal<Scan>,
    selected: Signal<HashSet<ModId>>,
    /// `None` until the user checks for updates.
    updates: Signal<Option<Updates>>,
    checking: Signal<bool>,
    installing_smapi: Signal<bool>,
    downloads: Signal<Option<Rc<Downloads>>>,
    progress: Signal<Progress>,
    /// Asked one at a time.
    questions: Signal<Vec<Question>>,
    disabling: Signal<Option<Disabling>>,
    /// From the last time the game ran, or is running now.
    log: Signal<Option<GameLog>>,
}

impl ModList {
    fn toggle(mut self, id: &ModId) {
        let mut selected = self.selected.write();
        if !selected.remove(id) {
            selected.insert(id.clone());
        }
    }

    fn select_all(mut self) {
        let ids = self.scan.read().mods.iter().map(|m| m.id.clone()).collect();
        self.selected.set(ids);
    }

    fn select_none(mut self) {
        self.selected.write().clear();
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

    /// Reads the game's log now and whenever it changes.
    async fn watch_log(mut self, state: AppState) {
        let (Some(path), Some(game)) = (GameLog::default_path(), state.game()) else {
            return;
        };
        let mut seen = None;
        loop {
            let written = path.metadata().and_then(|file| file.modified()).ok();
            if written != seen {
                seen = written;
                let (path, game) = (path.clone(), game.clone());
                let read = tokio::task::spawn_blocking(move || GameLog::read(&path, &game));
                // There may be no log yet, which isn't a problem.
                self.log.set(read.await.ok().and_then(|log| log.ok()?));
            }
            tokio::time::sleep(LOG_INTERVAL).await;
        }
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

    /// Enabled mods that need any of these and aren't among them.
    fn dependents(&self, ids: &[ModId]) -> Vec<(ModId, String)> {
        let scan = self.scan.read();
        let dependents = scan.dependents(ids).into_iter();
        dependents
            .map(|m| (m.id.clone(), m.manifest.name.clone()))
            .collect()
    }

    /// Asks first if other mods need them.
    async fn disable(mut self, state: AppState, ids: Vec<ModId>) {
        let dependents = self.dependents(&ids);
        if dependents.is_empty() {
            self.set_enabled(state, ids, false).await;
        } else {
            self.disabling.set(Some(Disabling { ids, dependents }));
        }
    }

    /// Installs mods and leaves only them selected. Asks before replacing any
    /// with a version that isn't newer, unless `allow_older` is set.
    async fn import(self, state: AppState, source: Source, allow_older: bool) {
        let zip = source.clone();
        let done = self
            .run(state, move |library| {
                vec![library.import_zip(zip.path(), allow_older)]
            })
            .await;
        for import in done {
            self.show_import(import, source.clone());
        }
    }

    fn show_import(mut self, import: Import, source: Source) {
        match import {
            Import::Done(ids) => self.selected.set(ids.into_iter().collect()),
            Import::NotNewer(replacements) => self.questions.write().push(Question {
                source,
                replacements: replacements.into(),
            }),
        }
    }

    /// Shows what the downloads are doing.
    fn show_download(mut self, state: AppState, event: Event) {
        match event {
            Event::Progress => {
                let progress = self.downloads.peek().as_ref().map(|d| d.progress());
                let progress = progress.unwrap_or_default();
                state.set_downloading(progress.is_active);
                self.progress.set(progress);
            }
            Event::InstallStarted => state.begin_work(),
            Event::InstallFinished(result, download) => {
                self.rescan(state);
                state.end_work();
                match result {
                    Ok(import) => self.show_import(import, Source::Download(download)),
                    Err(e) => state.report([e.to_string()]),
                }
            }
            Event::Failed(message) => state.report([message]),
        }
    }

    /// Updates that Sprout can take the user through, one for each page.
    fn nexus_updates(&self) -> Vec<(String, Update)> {
        let updates = self.updates.read();
        let Some(updates) = updates.as_ref() else {
            return vec![];
        };
        let mut pages = HashSet::new();
        let scan = self.scan.read();
        let found = scan.mods.iter().filter_map(|m| {
            let update = updates.for_mod(&m.manifest)?;
            let is_new = pages.insert(nexus::mod_id(update)?);
            is_new.then(|| (m.manifest.name.clone(), update.clone()))
        });
        found.collect()
    }
}

/// Tells which selection shortcut was pressed: Cmd+A or Ctrl+A for "all", and
/// Escape for "none". Text fields, menus and dialogs keep these keys to themselves.
const SELECTION_KEYS: &str = r#"
    document.removeEventListener("keydown", window.selectionKeys);
    window.selectionKeys = event => {
        const inField = event.target.closest("input, textarea");
        if (inField || document.querySelector("dialog[open], .modal-open, [role=menu]")) return;
        const command = event.metaKey || event.ctrlKey;
        if (command && !event.shiftKey && !event.altKey && event.key.toLowerCase() === "a") {
            event.preventDefault();
            dioxus.send("all");
        } else if (event.key === "Escape") {
            dioxus.send("none");
        }
    };
    document.addEventListener("keydown", window.selectionKeys);
    await new Promise(() => {});
"#;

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
        downloads: use_signal(|| None),
        progress: use_signal(Progress::default),
        questions: use_signal(Vec::new),
        disabling: use_signal(|| None),
        log: use_signal(|| None),
    };
    let mut tab = use_signal(|| Tab::Mods);
    use_hook(|| list.rescan(state));
    use_future(move || async move {
        let mut keys = eval(SELECTION_KEYS);
        while let Ok(key) = keys.recv::<String>().await {
            if tab() != Tab::Mods {
                continue;
            }
            match key.as_str() {
                "all" => list.select_all(),
                _ => list.select_none(),
            }
        }
    });
    use_future(move || list.watch_log(state));
    use_future(move || async move {
        let Some(library) = state.library() else {
            return;
        };
        let (downloads, mut events) = Downloads::start(state.data(), library);
        let mut current = list.downloads;
        current.set(Some(Rc::new(downloads)));
        while let Some(event) = events.recv().await {
            list.show_download(state, event);
        }
    });

    rsx! {
        TitleHeader {
            div {
                class: "title-tabs",
                role: "tablist",
                for (name, this) in [("Mods", Tab::Mods), ("Saves", Tab::Saves)] {
                    button {
                        role: "tab",
                        "aria-selected": tab() == this,
                        // The header behind this drags the window.
                        onmousedown: |evt| evt.stop_propagation(),
                        onclick: move |_| tab.set(this),
                        "{name}"
                    }
                }
            }
        }
        div {
            class: "flex-1 min-h-0 flex flex-col gap-3 px-5 pt-1 pb-4",
            // Downloads go on in this component, whichever tab is open.
            if tab() == Tab::Mods {
                Toolbar { list }
                ModTable { list }
                LastGame { list }
                Problems { list }
                MissingNeeds { list }
                Unchecked { list }
            } else {
                SavesScreen {}
            }
        }
        div {
            class: "flex flex-row items-center gap-5 plank px-5 py-3 bg-base-300 border-t border-base-content/20",
            div {
                class: "flex-1 min-w-0",
                if tab() == Tab::Mods {
                    Selection { list }
                } else {
                    p {
                        class: "text-sm text-base-content/60",
                        "Close the game before restoring a backup"
                    }
                }
            }
            SmapiVersion { list }
            PlayButton {}
        }
        ConfirmReplace { list }
        ConfirmDisable { list }
    }
}

/// Ways to get mods and updates.
#[component]
fn Toolbar(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let busy = state.is_busy();
    let downloading = state.is_downloading();
    let waiting = list.progress.read().waiting;
    let checking = (list.checking)();

    let import = move |_| async move {
        let picked = AsyncFileDialog::new()
            .add_filter("zip", &["zip"])
            .pick_file()
            .await;
        let Some(file) = picked else { return };
        let source = Source::File(file.path().to_path_buf());
        list.import(state, source, false).await;
    };

    rsx! {
        div {
            class: "flex flex-row items-center gap-2",
            ProfileMenu { on_switch: move |()| list.rescan(state) }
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
                    "Downloading"
                    if waiting > 0 {
                        ", {waiting} waiting"
                    }
                }
            }
            div {
                class: "flex-1 min-w-0 flex flex-row items-center justify-end gap-2 text-sm text-base-content/60",
                UpdateSummary { list }
            }
            KeysButton { scan: list.scan }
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
                onclick: move |_| list.disable(state, list.selected_ids()),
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
                dependents: list
                    .dependents(&list.selected_ids())
                    .into_iter()
                    .map(|(_, name)| name)
                    .collect::<Vec<_>>(),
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
pub fn Icon(name: &'static str) -> Element {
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
    dependents: Vec<String>,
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
                if !dependents.is_empty() {
                    p { class: "caution", "Other mods that will stop working:" }
                    ul {
                        class: "mt-2 max-h-40 overflow-y-auto list-disc list-inside",
                        for name in dependents {
                            li { "{name}" }
                        }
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

/// Asks what to do with the mods that need the ones being disabled.
#[component]
fn ConfirmDisable(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let mut disabling = list.disabling;
    let Some(Disabling { ids, dependents }) = disabling.read().clone() else {
        return rsx! {};
    };
    let all: Vec<_> = ids
        .iter()
        .chain(dependents.iter().map(|(id, _)| id))
        .cloned()
        .collect();
    let title = match dependents.len() {
        1 => "Another mod needs this".to_string(),
        count => format!("{count} other mods need this"),
    };
    let disable_these = move |ids: Vec<ModId>| async move {
        disabling.set(None);
        list.set_enabled(state, ids, false).await;
    };
    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            div {
                class: "modal-box",
                p { class: "font-semibold text-lg", "{title}" }
                ul {
                    class: "my-4 max-h-60 overflow-y-auto list-disc list-inside",
                    for (_, name) in dependents {
                        li { "{name}" }
                    }
                }
                p {
                    class: "text-sm text-base-content/70",
                    "Mods don't load without the ones they need. You can disable these too."
                }
                div {
                    class: "modal-action",
                    button { class: "btn", onclick: move |_| disabling.set(None), "Cancel" }
                    button {
                        class: "btn",
                        disabled: state.is_busy(),
                        onclick: move |_| disable_these(ids.clone()),
                        "Disable Anyway"
                    }
                    button {
                        class: "btn btn-primary",
                        disabled: state.is_busy(),
                        onclick: move |_| disable_these(all.clone()),
                        "Disable All"
                    }
                }
            }
        }
    }
}

/// Asks about the first zip that needs it.
#[component]
fn ConfirmReplace(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let mut questions = list.questions;
    let Some(question) = questions.read().first().cloned() else {
        return rsx! {};
    };
    let source = question.source.clone();
    rsx! {
        div {
            class: "modal modal-open",
            role: "dialog",
            div {
                class: "modal-box",
                p { class: "font-semibold text-lg", "Replace with a version that isn't newer?" }
                ul {
                    class: "my-4 max-h-60 overflow-y-auto list-disc list-inside",
                    for mod_ in question.replacements.iter() {
                        li {
                            if mod_.installed == mod_.incoming {
                                "{mod_.name} {mod_.installed} is already installed"
                            } else {
                                "{mod_.name}: {mod_.installed} is installed, this is {mod_.incoming}"
                            }
                        }
                    }
                }
                p { class: "text-sm text-base-content/70", "The installed version goes to the trash." }
                div {
                    class: "modal-action",
                    button {
                        class: "btn",
                        onclick: move |_| {
                            questions.write().remove(0);
                        },
                        "Cancel"
                    }
                    button {
                        class: "btn btn-primary",
                        disabled: state.is_busy(),
                        onclick: move |_| {
                            questions.write().remove(0);
                            list.import(state, source.clone(), true)
                        },
                        "Replace"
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
                p { class: "caution", "SMAPI not found" }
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
    let state = use_context::<AppState>();
    let mut opening = use_signal(|| false);
    let version = update.version.clone();
    let url = nexus::files_page(&update).unwrap_or_else(|| update.url.clone());

    let open = move |evt: MouseEvent| {
        // The row behind this selects the mod.
        evt.stop_propagation();
        if !can_link_to_file(state, &update) {
            return;
        }
        evt.prevent_default();
        if opening() {
            return;
        }
        opening.set(true);
        let update = update.clone();
        spawn(async move {
            if let Err(message) = open_page(&state.data(), &update).await {
                state.report([message]);
            }
            opening.set(false);
        });
    };

    rsx! {
        a {
            class: "badge badge-sm badge-info font-semibold whitespace-nowrap hover:underline",
            href: "{url}",
            title: "Get version {version} from {url}",
            onclick: open,
            "{version} ↗"
        }
    }
}

/// Whether the button on the page will bring the update back to Sprout.
fn can_link_to_file(state: AppState, update: &Update) -> bool {
    state.link_handler() == LinkHandler::Sprout
        && nexus::mod_id(update).is_some()
        && matches!(ApiKey::load(&state.data()), Ok(Some(_)))
}

#[component]
fn UpdateSummary(list: ModList) -> Element {
    let state = use_context::<AppState>();
    if let Some(updating) = list.progress.read().updating.clone() {
        return rsx! {
            Updating { list, updating }
        };
    }
    let mut pages = list.nexus_updates();
    pages.retain(|(_, update)| can_link_to_file(state, update));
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
        p { role: "status", class: "truncate", "{summary}" }
        // A single one has its own link.
        if pages.len() > 1 {
            button {
                class: "btn btn-sm h-9 btn-tint tint-primary",
                title: "Opens the download pages on Nexus Mods one by one. Press the download button on each, and the next one opens by itself",
                onclick: move |_| {
                    if let Some(downloads) = list.downloads.peek().as_ref() {
                        downloads.update_all(pages.clone());
                    }
                },
                "Update All"
            }
        }
    }
}

/// Shown while going through the updates.
#[component]
fn Updating(list: ModList, updating: downloads::Updating) -> Element {
    let act = move |action: fn(&Downloads)| {
        if let Some(downloads) = list.downloads.peek().as_ref() {
            action(downloads);
        }
    };
    let is_last = updating.position == updating.total;
    rsx! {
        p {
            role: "status",
            class: "truncate",
            title: "Press the download button on the page of {updating.name}",
            "Updating {updating.position} of {updating.total}: "
            span { class: "font-semibold text-base-content", "{updating.name}" }
        }
        if !is_last {
            button {
                class: "btn btn-sm h-9 btn-quiet",
                title: "Open the next page without updating this mod",
                onclick: move |_| act(Downloads::skip_update),
                "Skip"
            }
        }
        button {
            class: "btn btn-sm h-9 btn-quiet",
            onclick: move |_| act(Downloads::stop_updating),
            "Stop"
        }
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
            class: "text-sm caution",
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
    let log = list.log.read();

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

                td {
                    class: "w-1",
                    button {
                        class: "tick",
                        role: "checkbox",
                        "aria-checked": selected.contains(&m.id),
                        "aria-label": "Select {m.manifest.name}",
                        onclick: {
                            let id = m.id.clone();
                            move |evt: MouseEvent| {
                                // The row behind this does the same.
                                evt.stop_propagation();
                                list.toggle(&id);
                            }
                        },
                    }
                }
                td {
                    class: if m.is_enabled() { "text-base-content" } else { "text-base-content/70" },
                    "{m.manifest.name}"
                    if let Some(trouble) = log.as_ref().and_then(|log| log.trouble(m, &scan)) {
                        LastTime { trouble }
                    }
                    for unmet in scan.unmet(m) {
                        Need { key: "{unmet.unique_id}", list, unmet }
                    }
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
                                let ids = vec![id.clone()];
                                async move {
                                    if enabled {
                                        list.disable(state, ids).await;
                                    } else {
                                        list.set_enabled(state, ids, true).await;
                                    }
                                }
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
                        th {
                            class: "w-1",
                            SelectAll { list }
                        }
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

/// What a mod can't load without, and a way to fix it.
#[component]
fn Need(list: ModList, unmet: Unmet) -> Element {
    let state = use_context::<AppState>();
    let mut searching = use_signal(|| false);
    let Unmet {
        unique_id,
        name,
        reason,
    } = unmet;

    let find = {
        let name = name.clone();
        move |evt: MouseEvent| {
            // The row behind this selects the mod.
            evt.stop_propagation();
            let (id, name) = (unique_id.clone(), name.clone());
            async move {
                searching.set(true);
                if let Err(message) = open_mod_page(id, name).await {
                    state.report([message]);
                }
                searching.set(false);
            }
        }
    };
    let text = describe(&name, &reason);
    rsx! {
        div {
            class: "mt-1 flex flex-row items-center gap-2 text-sm caution",
            span { "{text}" }
            if let Reason::Disabled(id) = reason {
                button {
                    class: "btn btn-xs btn-tint tint-success",
                    title: "Enable {name} and everything it needs",
                    disabled: state.is_busy(),
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        let ids = list.scan.peek().with_requirements(&id);
                        list.set_enabled(state, ids, true)
                    },
                    "Enable It"
                }
            } else {
                button {
                    class: "btn btn-xs btn-tint tint-primary",
                    title: "Look up the page of {name} and open it in your browser",
                    disabled: searching(),
                    onclick: find,
                    if searching() {
                        span { class: "loading loading-spinner loading-xs" }
                    }
                    "Get It ↗"
                }
            }
        }
    }
}

fn describe(name: &str, reason: &Reason) -> String {
    match reason {
        Reason::NotInstalled => format!("Needs {name}, which isn't installed"),
        Reason::Disabled(_) => format!("Needs {name}, which is disabled"),
        Reason::TooOld { installed, minimum } => {
            format!("Needs {name} {minimum} or newer, and you have {installed}")
        }
    }
}

/// Finds a mod in SMAPI's list of known mods and opens its page.
async fn open_mod_page(id: String, name: String) -> std::result::Result<(), String> {
    let text = catalog::download().await.map_err(|e| e.to_string())?;
    let page = tokio::task::spawn_blocking(move || {
        let listings = catalog::parse(&text)?;
        let listing = listings.iter().find(|listing| listing.has_id(&id));
        Ok::<_, Error>(listing.and_then(|listing| listing.page()))
    });
    let page = page.await.map_err(|e| e.to_string())?;
    let page = page.map_err(|e| e.to_string())?.ok_or_else(|| {
        format!(
            "Couldn't find a page for {name}. The page of the mod that needs it may have a link"
        )
    })?;
    open_in_browser(&page.url)
}

/// What happened to a mod in the last game, on one line until it's opened.
#[component]
fn LastTime(trouble: Trouble) -> Element {
    let (class, title, preview, details) = match trouble {
        Trouble::NotLoaded(reason) => {
            let title = "Didn't load last time".to_string();
            ("caution", title, Some(reason.clone()), reason)
        }
        // The mod may well work, and few people can tell from the message.
        Trouble::Errors { count, first } => {
            let title = match count {
                1 => "1 error last time".to_string(),
                _ => format!("{count} errors last time"),
            };
            ("text-base-content/60", title, None, first)
        }
    };
    rsx! {
        details {
            class: "group mt-1 max-w-[55vw] text-sm {class}",
            // The row behind this selects the mod.
            onclick: |evt| evt.stop_propagation(),
            summary {
                class: "cursor-pointer truncate",
                "{title}"
                if let Some(preview) = preview {
                    span { class: "group-open:hidden", ": {preview}" }
                }
            }
            p { class: "copyable break-words first-letter:uppercase", "{details}" }
        }
    }
}

/// What went wrong the last time the game ran. The rows have the details.
#[component]
fn LastGame(list: ModList) -> Element {
    let state = use_context::<AppState>();
    let log = list.log.read();
    let Some(log) = log.as_ref() else {
        return rsx! {};
    };
    let scan = list.scan.read();
    let (mut not_loaded, mut with_errors) = (0, 0);
    for m in &scan.mods {
        match log.trouble(m, &scan) {
            Some(Trouble::NotLoaded(_)) => not_loaded += 1,
            Some(Trouble::Errors { .. }) => with_errors += 1,
            None => {}
        }
    }
    let count = |count: usize, what: &str| match count {
        0 => None,
        1 => Some(format!("1 mod {what}")),
        _ => Some(format!("{count} mods {what}")),
    };
    let parts = [
        log.has_crashed.then(|| "the game crashed".to_string()),
        count(not_loaded, "didn't load"),
        count(with_errors, "had errors"),
    ];
    let parts: Vec<_> = parts.into_iter().flatten().collect();
    if parts.is_empty() {
        return rsx! {};
    }
    let when = ago(log.written);
    let path = log.path.clone();
    rsx! {
        div {
            class: "flex flex-row items-center gap-2 text-sm caution",
            p { role: "status", "Last game, {when}: {parts.join(\", \")}" }
            button {
                class: "btn btn-xs btn-tint tint-primary",
                title: "To ask for help, share this file on smapi.io/log",
                onclick: move |_| {
                    if let Err(e) = open_file(&path) {
                        state.report([format!("Couldn't open {}: {e}", path.display())]);
                    }
                },
                "Open Log"
            }
        }
    }
}

/// Sums up what's on the rows, since those may be out of sight.
#[component]
fn MissingNeeds(list: ModList) -> Element {
    let scan = list.scan.read();
    let affected = scan.mods.iter().filter_map(|m| {
        let needs = scan.unmet(m);
        let needs: Vec<_> = needs.iter().map(|u| u.name.as_str()).collect();
        (!needs.is_empty()).then(|| format!("{}: needs {}", m.manifest.name, needs.join(", ")))
    });
    let affected: Vec<_> = affected.collect();
    if affected.is_empty() {
        return rsx! {};
    }
    rsx! {
        details {
            class: "text-sm caution",
            summary { "Mods that won't load without other mods: {affected.len()}" }
            ul {
                class: "max-h-32 overflow-y-auto break-words",
                for line in affected {
                    li { "{line}" }
                }
            }
        }
    }
}

#[component]
fn SelectAll(list: ModList) -> Element {
    let total = list.scan.read().mods.len();
    let count = list.selected.read().len();
    if total == 0 {
        return rsx! {};
    }
    let (state, action) = match count {
        0 => ("false", "Select all"),
        _ if count == total => ("true", "Clear selection"),
        _ => ("mixed", "Select all"),
    };
    let shortcut = match (count == total, cfg!(target_os = "macos")) {
        (true, _) => "Esc",
        (false, true) => "⌘A",
        (false, false) => "Ctrl+A",
    };
    rsx! {
        button {
            class: "tick",
            role: "checkbox",
            "aria-checked": state,
            "aria-label": "Select all mods",
            title: "{action} ({shortcut})",
            onclick: move |_| if count == total { list.select_none() } else { list.select_all() },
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
            class: "text-sm caution",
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
