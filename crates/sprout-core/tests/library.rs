use sprout_core::{DataDir, Error, GameDir, Mod, ModLibrary};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use zip::{ZipWriter, write::SimpleFileOptions};

struct Fixture {
    tmp: TempDir,
    library: ModLibrary,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path().join("game");
        fs::create_dir_all(game.join("Mods")).unwrap();
        fs::write(game.join("StardewValley"), "").unwrap();
        let data = DataDir::open(tmp.path().join("data")).unwrap();
        let library = ModLibrary::open(&GameDir::locate(&game).unwrap(), &data).unwrap();
        Self { tmp, library }
    }

    fn mods(&self) -> PathBuf {
        self.tmp.path().join("game/Mods")
    }

    fn disabled(&self) -> PathBuf {
        self.tmp.path().join("data/disabled")
    }

    fn find(&self, name: &str) -> Mod {
        let mods = self.library.scan().unwrap().mods;
        mods.into_iter().find(|m| m.manifest.name == name).unwrap()
    }

    fn names(&self) -> Vec<String> {
        let mods = self.library.scan().unwrap().mods;
        mods.into_iter().map(|m| m.manifest.name).collect()
    }

    fn zip(&self, file: &str, entries: &[(&str, &str)]) -> PathBuf {
        let path = self.tmp.path().join(file);
        let mut zip = ZipWriter::new(File::create(&path).unwrap());
        for (name, body) in entries {
            zip.start_file(*name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        path
    }
}

fn manifest(name: &str) -> String {
    format!(r#"{{"Name": "{name}", "Version": "1.0.0"}}"#)
}

fn add_mod(root: &Path, folder: &str, name: &str) {
    fs::create_dir_all(root.join(folder)).unwrap();
    fs::write(root.join(folder).join("manifest.json"), manifest(name)).unwrap();
}

#[test]
fn scan_finds_grouped_mods_and_reports_broken_ones() {
    let f = Fixture::new();
    add_mod(&f.mods(), "Expanded/[CP] Expanded", "nested");
    add_mod(&f.mods(), "plain", "Plain");
    add_mod(&f.mods(), "plain/bundled", "inside another mod");
    add_mod(&f.mods(), ".hidden", "hidden");
    add_mod(&f.disabled(), "off", "Off");
    fs::create_dir(f.mods().join("broken")).unwrap();
    fs::write(f.mods().join("broken/manifest.json"), "{oops").unwrap();

    let scan = f.library.scan().unwrap();
    assert_eq!(f.names(), ["nested", "Off", "Plain"]);
    assert!(f.find("Plain").is_enabled());
    assert!(!f.find("Off").is_enabled());
    assert_eq!(scan.problems.len(), 1);
    assert_eq!(scan.problems[0].path, f.mods().join("broken"));
}

#[test]
fn disabling_and_enabling_round_trips_a_grouped_mod() {
    let f = Fixture::new();
    add_mod(&f.mods(), "Group/inner", "Inner");
    let before = f.find("Inner");

    let id = f.library.set_enabled(&before.id, false).unwrap();
    assert_eq!(id, f.find("Inner").id);
    assert!(!f.mods().join("Group").exists());
    assert!(f.disabled().join("Group/inner/manifest.json").exists());

    f.library.set_enabled(&f.find("Inner").id, true).unwrap();
    assert_eq!(f.find("Inner"), before);
    assert!(!f.disabled().join("Group").exists());
}

#[test]
fn disabling_never_replaces_an_existing_mod() {
    let f = Fixture::new();
    add_mod(&f.mods(), "X", "new");
    add_mod(&f.disabled(), "X", "old");

    let result = f.library.set_enabled(&f.find("new").id, false);
    assert!(matches!(result, Err(Error::AlreadyExists(_))));
    assert!(f.find("new").is_enabled());
    assert!(!f.find("old").is_enabled());
}

#[test]
fn exported_mods_can_be_imported_again() {
    let f = Fixture::new();
    add_mod(&f.mods(), "Group/inner", "Inner");
    add_mod(&f.disabled(), "off", "Off");
    fs::create_dir(f.mods().join("Group/inner/assets")).unwrap();
    fs::write(f.mods().join("Group/inner/assets/a.txt"), "hello").unwrap();
    let zip = f.tmp.path().join("export.zip");
    f.library
        .export_zip(&[f.find("Inner").id, f.find("Off").id], &zip)
        .unwrap();

    let other = Fixture::new();
    other.library.import_zip(&zip, false).unwrap();
    assert_eq!(other.names(), ["Inner", "Off"]);
    let asset = other.mods().join("Group/inner/assets/a.txt");
    assert_eq!(fs::read_to_string(asset).unwrap(), "hello");
}

#[test]
fn import_is_all_or_nothing() {
    let f = Fixture::new();
    add_mod(&f.disabled(), "B", "Existing");
    let (a, b) = (manifest("A"), manifest("B"));
    let zip = f.zip(
        "two.zip",
        &[("A/manifest.json", &a), ("B/manifest.json", &b)],
    );

    let result = f.library.import_zip(&zip, false);
    assert!(matches!(result, Err(Error::AlreadyInstalled(name)) if name == "B"));
    assert_eq!(f.names(), ["Existing"]);
    assert_eq!(fs::read_dir(f.mods()).unwrap().count(), 0, "no leftovers");
}

#[test]
fn import_handles_unwrapped_and_unrelated_zips() {
    let f = Fixture::new();
    let solo = f.zip("Solo.zip", &[("manifest.json", &manifest("Solo"))]);
    f.library.import_zip(&solo, false).unwrap();
    assert!(f.mods().join("Solo/manifest.json").exists());

    let photos = f.zip("photos.zip", &[("cat.png", "meow")]);
    let result = f.library.import_zip(&photos, false);
    assert!(matches!(result, Err(Error::NoModsInArchive(_))));

    let escape = f.zip(
        "bad.zip",
        &[("../../evil/manifest.json", &manifest("Evil"))],
    );
    assert!(f.library.import_zip(&escape, false).is_err());
    assert!(!f.tmp.path().join("evil").exists());
    assert_eq!(f.names(), ["Solo"]);
}

#[test]
fn failed_export_keeps_the_previous_file() {
    let f = Fixture::new();
    add_mod(&f.mods(), "A", "A");
    let id = f.find("A").id;
    let zip = f.tmp.path().join("out.zip");
    fs::write(&zip, "previous").unwrap();
    fs::remove_dir_all(f.mods().join("A")).unwrap();

    assert!(f.library.export_zip(&[id], &zip).is_err());
    assert_eq!(fs::read_to_string(&zip).unwrap(), "previous");
}

/// Run with `SPROUT_OTHER_DRIVE=/path/on/another/drive cargo test -- --ignored`.
#[test]
#[ignore = "needs a second drive"]
fn mods_can_move_between_drives() {
    let drive = std::env::var("SPROUT_OTHER_DRIVE").unwrap();
    let other = tempfile::tempdir_in(drive).unwrap();
    let f = Fixture::new();
    let data = DataDir::open(other.path()).unwrap();
    let game = GameDir::locate(&f.tmp.path().join("game")).unwrap();
    let library = ModLibrary::open(&game, &data).unwrap();
    add_mod(&f.mods(), "A", "A");

    library
        .set_enabled(&library.scan().unwrap().mods[0].id, false)
        .unwrap();
    assert!(!f.mods().join("A").exists());
    assert!(other.path().join("disabled/A/manifest.json").exists());

    library
        .set_enabled(&library.scan().unwrap().mods[0].id, true)
        .unwrap();
    assert!(f.mods().join("A/manifest.json").exists());
}
