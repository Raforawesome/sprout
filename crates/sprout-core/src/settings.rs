use crate::{Error, Result, error::IoContext};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

/// The folder where Sprout keeps its settings and disabled mods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDir(PathBuf);

impl DataDir {
    /// The per-user default, created if it doesn't exist.
    pub fn open_default() -> Result<Self> {
        Self::open(
            dirs::data_local_dir()
                .ok_or(Error::NoDataDir)?
                .join(".sprout"),
        )
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        fs::create_dir_all(&path).context("create", &path)?;
        Ok(Self(path))
    }

    pub fn disabled_mods_dir(&self) -> PathBuf {
        self.0.join("disabled")
    }

    pub(crate) fn nexus_key_file(&self) -> PathBuf {
        self.0.join("nexus-key")
    }

    /// Locked by the Sprout that receives links.
    pub(crate) fn lock_file(&self) -> PathBuf {
        self.0.join("links.lock")
    }

    /// Where to send links to.
    pub(crate) fn address_file(&self) -> PathBuf {
        self.0.join("links-address")
    }

    pub(crate) fn profiles_file(&self) -> PathBuf {
        self.0.join("profiles.json")
    }

    pub(crate) fn backups_dir(&self) -> PathBuf {
        self.0.join("backups")
    }

    fn settings_file(&self) -> PathBuf {
        self.0.join("settings.json")
    }

    /// Returns `None` if the file doesn't exist.
    pub(crate) fn read_json<T: DeserializeOwned>(&self, path: &Path) -> Result<Option<T>> {
        match fs::read(path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes)
                    .map(Some)
                    .map_err(|source| Error::Settings {
                        path: path.to_path_buf(),
                        source,
                    })
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e).context("read", path),
        }
    }

    /// Replaces the file in one go, so that it's never half written.
    pub(crate) fn write_json(&self, path: &Path, value: &impl Serialize) -> Result<()> {
        let json = serde_json::to_vec_pretty(value).map_err(|source| Error::Settings {
            path: path.to_path_buf(),
            source,
        })?;
        let mut file = tempfile::NamedTempFile::new_in(&self.0).context("write to", &self.0)?;
        file.write_all(&json).context("write to", path)?;
        file.persist(path)
            .map_err(|e| e.error)
            .context("write to", path)?;
        Ok(())
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub game_path: Option<PathBuf>,
    pub theme: Option<String>,
    pub header_rule: bool,
    /// What [`crate::Key::share_id`] says of shared keys that are fine.
    pub ignored_keys: Vec<String>,
}

impl Settings {
    /// Returns the defaults if nothing has been saved yet.
    pub fn load(data: &DataDir) -> Result<Self> {
        Ok(data.read_json(&data.settings_file())?.unwrap_or_default())
    }

    /// Changes the saved settings, keeping anything another window has saved
    /// in the meantime. Unreadable settings are replaced.
    pub fn update(data: &DataDir, change: impl FnOnce(&mut Self)) -> Result<Self> {
        let mut settings = Self::load(data).unwrap_or_default();
        change(&mut settings);
        data.write_json(&data.settings_file(), &settings)?;
        Ok(settings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_changes_and_survives_corruption() {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::open(tmp.path().join("new")).unwrap();
        assert_eq!(Settings::load(&data).unwrap(), Settings::default());

        Settings::update(&data, |s| s.theme = Some("dracula".into())).unwrap();
        Settings::update(&data, |s| s.game_path = Some("/game".into())).unwrap();
        let saved = Settings::load(&data).unwrap();
        assert_eq!(saved.theme.as_deref(), Some("dracula"));
        assert_eq!(saved.game_path, Some("/game".into()));

        fs::write(data.settings_file(), "{oops").unwrap();
        assert!(Settings::load(&data).is_err());
        Settings::update(&data, |s| s.header_rule = true).unwrap();
        assert!(Settings::load(&data).unwrap().header_rule);
    }
}
