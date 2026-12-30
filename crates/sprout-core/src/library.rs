use crate::{
    DataDir, Error, GameDir, Manifest, Result, Smapi,
    error::IoContext,
    fs_util::{is_taken, move_dir},
};
use std::{
    fs,
    path::{Path, PathBuf},
};

/// Deep enough for any real mod pack, and stops symlink loops.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Location {
    Enabled,
    Disabled,
}

/// Identifies a mod by where it is. Unlike a list position, this can't come to
/// mean a different mod when the list changes.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ModId {
    location: Location,
    relative: PathBuf,
}

impl ModId {
    pub fn location(&self) -> Location {
        self.location
    }

    /// The mod's folder, relative to the enabled or disabled folder.
    pub fn relative_path(&self) -> &Path {
        &self.relative
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mod {
    pub id: ModId,
    pub manifest: Manifest,
}

impl Mod {
    pub fn is_enabled(&self) -> bool {
        self.id.location == Location::Enabled
    }
}

/// A folder that couldn't be read as a mod.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub path: PathBuf,
    /// Shown after the path, like a log message.
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    pub mods: Vec<Mod>,
    pub problems: Vec<Problem>,
    pub smapi: Option<Smapi>,
}

/// The enabled and disabled mods of one game install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModLibrary {
    pub(crate) mods_dir: PathBuf,
    pub(crate) disabled_dir: PathBuf,
}

impl ModLibrary {
    pub fn open(game: &GameDir, data: &DataDir) -> Result<Self> {
        let library = Self {
            mods_dir: game.mods_dir(),
            disabled_dir: data.disabled_mods_dir(),
        };
        // The game only comes with a `Mods` folder once SMAPI is installed.
        for dir in [&library.mods_dir, &library.disabled_dir] {
            fs::create_dir_all(dir).context("create", dir)?;
        }
        Ok(library)
    }

    pub fn path_of(&self, id: &ModId) -> PathBuf {
        self.root(id.location).join(&id.relative)
    }

    fn root(&self, location: Location) -> &Path {
        match location {
            Location::Enabled => &self.mods_dir,
            Location::Disabled => &self.disabled_dir,
        }
    }

    /// Finds SMAPI and all mods, sorted by name.
    pub fn scan(&self) -> Result<Scan> {
        let mut scan = Scan {
            smapi: self.mods_dir.parent().and_then(Smapi::find),
            ..Scan::default()
        };
        for location in [Location::Enabled, Location::Disabled] {
            let found = scan_root(self.root(location), location)?;
            scan.mods.extend(found.mods);
            scan.problems.extend(found.problems);
        }
        scan.mods.sort_by_cached_key(|m| {
            (
                m.manifest.name.to_lowercase(),
                m.id.relative.clone(),
                m.id.location,
            )
        });
        scan.problems.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(scan)
    }

    /// Returns the mod's new ID. Does nothing if the mod is already in the
    /// requested state.
    pub fn set_enabled(&self, id: &ModId, enabled: bool) -> Result<ModId> {
        let target = if enabled {
            Location::Enabled
        } else {
            Location::Disabled
        };
        if id.location == target {
            return Ok(id.clone());
        }
        move_dir(&self.path_of(id), &self.root(target).join(&id.relative))?;
        self.prune_empty_groups(id);
        Ok(ModId {
            location: target,
            relative: id.relative.clone(),
        })
    }

    /// Moves a mod to the system trash, so it can be recovered.
    pub fn trash(&self, id: &ModId) -> Result<()> {
        self.remove_with(id, |path| {
            #[allow(unused_mut)]
            let mut context = trash::TrashContext::new();
            #[cfg(target_os = "macos")]
            {
                // The default asks for permission to control Finder.
                use trash::macos::{DeleteMethod, TrashContextExtMacos};
                context.set_delete_method(DeleteMethod::NsFileManager);
            }
            context.delete(path)
        })
    }

    fn remove_with(
        &self,
        id: &ModId,
        remove: impl FnOnce(&Path) -> std::result::Result<(), trash::Error>,
    ) -> Result<()> {
        let path = self.path_of(id);
        if !is_taken(&path) {
            let missing = std::io::Error::from(std::io::ErrorKind::NotFound);
            return Err(missing).context("find", path);
        }
        remove(&path).map_err(|source| Error::Trash { path, source })?;
        self.prune_empty_groups(id);
        Ok(())
    }

    /// Removes group folders that a mod's departure left empty.
    fn prune_empty_groups(&self, id: &ModId) {
        let groups = id.relative.ancestors().skip(1);
        for group in groups.take_while(|group| !group.as_os_str().is_empty()) {
            // `remove_dir` refuses to remove a folder that isn't empty.
            if fs::remove_dir(self.root(id.location).join(group)).is_err() {
                break;
            }
        }
    }
}

/// Finds mods the way SMAPI does: a folder with a manifest is a mod, any other
/// folder is searched further, and folders starting with a dot are ignored.
pub(crate) fn scan_root(root: &Path, location: Location) -> Result<Scan> {
    let mut scan = Scan::default();
    for path in entries(root).context("read", root)? {
        scan_dir(root, &path, location, 1, &mut scan);
    }
    Ok(scan)
}

fn scan_dir(root: &Path, dir: &Path, location: Location, depth: usize, scan: &mut Scan) {
    let hidden = dir
        .file_name()
        .is_none_or(|name| name.to_string_lossy().starts_with('.'));
    if hidden || depth > MAX_DEPTH || !dir.is_dir() {
        return;
    }
    let mut problem = |message: String| {
        scan.problems.push(Problem {
            path: dir.to_path_buf(),
            message,
        });
    };
    let children = match entries(dir) {
        Ok(children) => children,
        Err(e) => return problem(format!("can't read folder: {e}")),
    };
    let Some(manifest) = children.iter().find(|path| is_manifest(path)) else {
        for child in &children {
            scan_dir(root, child, location, depth + 1, scan);
        }
        return;
    };
    let parsed = fs::read_to_string(manifest)
        .map_err(|e| format!("can't read manifest: {e}"))
        .and_then(|text| Manifest::parse(&text).map_err(|e| e.to_string()));
    match parsed {
        Ok(manifest) => scan.mods.push(Mod {
            id: ModId {
                location,
                relative: dir.strip_prefix(root).unwrap_or(dir).to_path_buf(),
            },
            manifest,
        }),
        Err(message) => problem(message),
    }
}

pub(crate) fn is_manifest(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("manifest.json"))
        && path.is_file()
}

fn entries(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    fs::read_dir(dir)?.map(|e| Ok(e?.path())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_exactly_the_requested_mods() {
        let tmp = tempfile::tempdir().unwrap();
        let library = ModLibrary {
            mods_dir: tmp.path().join("Mods"),
            disabled_dir: tmp.path().join("disabled"),
        };
        fs::create_dir(&library.disabled_dir).unwrap();
        for name in ["A", "B", "C", "D", "Group/E"] {
            let dir = library.mods_dir.join(name);
            fs::create_dir_all(&dir).unwrap();
            let manifest = format!(r#"{{"Name": "{name}", "Version": "1"}}"#);
            fs::write(dir.join("manifest.json"), manifest).unwrap();
        }
        let mods = library.scan().unwrap().mods;
        for wanted in ["A", "B", "Group/E"] {
            let found = mods.iter().find(|m| m.manifest.name == wanted).unwrap();
            // Real trash isn't touched by tests.
            library
                .remove_with(&found.id, |path| {
                    fs::remove_dir_all(path).unwrap();
                    Ok(())
                })
                .unwrap();
        }

        let left = library.scan().unwrap().mods;
        let left: Vec<_> = left.iter().map(|m| m.manifest.name.as_str()).collect();
        assert_eq!(left, ["C", "D"]);
        assert!(!library.mods_dir.join("Group").exists());
        assert!(library.trash(&mods[0].id).is_err(), "A is already gone");
    }
}
