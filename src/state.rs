use dioxus::prelude::*;
use sprout_core::{DataDir, GameDir, ModLibrary, Result, Settings};
use std::path::Path;

pub const THEMES: [&str; 12] = [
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
];

/// State shared by every screen of a window.
#[derive(Clone, Copy)]
pub struct AppState {
    data: Signal<DataDir>,
    settings: Signal<Settings>,
    library: Signal<Option<ModLibrary>>,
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
            library: Signal::new(None),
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
            .unwrap_or("dark")
    }

    /// The open mod library, or `None` until a game folder is chosen.
    pub fn library(&self) -> Option<ModLibrary> {
        self.library.cloned()
    }

    pub fn open_game(mut self, folder: &Path) -> Result<()> {
        let game = GameDir::locate(folder)?;
        let library = ModLibrary::open(&game, &self.data.peek())?;
        self.library.set(Some(library));
        self.update_settings(|s| s.game_path = Some(game.path().to_path_buf()));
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
