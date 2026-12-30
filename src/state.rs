use dioxus::prelude::*;
use sprout_core::{DataDir, GameDir, LinkHandler, ModLibrary, Result, Settings};
use std::path::Path;

pub const THEMES: [&str; 14] = [
    "light",
    "dark",
    "forest",
    "synthwave",
    "abyss",
    "night",
    "coffee",
    "luxury",
    "dracula",
    "sunset",
    "business",
    "black",
    "stardew",
    "stardew night",
];

/// Used until the user picks a theme.
pub const DEFAULT_THEME: &str = "stardew night";

/// State shared by every screen of a window.
#[derive(Clone, Copy)]
pub struct AppState {
    data: Signal<DataDir>,
    settings: Signal<Settings>,
    game: Signal<Option<GameDir>>,
    library: Signal<Option<ModLibrary>>,
    /// How many tasks are changing files.
    busy: Signal<usize>,
    downloading: Signal<bool>,
    link_handler: Signal<LinkHandler>,
    messages: Signal<Vec<String>>,
}

impl AppState {
    /// Has to be called from inside a component, which will own the state.
    pub(crate) fn load() -> Result<Self> {
        let data = DataDir::open_default()?;
        let (settings, messages) = match Settings::load(&data) {
            Ok(settings) => (settings, vec![]),
            Err(e) => (Settings::default(), vec![e.to_string()]),
        };
        Ok(Self {
            data: Signal::new(data),
            settings: Signal::new(settings),
            game: Signal::new(None),
            library: Signal::new(None),
            busy: Signal::new(0),
            downloading: Signal::new(false),
            link_handler: Signal::new(LinkHandler::current()),
            messages: Signal::new(messages),
        })
    }

    pub fn data(&self) -> DataDir {
        self.data.peek().clone()
    }

    pub fn settings(&self) -> Settings {
        self.settings.cloned()
    }

    pub fn theme(&self) -> &'static str {
        let saved = self.settings.read().theme.clone();
        THEMES
            .into_iter()
            .find(|theme| Some(*theme) == saved.as_deref())
            .unwrap_or(DEFAULT_THEME)
    }

    /// The open mod library, or `None` until a game folder is chosen.
    pub fn library(&self) -> Option<ModLibrary> {
        self.library.cloned()
    }

    /// The game that the library belongs to.
    pub fn game(&self) -> Option<GameDir> {
        self.game.cloned()
    }

    /// Whether files in the game or mod folders are being changed.
    pub fn is_busy(&self) -> bool {
        (self.busy)() > 0
    }

    /// Every call needs a matching [`Self::end_work`].
    pub fn begin_work(mut self) {
        *self.busy.write() += 1;
    }

    pub fn end_work(mut self) {
        *self.busy.write() -= 1;
    }

    /// Whether a mod is being downloaded.
    pub fn is_downloading(&self) -> bool {
        (self.downloading)()
    }

    pub fn set_downloading(mut self, downloading: bool) {
        self.downloading.set(downloading);
    }

    /// Which app gets the links from the buttons on Nexus Mods.
    pub fn link_handler(&self) -> LinkHandler {
        (self.link_handler)()
    }

    pub fn receive_links(mut self) -> Result<()> {
        let result = LinkHandler::use_sprout();
        self.link_handler.set(LinkHandler::current());
        result
    }

    pub fn open_game(mut self, folder: &Path) -> Result<()> {
        let game = GameDir::locate(folder)?;
        let library = ModLibrary::open(&game, &self.data.peek())?;
        self.library.set(Some(library));
        self.update_settings(|s| s.game_path = Some(game.path().to_path_buf()));
        self.game.set(Some(game));
        Ok(())
    }

    pub fn update_settings(mut self, change: impl FnOnce(&mut Settings)) {
        let result = Settings::update(&self.data.peek(), change);
        match result {
            Ok(settings) => self.settings.set(settings),
            Err(e) => self.report([e.to_string()]),
        }
    }

    pub fn messages(&self) -> Vec<String> {
        self.messages.cloned()
    }

    /// Shows messages to the user until they dismiss them.
    pub fn report(mut self, messages: impl IntoIterator<Item = String>) {
        self.messages.write().extend(messages);
    }

    pub fn dismiss_messages(mut self) {
        self.messages.write().clear();
    }
}
