//! Importing mods from zip files and exporting them again.

use crate::{
    Error, Location, Manifest, Mod, ModId, ModLibrary, Result,
    error::IoContext,
    fs_util::{is_taken, move_dir, move_to_trash, staging_dir},
    library::{is_manifest, scan_root},
    version::{is_update, precedence},
};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// What came of importing a zip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Import {
    /// The mods that are installed now, both new and replaced ones.
    Done(Vec<ModId>),
    /// Nothing was changed, because this would replace mods with the same or
    /// an older version.
    NotNewer(Vec<Replacement>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    pub name: String,
    pub installed: String,
    pub incoming: String,
}

/// A folder to move into place, and the mod it replaces.
struct Step {
    from: PathBuf,
    to: PathBuf,
    replaces: Option<Replaces>,
}

struct Replaces {
    old: Mod,
    new: Manifest,
}

impl ModLibrary {
    /// Installs every mod in a zip, or none of them if anything goes wrong.
    ///
    /// Mods that are already installed are replaced where they are, enabled or
    /// not. They keep their `config.json`, and the old version goes to the
    /// trash.
    pub fn import_zip(&self, zip_path: &Path, allow_older: bool) -> Result<Import> {
        self.import_with(zip_path, allow_older, move_to_trash)
    }

    fn import_with(
        &self,
        zip_path: &Path,
        allow_older: bool,
        trash: impl FnOnce(&Path) -> std::result::Result<(), trash::Error>,
    ) -> Result<Import> {
        let zip_error = |source| Error::Zip {
            path: zip_path.to_path_buf(),
            source,
        };
        let file = File::open(zip_path).context("open", zip_path)?;
        let mut archive = ZipArchive::new(BufReader::new(file)).map_err(zip_error)?;

        // Staging on the same drive means installing is only a rename.
        let staging = staging_dir(&self.mods_dir)?;
        let contents = staging.path().join("contents");
        fs::create_dir(&contents).context("create", &contents)?;
        archive.extract(&contents).map_err(zip_error)?;
        wrap_single_mod(&contents, zip_path)?;

        let mut incoming = scan_root(&contents, Location::Enabled)?.mods;
        // Systems list folders in different orders.
        incoming.sort_by(|a, b| a.id.relative.cmp(&b.id.relative));
        if incoming.is_empty() {
            return Err(Error::NoModsInArchive(zip_path.to_path_buf()));
        }
        let (steps, ids) = self.plan(&contents, incoming)?;
        if !allow_older && let Some(replacements) = not_newer(&steps) {
            return Ok(Import::NotNewer(replacements));
        }
        self.carry_out(&steps, staging, trash)?;
        Ok(Import::Done(ids))
    }

    /// Decides where everything goes, without changing anything yet.
    fn plan(&self, contents: &Path, incoming: Vec<Mod>) -> Result<(Vec<Step>, Vec<ModId>)> {
        let installed = self.scan()?.mods;
        let find_old = |new: &Mod| -> Result<Option<Mod>> {
            let Some(id) = unique_id(new) else {
                return Ok(None);
            };
            let is_same = |m: &&Mod| unique_id(m).as_ref() == Some(&id);
            let mut copies = installed.iter().filter(is_same);
            let old = copies.next().cloned();
            if copies.next().is_some() {
                return Err(Error::SeveralInstalled(new.manifest.name.clone()));
            }
            if old.is_some() && incoming.iter().filter(is_same).count() > 1 {
                return Err(Error::SeveralInArchive(new.manifest.name.clone()));
            }
            Ok(old)
        };

        // Mods in the same top-level folder belong together.
        let mut groups = BTreeMap::<PathBuf, Vec<(&Mod, Option<Mod>)>>::new();
        for new in &incoming {
            let top = new.id.relative.iter().next().unwrap_or_default();
            let group = groups.entry(top.into()).or_default();
            group.push((new, find_old(new)?));
        }

        let (mut steps, mut ids) = (vec![], vec![]);
        for (top, mods) in groups {
            let locations: Vec<_> = mods
                .iter()
                .filter_map(|(_, old)| Some(old.as_ref()?.id.location))
                .collect();
            if locations.is_empty() {
                // All new, so other files in the folder can come along.
                self.check_free(&top)?;
                steps.push(Step {
                    from: contents.join(&top),
                    to: self.mods_dir.join(&top),
                    replaces: None,
                });
                ids.extend(mods.into_iter().map(|(new, _)| new.id.clone()));
                continue;
            }
            // Parts that were added to a mod are only enabled if it is.
            let location = if locations.contains(&Location::Enabled) {
                Location::Enabled
            } else {
                Location::Disabled
            };
            for (new, old) in mods {
                let id = match &old {
                    Some(old) => old.id.clone(),
                    None => {
                        self.check_free(&new.id.relative)?;
                        ModId {
                            location,
                            relative: new.id.relative.clone(),
                        }
                    }
                };
                steps.push(Step {
                    from: contents.join(&new.id.relative),
                    to: self.path_of(&id),
                    replaces: old.map(|old| Replaces {
                        old,
                        new: new.manifest.clone(),
                    }),
                });
                ids.push(id);
            }
        }
        Ok((steps, ids))
    }

    fn check_free(&self, relative: &Path) -> Result<()> {
        let roots = [&self.mods_dir, &self.disabled_dir];
        if roots.iter().any(|root| is_taken(&root.join(relative))) {
            return Err(Error::AlreadyInstalled(relative.display().to_string()));
        }
        Ok(())
    }

    fn carry_out(
        &self,
        steps: &[Step],
        staging: TempDir,
        trash: impl FnOnce(&Path) -> std::result::Result<(), trash::Error>,
    ) -> Result<()> {
        for step in steps {
            let config = step.to.join("config.json");
            if step.replaces.is_some() && config.is_file() {
                let kept = step.from.join("config.json");
                // It may be read-only.
                let _ = fs::remove_file(&kept);
                fs::copy(&config, &kept).context("copy", config)?;
            }
        }

        let backup = staging.path().join("Replaced mods");
        fs::create_dir(&backup).context("create", &backup)?;
        let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
        let mut backups = vec![];
        let result = (|| {
            for step in steps {
                if let Some(Replaces { old, .. }) = &step.replaces {
                    let kept = backup.join(backup_name(old, backups.len()));
                    move_dir(&step.to, &kept)?;
                    moved.push((step.to.clone(), kept.clone()));
                    backups.push(kept);
                }
                move_dir(&step.from, &step.to)?;
                moved.push((step.from.clone(), step.to.clone()));
            }
            // As one item, since what's in the trash can't be taken back.
            let path = match &backups[..] {
                [] => return Ok(()),
                [only] => only,
                _ => &backup,
            };
            trash(path).map_err(|source| Error::Trash {
                path: path.clone(),
                source,
            })
        })();
        if result.is_err() {
            let mut undone = true;
            for (from, to) in moved.iter().rev() {
                undone &= move_dir(to, from).is_ok();
            }
            if !undone {
                // Dropping this would delete the only copy of a mod.
                let _ = staging.keep();
            }
        }
        result
    }

    /// Writes mods to a zip that [`Self::import_zip`] can read. An existing
    /// file is only replaced once the new one is complete.
    pub fn export_zip(&self, ids: &[ModId], zip_path: &Path) -> Result<()> {
        let zip_error = |source| Error::Zip {
            path: zip_path.to_path_buf(),
            source,
        };
        let folder = match zip_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent,
            _ => Path::new("."),
        };
        let builder = tempfile::Builder::new();
        #[cfg(unix)]
        let builder = {
            // Temporary files are private by default, but this one is kept.
            use std::os::unix::fs::PermissionsExt;
            let mut builder = builder;
            builder.permissions(fs::Permissions::from_mode(0o666));
            builder
        };
        let mut output = builder.tempfile_in(folder).context("write to", folder)?;

        let mut writer = ZipWriter::new(BufWriter::new(output.as_file_mut()));
        for id in ids {
            add_dir(
                &mut writer,
                &self.path_of(id),
                id.relative_path(),
                &zip_error,
            )?;
        }
        let mut buffer = writer.finish().map_err(zip_error)?;
        buffer.flush().context("write to", zip_path)?;
        drop(buffer);
        output
            .persist(zip_path)
            .map_err(|e| e.error)
            .context("write to", zip_path)?;
        Ok(())
    }
}

fn unique_id(m: &Mod) -> Option<String> {
    let id = m.manifest.unique_id.as_deref()?.trim().to_lowercase();
    (!id.is_empty()).then_some(id)
}

/// Recognisable in the trash. Mods in groups can share a folder name.
fn backup_name(old: &Mod, taken: usize) -> String {
    let folder = old.id.relative.file_name().unwrap_or_default();
    let version = old.manifest.version.trim();
    let version = version.replace(|c: char| !(c.is_alphanumeric() || ".-+".contains(c)), "_");
    let number = match taken {
        0 => String::new(),
        n => format!(" ({})", n + 1),
    };
    format!("{} {version}{number}", folder.display())
}

/// Lists all replacements if any mod would get older, or if none would get
/// newer. Often only some of the mods in a pack get a new version number.
fn not_newer(steps: &[Step]) -> Option<Vec<Replacement>> {
    let mut replacements = vec![];
    let (mut any_newer, mut any_older) = (false, false);
    for step in steps {
        let Some(Replaces { old, new }) = &step.replaces else {
            any_newer = true;
            continue;
        };
        let (installed, incoming) = (&old.manifest.version, &new.version);
        let release = precedence(installed).filter(|(_, is_release)| *is_release);
        let is_same = installed.trim() == incoming.trim()
            || (release.is_some() && release == precedence(incoming));
        if !is_same {
            let is_newer = is_update(installed, incoming);
            any_newer |= is_newer;
            any_older |= !is_newer;
        }
        replacements.push(Replacement {
            name: new.name.clone(),
            installed: installed.clone(),
            incoming: incoming.clone(),
        });
    }
    let should_ask = any_older || !any_newer;
    should_ask.then_some(replacements)
}

/// Gives a mod that isn't in a folder of its own one named after the zip.
fn wrap_single_mod(contents: &Path, zip_path: &Path) -> Result<()> {
    let mut entries = fs::read_dir(contents).context("read", contents)?;
    let is_single = entries.any(|entry| entry.is_ok_and(|entry| is_manifest(&entry.path())));
    if !is_single {
        return Ok(());
    }
    let stem = zip_path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match stem.trim_start_matches('.') {
        "" => "Imported mod",
        name => name,
    };
    let unwrapped = contents.with_file_name("unwrapped");
    fs::rename(contents, &unwrapped).context("move", contents)?;
    fs::create_dir(contents).context("create", contents)?;
    fs::rename(&unwrapped, contents.join(name)).context("move", unwrapped)
}

pub(crate) fn add_dir<W: Write + io::Seek>(
    writer: &mut ZipWriter<W>,
    dir: &Path,
    name: &Path,
    zip_error: &impl Fn(zip::result::ZipError) -> Error,
) -> Result<()> {
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    writer
        .add_directory_from_path(name, options)
        .map_err(zip_error)?;
    for entry in fs::read_dir(dir).context("read", dir)? {
        let entry = entry.context("read", dir)?;
        let (path, name) = (entry.path(), name.join(entry.file_name()));
        if path.is_dir() {
            add_dir(writer, &path, &name, zip_error)?;
        } else {
            let mut file = File::open(&path).context("open", &path)?;
            let size = file.metadata().context("read", &path)?.len();
            let options = options.large_file(size >= u64::from(u32::MAX));
            writer
                .start_file_from_path(&name, options)
                .map_err(zip_error)?;
            io::copy(&mut file, writer).context("export", &path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataDir, GameDir};
    use std::cell::RefCell;

    struct Fixture {
        tmp: TempDir,
        library: ModLibrary,
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            fs::write(tmp.path().join("StardewValley"), "").unwrap();
            let data = DataDir::open(tmp.path().join("data")).unwrap();
            let game = GameDir::locate(tmp.path()).unwrap();
            let library = ModLibrary::open(&game, &data).unwrap();
            Self { tmp, library }
        }

        fn add(&self, location: Location, folder: &str, id: &str, version: &str) {
            let dir = self.library.root(location).join(folder);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("manifest.json"), manifest(id, version)).unwrap();
            fs::write(dir.join("config.json"), "mine").unwrap();
            fs::write(dir.join("old.dll"), "").unwrap();
        }

        /// Imports a zip of mods, given as folder, ID and version. Returns
        /// what went to the trash.
        fn import(
            &self,
            mods: &[(&str, &str, &str)],
            allow_older: bool,
        ) -> (Result<Import>, Vec<String>) {
            let path = self.tmp.path().join("Mod-1-2.zip");
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            for (folder, id, version) in mods {
                for (name, body) in [
                    ("manifest.json", manifest(id, version).as_str()),
                    ("config.json", "default"),
                    ("new.dll", ""),
                ] {
                    let name = Path::new(folder).join(name);
                    zip.start_file_from_path(name, SimpleFileOptions::default())
                        .unwrap();
                    zip.write_all(body.as_bytes()).unwrap();
                }
            }
            zip.finish().unwrap();
            let trashed = RefCell::new(vec![]);
            let result = self.library.import_with(&path, allow_older, |path| {
                let mut names = vec![path.file_name().unwrap().display().to_string()];
                if !path.join("manifest.json").exists() {
                    names = fs::read_dir(path)
                        .unwrap()
                        .map(|entry| entry.unwrap().file_name().display().to_string())
                        .collect();
                    names.sort();
                }
                trashed.replace(names);
                fs::remove_dir_all(path).unwrap();
                Ok(())
            });
            (result, trashed.into_inner())
        }

        /// Where every mod is, whether it's enabled, and its version.
        fn mods(&self) -> Vec<(String, bool, String)> {
            let mods = self.library.scan().unwrap().mods.into_iter();
            let mut mods: Vec<_> = mods
                .map(|m| {
                    let path = m.id.relative.display().to_string().replace('\\', "/");
                    (path, m.is_enabled(), m.manifest.version)
                })
                .collect();
            mods.sort();
            mods
        }

        fn assert_mods(&self, expected: &[(&str, bool, &str)]) {
            let mods = self.mods();
            let mods: Vec<_> = mods
                .iter()
                .map(|(path, enabled, version)| (path.as_str(), *enabled, version.as_str()))
                .collect();
            assert_eq!(mods, expected);
            let mut left = fs::read_dir(&self.library.mods_dir).unwrap();
            let is_hidden = |name: String| name.starts_with('.');
            assert!(!left.any(|e| is_hidden(e.unwrap().file_name().display().to_string())));
        }
    }

    fn manifest(id: &str, version: &str) -> String {
        format!(r#"{{"Name": "{id}", "Version": "{version}", "UniqueID": "{id}"}}"#)
    }

    use Location::{Disabled, Enabled};

    #[test]
    fn replaces_a_mod_where_it_is() {
        for location in [Enabled, Disabled] {
            let f = Fixture::new();
            f.add(location, "Tools/My mod", "Me.Mod", "1.0");
            let (result, trashed) = f.import(&[("", "me.mod", "1.1")], false);
            let Import::Done(ids) = result.unwrap() else {
                panic!("asked about a newer version")
            };
            assert_eq!(trashed, ["My mod 1.0"]);
            f.assert_mods(&[("Tools/My mod", location == Enabled, "1.1")]);

            let folder = f.library.path_of(&ids[0]);
            assert_eq!(
                fs::read_to_string(folder.join("config.json")).unwrap(),
                "mine"
            );
            assert!(folder.join("new.dll").exists());
            assert!(!folder.join("old.dll").exists());
        }
    }

    #[test]
    fn asks_before_replacing_with_the_same_or_an_older_version() {
        let f = Fixture::new();
        f.add(Enabled, "A", "a", "1.1.0");
        for version in ["1.1", "1.0", "1.1.0-beta"] {
            let (result, trashed) = f.import(&[("A", "a", version)], false);
            let Import::NotNewer(replacements) = result.unwrap() else {
                panic!("replaced with {version}")
            };
            assert_eq!(replacements[0].incoming, version);
            assert_eq!(trashed, [""; 0]);
            f.assert_mods(&[("A", true, "1.1.0")]);
        }
        f.import(&[("A", "a", "1.0")], true).0.unwrap();
        f.assert_mods(&[("A", true, "1.0")]);
    }

    #[test]
    fn updates_packs_as_a_whole() {
        let f = Fixture::new();
        f.add(Disabled, "Pack/code", "code", "1.0");
        f.add(Disabled, "Pack/art", "art", "1.0");
        let new = [
            ("Pack/code", "code", "2.0"),
            ("Pack/art", "art", "1.0"),
            ("Pack/extra", "extra", "1.0"),
        ];
        let (result, trashed) = f.import(&new, false);
        assert!(matches!(result.unwrap(), Import::Done(ids) if ids.len() == 3));
        assert_eq!(trashed, ["art 1.0", "code 1.0 (2)"]);
        f.assert_mods(&[
            ("Pack/art", false, "1.0"),
            ("Pack/code", false, "2.0"),
            ("Pack/extra", false, "1.0"),
        ]);
        let (result, _) = f.import(
            &[("Pack/code", "code", "3.0"), ("Pack/art", "art", "0.9")],
            false,
        );
        assert!(matches!(result.unwrap(), Import::NotNewer(r) if r.len() == 2));
    }

    #[test]
    fn refuses_when_it_is_unclear_what_to_replace() {
        let f = Fixture::new();
        f.add(Enabled, "A", "a", "1.0");
        let (result, _) = f.import(&[("x", "a", "2.0"), ("y", "A", "2.0")], false);
        assert!(matches!(result, Err(Error::SeveralInArchive(_))));
        let (result, _) = f.import(&[("A", "other", "2.0")], true);
        assert!(matches!(result, Err(Error::AlreadyInstalled(_))));
        f.add(Disabled, "B", "a", "1.0");
        let (result, _) = f.import(&[("A", "a", "2.0")], false);
        assert!(matches!(result, Err(Error::SeveralInstalled(_))));
        f.assert_mods(&[("A", true, "1.0"), ("B", false, "1.0")]);
    }

    #[test]
    fn puts_everything_back_if_the_trash_fails() {
        let f = Fixture::new();
        f.add(Enabled, "A", "a", "1.0");
        f.add(Disabled, "B", "b", "1.0");
        f.import(&[("Z", "z", "1")], false).0.unwrap();
        let zip = f.tmp.path().join("Mod-1-2.zip");
        let mut writer = ZipWriter::new(File::create(&zip).unwrap());
        for (folder, id) in [("A", "a"), ("B", "b"), ("C", "c")] {
            writer
                .start_file(
                    format!("{folder}/manifest.json"),
                    SimpleFileOptions::default(),
                )
                .unwrap();
            writer.write_all(manifest(id, "2.0").as_bytes()).unwrap();
        }
        writer.finish().unwrap();

        let result = f.library.import_with(&zip, false, |_| {
            Err(trash::Error::Unknown {
                description: "no trash".into(),
            })
        });
        assert!(matches!(result, Err(Error::Trash { .. })));
        f.assert_mods(&[("A", true, "1.0"), ("B", false, "1.0"), ("Z", true, "1")]);
        assert!(f.library.mods_dir.join("A/old.dll").exists());
    }
}
