use crate::{Error, Result};
use std::path::{Path, PathBuf};

/// Files that only exist in a Stardew Valley install, on any platform.
const MARKERS: [&str; 4] = [
    "Stardew Valley.dll",
    "Stardew Valley.exe",
    "StardewValley",
    "StardewModdingAPI",
];

/// A Stardew Valley install that has a `Mods` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameDir(PathBuf);

impl GameDir {
    /// Finds the install from whichever folder the user picked: the game's own
    /// folder, a macOS app or the folder holding it, GOG's Linux layout, or
    /// the `Mods` folder itself.
    pub fn locate(picked: &Path) -> Result<Self> {
        let mut candidates = vec![
            picked.to_path_buf(),
            picked.join("Contents/MacOS"),
            picked.join("Stardew Valley.app/Contents/MacOS"),
            picked.join("game"),
        ];
        if picked.file_name().is_some_and(|name| name == "Mods") {
            candidates.extend(picked.parent().map(Path::to_path_buf));
        }

        let root = candidates
            .into_iter()
            .find(|dir| MARKERS.iter().any(|marker| dir.join(marker).is_file()))
            .ok_or_else(|| Error::GameNotFound(picked.to_path_buf()))?;
        if !root.join("Mods").is_dir() {
            return Err(Error::ModsFolderMissing(root));
        }
        Ok(Self(root))
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn mods_dir(&self) -> PathBuf {
        self.0.join("Mods")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn locates_every_supported_layout() {
        for inner in [
            "",
            "Contents/MacOS",
            "Stardew Valley.app/Contents/MacOS",
            "game",
        ] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join(inner);
            fs::create_dir_all(root.join("Mods")).unwrap();
            fs::write(root.join("Stardew Valley.dll"), "").unwrap();

            let game = GameDir::locate(tmp.path()).unwrap();
            assert_eq!(game.mods_dir(), root.join("Mods"));
            // A saved path has to be accepted again on the next launch.
            assert_eq!(GameDir::locate(game.path()).unwrap(), game);
            assert_eq!(GameDir::locate(&game.mods_dir()).unwrap(), game);
        }
    }

    #[test]
    fn explains_what_is_missing() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("Mods")).unwrap();
        assert!(matches!(
            GameDir::locate(tmp.path()),
            Err(Error::GameNotFound(_))
        ));

        fs::remove_dir(tmp.path().join("Mods")).unwrap();
        fs::write(tmp.path().join("StardewValley"), "").unwrap();
        assert!(matches!(
            GameDir::locate(tmp.path()),
            Err(Error::ModsFolderMissing(_))
        ));
    }
}
