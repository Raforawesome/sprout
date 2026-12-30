//! Named sets of enabled mods.
//!
//! There's always an active profile, and it's whatever is enabled now. So it
//! only gets written down when the user leaves it.

use crate::{DataDir, Error, Mod, ModId, ModLibrary, Result, Scan, version::precedence};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const FIRST_NAME: &str = "Default";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profiles {
    active: String,
    /// Includes the active one, whose mods may be out of date.
    profiles: Vec<Profile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Profile {
    name: String,
    mods: Vec<Entry>,
}

/// Finds a mod again, even after an update has moved it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    id: Option<String>,
    folder: String,
}

impl Entry {
    fn of(m: &Mod) -> Self {
        let id = m.manifest.unique_id.as_deref().map(str::trim);
        Self {
            id: id.filter(|id| !id.is_empty()).map(str::to_lowercase),
            folder: m.id.relative.to_string_lossy().into_owned(),
        }
    }

    /// Prefers the same copy, if there are several.
    fn find<'a>(&self, scan: &'a Scan) -> Option<&'a Mod> {
        let candidates = scan.mods.iter().map(|m| (m, Self::of(m)));
        candidates
            .filter(|(_, entry)| match &self.id {
                Some(_) => entry.id == self.id,
                None => entry == self,
            })
            .max_by_key(|(m, entry)| {
                let is_same_folder = entry.folder == self.folder;
                (
                    is_same_folder,
                    m.is_enabled(),
                    precedence(&m.manifest.version),
                )
            })
            .map(|(m, _)| m)
    }
}

fn enabled(scan: &Scan) -> Vec<Entry> {
    let enabled = scan.mods.iter().filter(|m| m.is_enabled());
    enabled.map(Entry::of).collect()
}

impl Default for Profiles {
    fn default() -> Self {
        Self {
            active: FIRST_NAME.into(),
            profiles: vec![Profile {
                name: FIRST_NAME.into(),
                mods: vec![],
            }],
        }
    }
}

impl Profiles {
    pub fn load(data: &DataDir) -> Result<Self> {
        Ok(data.read_json(&data.profiles_file())?.unwrap_or_default())
    }

    fn save(self, data: &DataDir) -> Result<Self> {
        data.write_json(&data.profiles_file(), &self)?;
        Ok(self)
    }

    pub fn active(&self) -> &str {
        &self.active
    }

    /// In the order they were added.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.profiles.iter().map(|profile| profile.name.as_str())
    }

    fn get_mut(&mut self, name: &str) -> Result<&mut Profile> {
        let mut profiles = self.profiles.iter_mut();
        profiles
            .find(|profile| profile.name == name)
            .ok_or_else(|| Error::ProfileMissing(name.to_string()))
    }

    /// Cleans up a new name and makes sure that it's free.
    fn check_name(&self, name: &str, renaming: Option<&str>) -> Result<String> {
        let name = name.trim();
        let is_taken = self
            .names()
            .any(|other| Some(other) != renaming && other.to_lowercase() == name.to_lowercase());
        if name.is_empty() || is_taken {
            return Err(Error::ProfileName(name.to_string()));
        }
        Ok(name.to_string())
    }

    fn remember_active(&mut self, scan: &Scan) -> Result<()> {
        let active = self.active.clone();
        self.get_mut(&active)?.mods = enabled(scan);
        Ok(())
    }

    /// Starts a new profile with the mods that are enabled now.
    pub fn create(data: &DataDir, library: &ModLibrary, name: &str) -> Result<Self> {
        let mut profiles = Self::load(data)?;
        let name = profiles.check_name(name, None)?;
        let scan = library.scan()?;
        profiles.remember_active(&scan)?;
        profiles.profiles.push(Profile {
            name: name.clone(),
            mods: enabled(&scan),
        });
        profiles.active = name;
        profiles.save(data)
    }

    pub fn rename(data: &DataDir, from: &str, to: &str) -> Result<Self> {
        let mut profiles = Self::load(data)?;
        let to = profiles.check_name(to, Some(from))?;
        profiles.get_mut(from)?.name.clone_from(&to);
        if profiles.active == from {
            profiles.active = to;
        }
        profiles.save(data)
    }

    /// Forgets a profile, but not its mods. The active one has to stay.
    pub fn delete(data: &DataDir, name: &str) -> Result<Self> {
        let mut profiles = Self::load(data)?;
        if profiles.active != name {
            profiles.profiles.retain(|profile| profile.name != name);
        }
        profiles.save(data)
    }

    /// Enables exactly the mods of another profile. If that fails, everything
    /// goes back to how it was.
    pub fn switch(data: &DataDir, library: &ModLibrary, name: &str) -> Result<Self> {
        let mut profiles = Self::load(data)?;
        if profiles.active == name {
            return Ok(profiles);
        }
        let scan = library.scan()?;
        profiles.remember_active(&scan)?;
        let entries = profiles.get_mut(name)?.mods.iter();
        let wanted: HashSet<&ModId> = entries
            .filter_map(|entry| Some(&entry.find(&scan)?.id))
            .collect();
        let mut changes: Vec<&Mod> = scan
            .mods
            .iter()
            .filter(|m| m.is_enabled() != wanted.contains(&m.id))
            .collect();
        // Disabling comes first, to make room for another copy of a mod.
        changes.sort_by_key(|m| !m.is_enabled());

        let mut moved = vec![];
        let mut result = Ok(());
        for m in changes {
            match library.set_enabled(&m.id, !m.is_enabled()) {
                Ok(id) => moved.push(id),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        let result = result.and_then(|()| {
            profiles.active = name.to_string();
            profiles.save(data)
        });
        if result.is_err() {
            for id in moved.iter().rev() {
                let was_enabled = id.location() == crate::Location::Disabled;
                // The first problem is the one worth telling the user about.
                let _ = library.set_enabled(id, was_enabled);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameDir;
    use std::{fs, path::Path};

    struct Setup {
        tmp: tempfile::TempDir,
        data: DataDir,
        library: ModLibrary,
    }

    impl Setup {
        /// All mods start enabled. An ID can be shared or empty.
        fn new(mods: &[(&str, &str)]) -> Self {
            let tmp = tempfile::tempdir().unwrap();
            fs::write(tmp.path().join("StardewValley"), "").unwrap();
            let data = DataDir::open(tmp.path().join("data")).unwrap();
            let game = GameDir::locate(tmp.path()).unwrap();
            let library = ModLibrary::open(&game, &data).unwrap();
            let setup = Self { tmp, data, library };
            for (folder, id) in mods {
                setup.add(&setup.tmp.path().join("Mods").join(folder), id);
            }
            setup
        }

        fn add(&self, dir: &Path, id: &str) {
            fs::create_dir_all(dir).unwrap();
            let id = match id {
                "" => String::new(),
                id => format!(r#", "UniqueID": "{id}""#),
            };
            let manifest = format!(r#"{{"Name": "x", "Version": "1.0"{id}}}"#);
            fs::write(dir.join("manifest.json"), manifest).unwrap();
        }

        fn set(&self, folder: &str, enabled: bool) {
            let scan = self.library.scan().unwrap();
            let mut mods = scan.mods.iter();
            let found = mods.find(|m| m.id.relative == Path::new(folder)).unwrap();
            self.library.set_enabled(&found.id, enabled).unwrap();
        }

        fn enabled(&self) -> Vec<String> {
            let scan = self.library.scan().unwrap();
            let enabled = scan.mods.iter().filter(|m| m.is_enabled());
            let folders = enabled.map(|m| m.id.relative.to_string_lossy().replace('\\', "/"));
            folders.collect()
        }

        fn create(&self, name: &str) -> Result<Profiles> {
            Profiles::create(&self.data, &self.library, name)
        }

        fn switch(&self, name: &str) -> Result<Profiles> {
            Profiles::switch(&self.data, &self.library, name)
        }
    }

    #[test]
    fn each_profile_keeps_its_own_changes() {
        let setup = Setup::new(&[("A", "me.a"), ("B", "me.b"), ("Group/C", "")]);
        let profiles = setup.create(" Few ").unwrap();
        assert_eq!(profiles.active(), "Few");
        assert_eq!(profiles.names().collect::<Vec<_>>(), ["Default", "Few"]);
        assert_eq!(setup.enabled(), ["A", "B", "Group/C"], "starts as a copy");

        setup.set("A", false);
        setup.set("Group/C", false);
        setup.switch("Default").unwrap();
        assert_eq!(setup.enabled(), ["A", "B", "Group/C"]);
        setup.set("B", false);
        setup.switch("Few").unwrap();
        assert_eq!(setup.enabled(), ["B"]);
        setup.switch("Default").unwrap();
        assert_eq!(setup.enabled(), ["A", "Group/C"]);
        assert_eq!(Profiles::load(&setup.data).unwrap().active(), "Default");
    }

    #[test]
    fn follows_mods_that_moved_and_skips_missing_ones() {
        let setup = Setup::new(&[("A 1.0", "me.a"), ("B", "me.b")]);
        setup.create("Empty").unwrap();
        setup.set("A 1.0", false);
        setup.set("B", false);
        let disabled = setup.data.disabled_mods_dir();
        fs::rename(disabled.join("A 1.0"), disabled.join("A 2.0")).unwrap();
        fs::remove_dir_all(disabled.join("B")).unwrap();
        setup.add(&disabled.join("New"), "me.new");
        setup.switch("Default").unwrap();
        assert_eq!(setup.enabled(), ["A 2.0"]);
    }

    #[test]
    fn picks_the_same_copy_of_a_mod() {
        let setup = Setup::new(&[("Old", "me.a"), ("New", "me.a")]);
        setup.set("New", false);
        setup.create("Other").unwrap();
        setup.set("Old", false);
        setup.set("New", true);
        setup.switch("Default").unwrap();
        assert_eq!(setup.enabled(), ["Old"]);
        setup.switch("Other").unwrap();
        assert_eq!(setup.enabled(), ["New"]);
    }

    #[test]
    fn a_failed_switch_changes_nothing() {
        let setup = Setup::new(&[("A", "me.a"), ("B", "me.b"), ("C", "me.c")]);
        setup.create("Few").unwrap();
        setup.set("A", false);
        setup.set("B", false);
        // Something without a manifest is in the way of B.
        fs::create_dir(setup.tmp.path().join("Mods/B")).unwrap();
        assert!(setup.switch("Default").is_err());
        assert_eq!(setup.enabled(), ["C"]);
        assert_eq!(Profiles::load(&setup.data).unwrap().active(), "Few");
    }

    #[test]
    fn manages_names() {
        let setup = Setup::new(&[]);
        assert!(setup.create("  ").is_err());
        assert!(setup.create("default").is_err());
        setup.create("Few").unwrap();
        assert!(Profiles::rename(&setup.data, "Few", "DEFAULT").is_err());
        let renamed = Profiles::rename(&setup.data, "Few", "few").unwrap();
        assert_eq!(renamed.active(), "few");
        assert!(setup.switch("Gone").is_err());

        let after = Profiles::delete(&setup.data, "few").unwrap();
        assert_eq!(after.names().count(), 2, "it's active");
        let after = Profiles::delete(&setup.data, "Default").unwrap();
        assert_eq!(after.names().collect::<Vec<_>>(), ["few"]);
    }

    #[test]
    fn never_replaces_a_file_it_cannot_read() {
        let setup = Setup::new(&[]);
        fs::write(setup.data.profiles_file(), "{oops").unwrap();
        assert!(setup.create("Few").is_err());
        let left = fs::read_to_string(setup.data.profiles_file()).unwrap();
        assert_eq!(left, "{oops");
    }
}
