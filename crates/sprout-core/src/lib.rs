//! Everything Sprout knows about games, mods and settings.
//!
//! This crate has no UI dependency, so all of it can be tested against
//! temporary folders.

mod archive;
pub mod catalog;
mod crops;
mod dependencies;
mod error;
mod farm;
mod fs_util;
mod game;
mod game_log;
pub mod handoff;
mod installer;
mod keys;
mod launch;
mod library;
mod link_handler;
mod manifest;
pub mod nexus;
mod profiles;
mod saves;
mod settings;
mod smapi;
#[cfg(test)]
mod test_server;
pub mod updates;
mod version;

pub use archive::{Import, Replacement};
pub use crops::Crop;
pub use dependencies::{Reason, Unmet};
pub use error::{Error, Result};
pub use farm::{Animal, Bond, Building, Container, Depth, Farm, Friend, Item, Mood};
pub use game::GameDir;
pub use game_log::{GameLog, Trouble};
pub use installer::Installer;
pub use keys::{Key, KeyUse};
pub use library::{Location, Mod, ModId, ModLibrary, Problem, Scan};
pub use link_handler::LinkHandler;
pub use manifest::{Dependency, Manifest};
pub use profiles::Profiles;
pub use saves::{Backup, Details, Save, Saves};
pub use settings::{DataDir, Settings};
pub use smapi::Smapi;
pub use updates::{Update, Updates};
