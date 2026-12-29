//! Everything Sprout knows about games, mods and settings.
//!
//! This crate has no UI dependency, so all of it can be tested against
//! temporary folders.

mod archive;
pub mod catalog;
mod error;
mod fs_util;
mod game;
mod launch;
mod library;
mod manifest;
pub mod nexus;
mod settings;
mod smapi;
pub mod updates;
mod version;

pub use error::{Error, Result};
pub use game::GameDir;
pub use library::{Location, Mod, ModId, ModLibrary, Problem, Scan};
pub use manifest::Manifest;
pub use settings::{DataDir, Settings};
pub use smapi::Smapi;
pub use updates::{Update, Updates};
