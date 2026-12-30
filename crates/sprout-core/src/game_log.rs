//! What went wrong the last time the game ran, from the log SMAPI writes.

use crate::{GameDir, Mod, Scan, version::precedence};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// SMAPI replaces its log whenever the game starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameLog {
    pub path: PathBuf,
    /// When something was last logged, so about when the game was closed.
    pub written: SystemTime,
    pub has_crashed: bool,
    /// These are by lowercase mod name, the only thing the log always has.
    versions: HashMap<String, String>,
    skipped: HashMap<String, String>,
    errors: HashMap<String, Errors>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Errors {
    count: usize,
    first: String,
}

/// What happened to a mod in the last game.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// With SMAPI's reason, which continues the sentence.
    NotLoaded(String),
    Errors {
        count: usize,
        first: String,
    },
}

impl GameLog {
    /// Where SMAPI writes its log on this system.
    pub fn default_path() -> Option<PathBuf> {
        // .NET doesn't use the usual folder on macOS.
        let config = if cfg!(target_os = "macos") {
            dirs::home_dir()?.join(".config")
        } else {
            dirs::config_dir()?
        };
        Some(config.join("StardewValley/ErrorLogs/SMAPI-latest.txt"))
    }

    /// Returns `None` if the log is about another copy of the game.
    pub fn read(path: &Path, game: &GameDir) -> io::Result<Option<Self>> {
        let mut log = Self {
            path: path.to_path_buf(),
            written: fs::metadata(path)?.modified()?,
            has_crashed: false,
            versions: HashMap::new(),
            skipped: HashMap::new(),
            errors: HashMap::new(),
        };
        let mut is_about_game = false;
        let mut message: Option<Message> = None;
        let mut lines = BufReader::new(File::open(path)?).split(b'\n');
        loop {
            let line = lines.next().transpose()?;
            let line = line.as_deref().map(String::from_utf8_lossy);
            let line = line.as_deref().map(|line| line.trim_end_matches('\r'));
            let next = line.and_then(Message::parse);
            if let (Some(line), None) = (line, &next) {
                // Messages can have several lines, and only the start matters.
                if let Some(message) = message.as_mut().filter(|m| m.second_line.is_none()) {
                    message.second_line = Some(line.trim().to_string());
                }
                continue;
            }
            if let Some(message) = message.take() {
                if let Some(mods) = message.text.strip_prefix("Mods go here: ") {
                    let mods = with_home(mods.trim(), dirs::home_dir());
                    is_about_game = is_same(&mods, &game.mods_dir());
                }
                log.add(message);
            }
            if line.is_none() {
                break;
            }
            message = next;
        }
        Ok(is_about_game.then_some(log))
    }

    fn add(&mut self, message: Message) {
        let is_error = message.level == "ERROR";
        match message.source.as_str() {
            "SMAPI" => {
                if message.level == "CRITICAL" || message.text.starts_with("Critical app domain") {
                    self.has_crashed = true;
                } else if is_error
                    && let Some(entry) = message.text.trim_start().strip_prefix("- ")
                    && let Some((name, _)) = entry.split_once(" because ")
                {
                    let reason = message.summary();
                    let reason = reason.split_once(" because ").map_or("", |(_, r)| r);
                    let (name, version) = split_version(name);
                    self.skipped.insert(key(name), reason.to_string());
                    if let Some(version) = version {
                        self.versions.insert(key(name), version.to_string());
                    }
                } else if message.level == "INFO"
                    && let Some(entry) = message.text.strip_prefix("   ")
                {
                    // An entry of the list of loaded mods.
                    let entry = entry.split(" | ").next().unwrap_or_default();
                    let entry = entry.rsplit_once(" by ").map_or(entry, |(mod_, _)| mod_);
                    if let (name, Some(version)) = split_version(entry) {
                        self.versions.insert(key(name), version.to_string());
                    }
                }
            }
            "game" => {}
            source if is_error => {
                let errors = self.errors.entry(key(source)).or_insert_with(|| Errors {
                    count: 0,
                    first: message.summary(),
                });
                errors.count += 1;
            }
            _ => {}
        }
    }

    /// What happened to this mod, unless that's been dealt with since.
    pub fn trouble(&self, m: &Mod, scan: &Scan) -> Option<Trouble> {
        let name = key(&m.manifest.name);
        let is_same_version = self.versions.get(&name).is_none_or(|logged| {
            match (precedence(logged), precedence(&m.manifest.version)) {
                (Some(logged), Some(installed)) => logged == installed,
                _ => true,
            }
        });
        if !m.is_enabled() || !is_same_version {
            return None;
        }
        if let Some(reason) = self.skipped.get(&name) {
            // Sprout checks these itself, so it knows if they're still true.
            let is_checked = reason.starts_with("it requires mods which aren't installed")
                || reason.starts_with("it needs newer versions of some mods")
                || (reason.starts_with("it needs SMAPI ") && scan.smapi.is_some());
            return (!is_checked).then(|| Trouble::NotLoaded(reason.clone()));
        }
        let errors = self.errors.get(&name)?;
        Some(Trouble::Errors {
            count: errors.count,
            first: errors.first.clone(),
        })
    }
}

/// One message, without the lines after its second.
struct Message {
    level: String,
    source: String,
    text: String,
    second_line: Option<String>,
}

impl Message {
    /// Reads a line such as `[12:34:56 ERROR Some Mod] It broke`. Other lines
    /// belong to the message before them.
    fn parse(line: &str) -> Option<Self> {
        let rest = line.strip_prefix('[')?;
        let (time, rest) = rest.split_once(' ')?;
        let is_time = time.len() == 8
            && time.bytes().enumerate().all(|(i, b)| match i {
                2 | 5 => b == b':' || b == b'.',
                _ => b.is_ascii_digit(),
            });
        if !is_time {
            return None;
        }
        let (level, rest) = rest.split_once(' ')?;
        // Names can have brackets too, such as "[CP] Some Pack".
        let mut depth = 1;
        let end = rest.char_indices().find_map(|(i, c)| {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                _ => {}
            }
            (depth == 0).then_some(i)
        })?;
        let mut source = rest[..end].trim();
        // Added for each player in split-screen mode.
        if let Some(after) = source.strip_prefix("screen_")
            && let Some((screen, name)) = after.split_once(' ')
            && screen.bytes().all(|b| b.is_ascii_digit())
        {
            source = name.trim();
        }
        let text = &rest[end + 1..];
        Some(Self {
            level: level.to_string(),
            source: source.to_string(),
            text: text.strip_prefix(' ').unwrap_or(text).to_string(),
            second_line: None,
        })
    }

    /// The first line, and the next if that has the actual error.
    fn summary(&self) -> String {
        let first = self.text.trim();
        match &self.second_line {
            Some(second) if first.ends_with(':') => {
                let first = first.trim_end_matches("Technical details:").trim_end();
                format!("{first} {second}")
            }
            _ => first.to_string(),
        }
    }
}

/// Splits `Some Mod 1.2.0`, perhaps followed by technical details.
fn split_version(entry: &str) -> (&str, Option<&str>) {
    let entry = entry.split(" (ID: ").next().unwrap_or_default().trim();
    match entry.rsplit_once(' ') {
        Some((name, version)) if precedence(version).is_some() => (name, Some(version)),
        _ => (entry, None),
    }
}

fn key(name: &str) -> String {
    name.trim().to_lowercase()
}

/// SMAPI shortens the user's folder to `~`, on every system.
fn with_home(path: &str, home: Option<PathBuf>) -> PathBuf {
    let inside = path
        .strip_prefix('~')
        .and_then(|p| p.strip_prefix(['/', '\\']));
    match (inside, home) {
        (Some(inside), Some(home)) => home.join(inside),
        _ => path.into(),
    }
}

fn is_same(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Location, Manifest, ModId, Smapi};

    const LOG: &str = "\
[12:00:00 INFO  SMAPI] SMAPI 4.5.2 with Stardew Valley 1.6.15 on macOS\r
[12:00:00 INFO  SMAPI] Mods go here: MODS\r
[12:00:01 INFO  SMAPI] Loaded 3 mods:
[12:00:01 INFO  SMAPI]    [CP] Farm by the Sea 1.0.0 by Someone by Name | Made by me 2.0
[12:00:01 INFO  SMAPI]    Buggy 2.1.0 by X | Text
[12:00:01 INFO  SMAPI]    Updated 1.0.0
[12:00:01 ERROR SMAPI]    Skipped mods
[12:00:01 ERROR SMAPI]    --------------------------------------------------
[12:00:01 ERROR SMAPI]       These mods could not be added to your game.

[12:00:01 ERROR SMAPI]       - Old Thing 1.0.0 because it's no longer compatible. Please check for a new version
[12:00:01 ERROR SMAPI]       - Two Copies because you have multiple copies of this mod installed.
[12:00:01 ERROR SMAPI]       - Detailed 1.0 (ID: a.b, path: Detailed) because initialization failed:
System.Exception: no
   at A.B()
[12:00:01 ERROR SMAPI]       - Lonely 1.0.0 because it requires mods which aren't installed (Friend).
[12:00:01 ERROR SMAPI]       - Modern 1.0.0 because it needs SMAPI 9.0 or later. Please update SMAPI
[12:00:02 ERROR Buggy] This mod failed in the GameLoop.UpdateTicked event. Technical details: 
System.NullReferenceException: Object is null
   at Buggy.Update()
[12:00:03 ERROR screen_1 Buggy] Again
[12:00:03 ERROR [CP] Farm by the Sea] Can't find a file
[12:00:03 WARN  Updated] Only a warning
[12:00:03 ERROR Updated] An error
[12:00:03 ERROR game] Not from a mod
";

    fn read(log: &str) -> Option<GameLog> {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("StardewValley"), "").unwrap();
        fs::create_dir(tmp.path().join("Mods")).unwrap();
        let game = GameDir::locate(tmp.path()).unwrap();
        let path = tmp.path().join("SMAPI-latest.txt");
        let log = log.replace("MODS", &game.mods_dir().to_string_lossy());
        fs::write(&path, log).unwrap();
        GameLog::read(&path, &game).unwrap()
    }

    fn mod_(name: &str, version: &str) -> Mod {
        Mod {
            id: ModId {
                location: Location::Enabled,
                relative: name.into(),
            },
            manifest: Manifest::parse(&format!(r#"{{"Name": "{name}", "Version": "{version}"}}"#))
                .unwrap(),
        }
    }

    #[test]
    fn finds_mods_that_had_trouble() {
        let log = read(LOG).unwrap();
        let scan = Scan {
            smapi: Some(Smapi {
                version: "4.5.2".into(),
                known_update: None,
            }),
            ..Scan::default()
        };
        let trouble = |name: &str, version: &str| log.trouble(&mod_(name, version), &scan);
        let not_loaded = |reason: &str| Some(Trouble::NotLoaded(reason.into()));
        let errors = |count, first: &str| {
            Some(Trouble::Errors {
                count,
                first: first.into(),
            })
        };

        assert!(!log.has_crashed);
        assert_eq!(
            trouble("old thing", "1.0"),
            not_loaded("it's no longer compatible. Please check for a new version")
        );
        assert_eq!(
            trouble("Two Copies", "3.0"),
            not_loaded("you have multiple copies of this mod installed.")
        );
        assert_eq!(
            trouble("Detailed", "1.0"),
            not_loaded("initialization failed: System.Exception: no")
        );
        assert_eq!(
            trouble("Buggy", "2.1.0"),
            errors(
                2,
                "This mod failed in the GameLoop.UpdateTicked event. \
                 System.NullReferenceException: Object is null"
            )
        );
        assert_eq!(
            trouble("[CP] Farm by the Sea", "1.0.0"),
            errors(1, "Can't find a file")
        );
        assert_eq!(trouble("Unknown", "1.0"), None);
    }

    #[test]
    fn forgets_what_has_been_dealt_with() {
        let log = read(LOG).unwrap();
        let mut scan = Scan::default();
        assert!(log.trouble(&mod_("Updated", "1.0.0"), &scan).is_some());
        assert_eq!(log.trouble(&mod_("Updated", "1.1.0"), &scan), None);
        assert_eq!(log.trouble(&mod_("Old Thing", "2.0.0"), &scan), None);
        assert_eq!(log.trouble(&mod_("Lonely", "1.0.0"), &scan), None);
        let mut disabled = mod_("Buggy", "2.1.0");
        disabled.id.location = Location::Disabled;
        assert_eq!(log.trouble(&disabled, &scan), None);

        let modern = mod_("Modern", "1.0.0");
        assert!(log.trouble(&modern, &scan).is_some());
        scan.smapi = Some(Smapi {
            version: "9.0.0".into(),
            known_update: None,
        });
        assert_eq!(log.trouble(&modern, &scan), None);
    }

    #[test]
    fn understands_shortened_paths() {
        let home = || Some(PathBuf::from("/home/me"));
        assert_eq!(
            with_home("~/Game/Mods", home()),
            Path::new("/home/me/Game/Mods")
        );
        assert_eq!(
            with_home(r"~\Game", home()),
            Path::new("/home/me").join("Game")
        );
        assert_eq!(with_home("/~/Mods", home()), Path::new("/~/Mods"));
        assert_eq!(with_home("~me/Mods", home()), Path::new("~me/Mods"));
    }

    #[test]
    fn notices_crashes() {
        let crash = "[12:00:09 CRITICAL SMAPI] The game crashed when updating";
        assert!(read(&format!("{LOG}{crash}")).unwrap().has_crashed);
        let crash = "[12:00:09 ERROR SMAPI] Critical app domain exception: X";
        assert!(read(&format!("{LOG}{crash}\n")).unwrap().has_crashed);
    }

    #[test]
    fn ignores_logs_of_other_games() {
        assert_eq!(read(&LOG.replace("MODS", "/somewhere/else/Mods")), None);
        assert_eq!(read(""), None);
        assert_eq!(read("not a log\n[12:0"), None);
    }
}
