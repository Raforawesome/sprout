//! Downloads and installs mods from Nexus Mods, one after the other.
//!
//! This runs apart from the interface, because macOS pauses that while the
//! window is hidden, such as behind the browser that the links come from.

use crate::links;
use sprout_core::{
    DataDir, Error, Import, ModLibrary, Result, Update,
    nexus::{self, ApiKey, Download, DownloadLink, Nexus},
};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};
use tokio::{
    sync::{Notify, mpsc},
    task::JoinHandle,
};

/// Something the interface has to show or ask about.
pub(crate) enum Event {
    /// See [`Downloads::progress`].
    Progress,
    InstallStarted,
    InstallFinished(Result<Import>, Arc<Download>),
    Failed(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Progress {
    pub is_active: bool,
    /// How many downloads come after the current one.
    pub waiting: usize,
    pub updating: Option<Updating>,
}

/// The update whose page is open while going through all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Updating {
    pub name: String,
    pub position: usize,
    pub total: usize,
}

/// Works until this is dropped.
pub(crate) struct Downloads {
    shared: Arc<Shared>,
    tasks: [JoinHandle<()>; 2],
}

struct Shared {
    data: DataDir,
    library: ModLibrary,
    state: Mutex<State>,
    added: Notify,
    events: mpsc::UnboundedSender<Event>,
}

#[derive(Default)]
struct State {
    current: Option<DownloadLink>,
    waiting: VecDeque<DownloadLink>,
    /// Updates to go through, starting with the one whose page is open.
    updates: VecDeque<(String, Update)>,
    total_updates: usize,
}

impl State {
    /// Ignores files that are on their way already.
    fn add(&mut self, link: DownloadLink) {
        let mut known = self.current.iter().chain(&self.waiting);
        if !known.any(|other| other.is_same_file(&link)) {
            self.waiting.push_back(link);
        }
    }

    /// Crosses a mod off the updates. Returns the one to open next, if it was
    /// the mod whose page is open.
    fn cross_off(&mut self, mod_id: u64) -> Option<Update> {
        let is_done = |(_, update): &(String, Update)| nexus::mod_id(update) == Some(mod_id);
        let was_open = self.updates.front().is_some_and(is_done);
        self.updates.retain(|update| !is_done(update));
        let (_, next) = self.updates.front()?;
        was_open.then(|| next.clone())
    }
}

impl Downloads {
    pub fn start(data: DataDir, library: ModLibrary) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let (events, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            data,
            library,
            state: Mutex::default(),
            added: Notify::new(),
            events,
        });
        let tasks = [
            tokio::spawn(collect(shared.clone())),
            tokio::spawn(install_all(shared.clone())),
        ];
        (Self { shared, tasks }, receiver)
    }

    pub fn progress(&self) -> Progress {
        let state = self.shared.state();
        let left = state.updates.len();
        Progress {
            is_active: state.current.is_some() || !state.waiting.is_empty(),
            waiting: state.waiting.len(),
            updating: state.updates.front().map(|(name, _)| Updating {
                name: name.clone(),
                position: state.total_updates - left + 1,
                total: state.total_updates,
            }),
        }
    }

    /// Opens the page of the first update, and each of the others once the
    /// download from the page before it arrives. Browsers can block links to
    /// other apps if several pages open them without a click in between.
    pub fn update_all(&self, updates: Vec<(String, Update)>) {
        let first = updates.first().map(|(_, update)| update.clone());
        {
            let mut state = self.shared.state();
            state.total_updates = updates.len();
            state.updates = updates.into();
        }
        self.shared.open(first);
    }

    pub fn skip_update(&self) {
        let next = {
            let mut state = self.shared.state();
            state.updates.pop_front();
            state.updates.front().map(|(_, update)| update.clone())
        };
        self.shared.open(next);
    }

    pub fn stop_updating(&self) {
        self.shared.state().updates.clear();
        self.shared.send(Event::Progress);
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
    }
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn send(&self, event: Event) {
        // The interface may be gone by now.
        let _ = self.events.send(event);
    }

    fn open(self: &Arc<Self>, update: Option<Update>) {
        self.send(Event::Progress);
        let Some(update) = update else { return };
        let shared = self.clone();
        tokio::spawn(async move {
            if let Err(message) = open_page(&shared.data, &update).await {
                shared.send(Event::Failed(message));
            }
        });
    }
}

/// Queues links as they come in, also during a download.
async fn collect(shared: Arc<Shared>) {
    loop {
        let link = links::next().await;
        match DownloadLink::parse(&link) {
            Ok(link) => {
                let next = {
                    let mut state = shared.state();
                    let next = state.cross_off(link.mod_id());
                    state.add(link);
                    next
                };
                shared.added.notify_one();
                shared.open(next);
            }
            Err(e) => shared.send(Event::Failed(e.to_string())),
        }
    }
}

async fn install_all(shared: Arc<Shared>) {
    loop {
        let link = {
            let mut state = shared.state();
            state.current = state.waiting.pop_front();
            state.current.clone()
        };
        shared.send(Event::Progress);
        let Some(link) = link else {
            shared.added.notified().await;
            continue;
        };
        match download(&shared.data, &link).await {
            Ok(download) => install(&shared, Arc::new(download)).await,
            Err(e) => shared.send(Event::Failed(e.to_string())),
        }
    }
}

async fn download(data: &DataDir, link: &DownloadLink) -> Result<Download> {
    let key = ApiKey::load(data)?.ok_or(Error::NexusKeyMissing)?;
    Nexus::new(key)?.download(link).await
}

async fn install(shared: &Shared, download: Arc<Download>) {
    shared.send(Event::InstallStarted);
    let (library, zip) = (shared.library.clone(), download.clone());
    let import = move || library.import_zip(zip.path(), false);
    shared.send(match tokio::task::spawn_blocking(import).await {
        Ok(result) => Event::InstallFinished(result, download),
        Err(e) => Event::Failed(e.to_string()),
    });
}

/// Opens the page to get an update from. For Nexus Mods, that's the download
/// button for exactly this version, if the user has added their key.
pub(crate) async fn open_page(data: &DataDir, update: &Update) -> std::result::Result<(), String> {
    let mut page = nexus::files_page(update).unwrap_or_else(|| update.url.clone());
    if let (Some(_), Ok(Some(key))) = (nexus::mod_id(update), ApiKey::load(data)) {
        let exact = async { Nexus::new(key)?.download_page(update).await };
        // The list of files is good enough if this doesn't work.
        if let Ok(Ok(exact)) = tokio::time::timeout(Duration::from_secs(5), exact).await {
            page = exact;
        }
    }
    open_in_browser(&page)
}

pub(crate) fn open_in_browser(page: &str) -> std::result::Result<(), String> {
    // For trying this without a browser.
    #[cfg(debug_assertions)]
    if let Ok(log) = std::env::var("SPROUT_PAGE_LOG") {
        use std::io::Write;
        let log = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(log);
        return log
            .and_then(|mut log| writeln!(log, "{page}"))
            .map_err(|e| e.to_string());
    }
    webbrowser::open(page).map_err(|e| format!("Couldn't open {page}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(mod_id: u64, key: &str) -> DownloadLink {
        let link = format!("nxm://stardewvalley/mods/{mod_id}/files/1?key={key}&expires=9");
        DownloadLink::parse(&link).unwrap()
    }

    fn update(mod_id: u64) -> (String, Update) {
        let url = format!("https://www.nexusmods.com/stardewvalley/mods/{mod_id}");
        let version = "2.0".to_string();
        (mod_id.to_string(), Update { version, url })
    }

    #[test]
    fn queues_every_file_once() {
        let mut state = State {
            current: Some(link(1, "a")),
            ..State::default()
        };
        for (mod_id, key) in [(2, "a"), (1, "b"), (3, "a"), (2, "b")] {
            state.add(link(mod_id, key));
        }
        assert_eq!(state.waiting, [link(2, "a"), link(3, "a")]);
    }

    #[test]
    fn opens_the_next_update_when_the_open_one_arrives() {
        let mut state = State {
            updates: [1, 2, 3, 4].map(update).into(),
            ..State::default()
        };
        assert_eq!(state.cross_off(9), None, "not an update");
        assert_eq!(state.cross_off(2), None, "1 is still open");
        assert_eq!(state.cross_off(1), Some(update(3).1));
        assert_eq!(state.cross_off(3), Some(update(4).1));
        assert_eq!(state.cross_off(4), None);
        assert!(state.updates.is_empty());
    }
}
