//! The farms the user has played, and backups of them.
//!
//! The game keeps each save in a folder with a file of the same name, along
//! with a much smaller `SaveGameInfo` that its own menu reads.

use crate::{
    DataDir, Error, Farm, Result,
    archive::add_dir,
    error::IoContext,
    fs_util::{move_to_trash, staging_dir},
    installer::is_game_running,
};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, BufWriter, ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zip::{ZipArchive, ZipWriter};

const INFO_FILE: &str = "SaveGameInfo";
const BEFORE_RESTORE: &str = " before restore";
/// The game counts minutes from 22 June 2012.
const GAME_EPOCH: Duration = Duration::from_secs(1_340_323_200);

/// The user's saves, and Sprout's backups of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saves {
    folder: PathBuf,
    backups: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    /// The name of its folder.
    pub id: String,
    /// Whether the game still has it, or only the backups are left.
    pub exists: bool,
    /// From the newest backup if the save is gone. `None` if it's unreadable.
    pub details: Option<Details>,
    /// The newest comes first.
    pub backups: Vec<Backup>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    path: PathBuf,
    save: String,
    pub created: SystemTime,
    /// Made by Sprout, to be able to undo a restore.
    pub is_automatic: bool,
    pub details: Option<Details>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    /// Without the "Farm" that the game puts after it.
    pub farm: String,
    pub farmer: String,
    /// Such as "Spring 9, Year 2".
    pub date: String,
    pub money: u64,
    pub played: Duration,
    /// Old versions of the game don't say.
    pub saved: Option<SystemTime>,
}

impl Details {
    fn parse(xml: &str) -> Option<Self> {
        let document = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).ok()?;
        let farmer = document.root_element();
        // Items and friends have names too, but further inside.
        let text = |name: &str| {
            let mut children = farmer.children();
            let found = children.find(|child| child.has_tag_name(name))?;
            Some(found.text().unwrap_or_default().trim())
        };
        let number = |name: &str| text(name)?.parse::<u64>().ok();

        let season = match number("seasonForSaveGame")? {
            0 => "Spring",
            1 => "Summer",
            2 => "Fall",
            3 => "Winter",
            _ => return None,
        };
        let (day, year) = (number("dayOfMonthForSaveGame")?, number("yearForSaveGame")?);
        let saved = number("saveTime").filter(|minutes| *minutes > 0);
        Some(Self {
            farm: text("farmName")?.to_string(),
            farmer: text("name")?.to_string(),
            date: format!("{season} {day}, Year {year}"),
            money: number("money").unwrap_or_default(),
            played: Duration::from_millis(number("millisecondsPlayed").unwrap_or_default()),
            saved: saved.and_then(|minutes| {
                let since = Duration::from_secs(minutes.checked_mul(60)?);
                UNIX_EPOCH.checked_add(GAME_EPOCH)?.checked_add(since)
            }),
        })
    }
}

impl Backup {
    /// Returns `None` for files that aren't backups of this save.
    fn open(path: PathBuf, save: &str) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let name = name.strip_suffix(".zip")?.strip_prefix(save)?;
        let (time, is_automatic) = match name.strip_suffix(BEFORE_RESTORE) {
            Some(time) => (time, true),
            None => (name, false),
        };
        let seconds = time.strip_prefix(' ')?.parse().ok()?;
        Some(Self {
            created: UNIX_EPOCH.checked_add(Duration::from_secs(seconds))?,
            is_automatic,
            details: read_zipped_info(&path, save),
            save: save.to_string(),
            path,
        })
    }
}

fn read_zipped_info(zip: &Path, save: &str) -> Option<Details> {
    let mut archive = ZipArchive::new(BufReader::new(File::open(zip).ok()?)).ok()?;
    let mut info = String::new();
    let mut file = archive.by_name(&format!("{save}/{INFO_FILE}")).ok()?;
    file.read_to_string(&mut info).ok()?;
    Details::parse(&info)
}

/// Changes if any file in the folder does.
fn fingerprint(folder: &Path) -> Result<Vec<(PathBuf, u64, SystemTime)>> {
    let mut files = vec![];
    for entry in fs::read_dir(folder).context("read", folder)? {
        let path = entry.context("read", folder)?.path();
        let about = fs::metadata(&path).context("read", &path)?;
        let modified = about.modified().context("read", &path)?;
        files.push((path, about.len(), modified));
    }
    files.sort();
    Ok(files)
}

/// The names of the folders in a folder, which doesn't need to exist.
fn folders_in(parent: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e).context("read", parent),
    };
    let mut names = vec![];
    for entry in entries {
        let entry = entry.context("read", parent)?;
        if let Ok(name) = entry.file_name().into_string()
            && !name.starts_with('.')
            && entry.path().is_dir()
        {
            names.push(name);
        }
    }
    Ok(names)
}

impl Saves {
    /// Where the game keeps its saves on this system.
    pub fn open_default(data: &DataDir) -> Result<Self> {
        // .NET doesn't use the usual folder on macOS.
        let config = if cfg!(target_os = "macos") {
            dirs::home_dir().map(|home| home.join(".config"))
        } else {
            dirs::config_dir()
        };
        let config = config.ok_or(Error::NoDataDir)?;
        Ok(Self::open(config.join("StardewValley/Saves"), data))
    }

    pub fn open(folder: PathBuf, data: &DataDir) -> Self {
        Self {
            folder,
            backups: data.backups_dir(),
        }
    }

    /// Doesn't exist until the game has saved something.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The last played comes first, and saves that are gone come last.
    pub fn list(&self) -> Result<Vec<Save>> {
        let mut saves = BTreeMap::new();
        for id in folders_in(&self.folder)? {
            let folder = self.folder.join(&id);
            if !folder.join(&id).is_file() {
                continue;
            }
            let info = fs::read_to_string(folder.join(INFO_FILE)).ok();
            let save = Save {
                id: id.clone(),
                exists: true,
                details: info.as_deref().and_then(Details::parse),
                backups: self.backups_of(&id)?,
            };
            saves.insert(id, save);
        }
        for id in folders_in(&self.backups)? {
            if saves.contains_key(&id) {
                continue;
            }
            let backups = self.backups_of(&id)?;
            if let Some(newest) = backups.first() {
                let save = Save {
                    id: id.clone(),
                    exists: false,
                    details: newest.details.clone(),
                    backups,
                };
                saves.insert(id, save);
            }
        }
        let mut saves: Vec<_> = saves.into_values().collect();
        saves.sort_by_key(|save| {
            let saved = save.details.as_ref().and_then(|details| details.saved);
            (!save.exists, Reverse(saved))
        });
        Ok(saves)
    }

    /// Reads the whole save, which can be many megabytes.
    pub fn farm(&self, save: &str) -> Result<Farm> {
        let path = self.folder.join(save).join(save);
        let xml = fs::read_to_string(&path).context("read", path)?;
        Farm::parse(&xml).ok_or(Error::SaveUnreadable)
    }

    fn backups_of(&self, save: &str) -> Result<Vec<Backup>> {
        let folder = self.backups.join(save);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e).context("read", folder),
        };
        let mut backups = vec![];
        for entry in entries {
            let path = entry.context("read", &folder)?.path();
            backups.extend(Backup::open(path, save));
        }
        backups.sort_by_key(|backup| Reverse(backup.created));
        Ok(backups)
    }

    pub fn back_up(&self, save: &str) -> Result<()> {
        self.write_backup(save, false)
    }

    fn write_backup(&self, save: &str, is_automatic: bool) -> Result<()> {
        let source = self.folder.join(save);
        let folder = self.backups.join(save);
        fs::create_dir_all(&folder).context("create", &folder)?;
        let zip_error = |source| Error::Zip {
            path: folder.clone(),
            source,
        };

        let before = fingerprint(&source)?;
        let mut output = tempfile::NamedTempFile::new_in(&folder).context("write to", &folder)?;
        let mut writer = ZipWriter::new(BufWriter::new(output.as_file_mut()));
        add_dir(&mut writer, &source, Path::new(save), &zip_error)?;
        let mut buffer = writer.finish().map_err(zip_error)?;
        buffer.flush().context("write to", &folder)?;
        drop(buffer);
        output.as_file().sync_all().context("write to", &folder)?;
        if fingerprint(&source)? != before {
            return Err(Error::SaveChanging);
        }

        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let mut seconds = now.unwrap_or_default().as_secs();
        let kind = if is_automatic { BEFORE_RESTORE } else { "" };
        loop {
            let path = folder.join(format!("{save} {seconds}{kind}.zip"));
            match output.persist_noclobber(&path) {
                Ok(_) => return Ok(()),
                Err(e) if e.error.kind() == ErrorKind::AlreadyExists => {
                    output = e.file;
                    seconds += 1;
                }
                Err(e) => return Err(e.error).context("write to", path),
            }
        }
    }

    /// Replaces a save with a backup, after backing up the save as it is now.
    pub fn restore(&self, backup: &Backup) -> Result<()> {
        if is_game_running() {
            return Err(Error::GameRunning);
        }
        self.replace(backup)
    }

    fn replace(&self, backup: &Backup) -> Result<()> {
        let zip_error = |source| Error::Zip {
            path: backup.path.clone(),
            source,
        };
        fs::create_dir_all(&self.folder).context("create", &self.folder)?;
        // Being on the same drive, everything after unpacking is only a rename.
        let staging = staging_dir(&self.folder)?;
        let contents = staging.path().join("contents");
        fs::create_dir(&contents).context("create", &contents)?;
        let file = File::open(&backup.path).context("open", &backup.path)?;
        let mut archive = ZipArchive::new(BufReader::new(file)).map_err(zip_error)?;
        archive.extract(&contents).map_err(zip_error)?;
        let restored = contents.join(&backup.save);
        if !restored.join(&backup.save).is_file() {
            return Err(Error::BackupIncomplete);
        }

        let current = self.folder.join(&backup.save);
        let old = staging.path().join("old");
        let has_current = current.exists();
        if has_current {
            self.write_backup(&backup.save, true)?;
            fs::rename(&current, &old).context("move", &current)?;
        }
        if let Err(e) = fs::rename(&restored, &current) {
            if has_current && fs::rename(&old, &current).is_err() {
                // Dropping it would delete the save.
                let _ = staging.keep();
            }
            return Err(e).context("move", restored);
        }
        Ok(())
    }

    pub fn trash_backup(&self, backup: &Backup) -> Result<()> {
        move_to_trash(&backup.path).map_err(|source| Error::Trash {
            path: backup.path.clone(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "Willow_123";

    struct Fixture {
        _tmp: tempfile::TempDir,
        saves: Saves,
    }

    fn info(day: u32, saved: u64) -> String {
        format!(
            "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\"?>\
             <Farmer xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
             <items><Item xsi:nil=\"true\" /><Item><name>Axe</name></Item></items>\
             <name>Robin &amp; co</name><farmName>Willow</farmName><money>14972</money>\
             <millisecondsPlayed>7200000</millisecondsPlayed>\
             <dayOfMonthForSaveGame>{day}</dayOfMonthForSaveGame>\
             <seasonForSaveGame>2</seasonForSaveGame><yearForSaveGame>2</yearForSaveGame>\
             <saveTime>{saved}</saveTime></Farmer>"
        )
    }

    impl Fixture {
        fn new() -> Self {
            let tmp = tempfile::tempdir().unwrap();
            let data = DataDir::open(tmp.path().join("data")).unwrap();
            let saves = Saves::open(tmp.path().join("Saves"), &data);
            Self { _tmp: tmp, saves }
        }

        fn write(&self, id: &str, day: u32, saved: u64) {
            let folder = self.saves.folder.join(id);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(id), format!("day {day}")).unwrap();
            fs::write(folder.join(INFO_FILE), info(day, saved)).unwrap();
        }

        fn content(&self) -> String {
            fs::read_to_string(self.saves.folder.join(ID).join(ID)).unwrap()
        }

        fn only(&self) -> Save {
            let mut saves = self.saves.list().unwrap();
            assert_eq!(saves.len(), 1);
            saves.remove(0)
        }
    }

    #[test]
    fn reads_what_the_game_shows() {
        let details = Details::parse(&info(9, 7_072_954)).unwrap();
        assert_eq!(details.farm, "Willow");
        assert_eq!(details.farmer, "Robin & co");
        assert_eq!(details.date, "Fall 9, Year 2");
        assert_eq!(details.money, 14972);
        assert_eq!(details.played, Duration::from_secs(7200));
        let saved = details.saved.unwrap().duration_since(UNIX_EPOCH).unwrap();
        assert_eq!(saved.as_secs(), 1_764_700_440);
        assert_eq!(Details::parse("<Farmer><name>x</name></Farmer>"), None);
        assert_eq!(Details::parse("not xml"), None);
    }

    #[test]
    fn lists_saves_and_skips_other_folders() {
        let f = Fixture::new();
        assert!(f.saves.list().unwrap().is_empty(), "no folder yet");
        f.write("Old_1", 1, 10);
        f.write("New_2", 2, 20);
        fs::create_dir(f.saves.folder.join("Other")).unwrap();
        fs::write(f.saves.folder.join("steam_autocloud.vdf"), "").unwrap();
        f.write("Broken_3", 3, 30);
        fs::write(f.saves.folder.join("Broken_3").join(INFO_FILE), "<").unwrap();

        let saves = f.saves.list().unwrap();
        let ids: Vec<_> = saves.iter().map(|save| save.id.as_str()).collect();
        assert_eq!(ids, ["New_2", "Old_1", "Broken_3"]);
        assert!(saves[2].details.is_none());
    }

    #[test]
    fn restoring_can_be_undone() {
        let f = Fixture::new();
        f.write(ID, 3, 10);
        f.saves.back_up(ID).unwrap();
        f.write(ID, 9, 20);
        fs::write(f.saves.folder.join(ID).join("mod.json"), "{}").unwrap();

        let backup = f.only().backups.remove(0);
        assert_eq!(backup.details.as_ref().unwrap().date, "Fall 3, Year 2");
        f.saves.replace(&backup).unwrap();
        assert_eq!(f.content(), "day 3");
        assert!(!f.saves.folder.join(ID).join("mod.json").exists());

        let mut backups = f.only().backups;
        assert_eq!(backups.len(), 2);
        backups.retain(|backup| backup.is_automatic);
        assert_eq!(backups[0].details.as_ref().unwrap().date, "Fall 9, Year 2");
        f.saves.replace(&backups[0]).unwrap();
        assert_eq!(f.content(), "day 9");
        assert!(f.saves.folder.join(ID).join("mod.json").exists());
        let left = fs::read_dir(&f.saves.folder).unwrap().count();
        assert_eq!(left, 1, "nothing unfinished stays behind");
    }

    #[test]
    fn brings_back_a_deleted_save() {
        let f = Fixture::new();
        f.write(ID, 3, 10);
        f.saves.back_up(ID).unwrap();
        fs::remove_dir_all(f.saves.folder.join(ID)).unwrap();

        let save = f.only();
        assert!(!save.exists);
        assert_eq!(save.details.unwrap().farm, "Willow");
        f.saves.replace(&save.backups[0]).unwrap();
        assert_eq!(f.content(), "day 3");
        let save = f.only();
        assert!(save.exists);
        assert_eq!(save.backups.len(), 1);
    }

    #[test]
    fn a_bad_backup_leaves_the_save_alone() {
        let f = Fixture::new();
        f.write(ID, 3, 10);
        f.saves.back_up(ID).unwrap();
        f.saves.back_up(ID).unwrap();
        let backups = f.only().backups;
        assert_eq!(backups.len(), 2, "even within a second");
        fs::write(&backups[0].path, "not a zip").unwrap();
        assert!(f.saves.replace(&backups[0]).is_err());

        let file = File::create(&backups[1].path).unwrap();
        ZipWriter::new(file).finish().unwrap();
        let result = f.saves.replace(&backups[1]);
        assert!(matches!(result, Err(Error::BackupIncomplete)));
        assert_eq!(f.content(), "day 3");
        assert_eq!(f.only().backups.len(), 2);
    }
}
