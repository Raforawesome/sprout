//! Installs and updates SMAPI by running its own installer.

use crate::{
    Error, GameDir, Location, ModId, ModLibrary, Result, Smapi,
    error::IoContext,
    fs_util::{move_dir, staging_dir},
    version::{is_update, precedence},
};
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;
use zip::ZipArchive;

const API: &str = "https://api.github.com";
const LATEST: &str = "/repos/Pathoschild/SMAPI/releases/latest";
/// The installer takes seconds, but antivirus software can slow it down.
const TIMEOUT: Duration = Duration::from_secs(300);
/// The mods that come with SMAPI.
const BUNDLED: [&str; 2] = ["SMAPI.SaveBackup", "SMAPI.ConsoleCommands"];

/// SMAPI's installer, checked but not run yet. Deleted when this is dropped.
#[derive(Debug)]
pub struct Installer {
    folder: TempDir,
    version: String,
}

impl Installer {
    /// Downloads the newest version, unless the game isn't ready for it.
    pub async fn download(game: &GameDir) -> Result<Self> {
        check_ready(game)?;
        Self::download_from(API, game).await
    }

    async fn download_from(api: &str, game: &GameDir) -> Result<Self> {
        #[derive(Deserialize)]
        struct Release {
            tag_name: String,
            assets: Vec<Asset>,
        }
        #[derive(Deserialize)]
        struct Asset {
            name: String,
            browser_download_url: String,
            digest: Option<String>,
        }

        let client = Client::builder()
            .user_agent(concat!("Sprout/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(60))
            .build()
            .map_err(Error::SmapiDownload)?;
        let get = async |url: &str| {
            let response = client.get(url).send().await?;
            response.error_for_status()
        };

        let release = get(&format!("{api}{LATEST}")).await;
        let release: Release = match release {
            Ok(response) => response.json().await,
            Err(e) => Err(e),
        }
        .map_err(Error::SmapiDownload)?;
        let version = release.tag_name;
        if precedence(&version).is_none() {
            return Err(Error::SmapiRelease);
        }
        if let Some(installed) = Smapi::find(game.path())
            && !is_update(&installed.version, &version)
        {
            return Err(Error::SmapiUpToDate(installed.version));
        }
        let name = format!("SMAPI-{version}-installer.zip");
        let asset = release.assets.into_iter().find(|asset| asset.name == name);
        let asset = asset.ok_or(Error::SmapiRelease)?;
        let digest = asset.digest.as_deref();
        let expected = digest.and_then(|digest| digest.strip_prefix("sha256:"));
        let expected = expected.ok_or(Error::SmapiRelease)?;

        let folder = tempfile::tempdir().context("write to", std::env::temp_dir())?;
        let installer = Self { folder, version };
        let path = installer.zip_path();
        let mut file = File::create(&path).context("create", &path)?;
        let mut hash = Sha256::new();
        let mut response = get(&asset.browser_download_url)
            .await
            .map_err(Error::SmapiDownload)?;
        while let Some(chunk) = response.chunk().await.map_err(Error::SmapiDownload)? {
            hash.update(&chunk);
            file.write_all(&chunk).context("write to", &path)?;
        }
        let actual: String = hash
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(Error::SmapiChecksum);
        }
        Ok(installer)
    }

    fn zip_path(&self) -> PathBuf {
        self.folder.path().join("installer.zip")
    }

    /// Changes the game folder. Blocks until SMAPI is installed.
    pub fn run(&self, game: &GameDir, library: &ModLibrary) -> Result<()> {
        // The game may have been started during the download.
        check_ready(game)?;
        self.run_unchecked(game, library)
    }

    fn run_unchecked(&self, game: &GameDir, library: &ModLibrary) -> Result<()> {
        let program = self.unpack()?;
        let disabled = disabled_bundled_mods(library)?;

        let mut command = Command::new(&program);
        command
            .args(["--install", "--no-prompt", "--game-path"])
            .arg(game.path())
            // It leaves its unpacked files behind, so keep them in our folder.
            .envs(["TMPDIR", "TMP", "TEMP"].map(|name| (name, self.folder.path())));
        let outcome = finish(command, &program, TIMEOUT)?;

        // The installer also reports success for some failures. It adds this
        // file after the program itself.
        let is_complete = game.path().join("StardewModdingAPI.deps.json").is_file();
        let installed = Smapi::find(game.path()).map(|smapi| smapi.version);
        let is_new =
            installed.is_some_and(|installed| precedence(&installed) == precedence(&self.version));
        if !(outcome.succeeded && is_complete && is_new) {
            return Err(Error::SmapiInstall(outcome.reason));
        }
        keep_disabled(library, &disabled)
    }

    fn unpack(&self) -> Result<PathBuf> {
        let path = self.zip_path();
        let zip_error = |source| Error::Zip {
            path: path.clone(),
            source,
        };
        let file = File::open(&path).context("open", &path)?;
        let mut archive = ZipArchive::new(BufReader::new(file)).map_err(zip_error)?;
        let contents = self.folder.path().join("contents");
        archive.extract(&contents).map_err(zip_error)?;

        let program = match std::env::consts::OS {
            "windows" => "internal/windows/SMAPI.Installer.exe",
            "macos" => "internal/macOS/SMAPI.Installer",
            _ => "internal/linux/SMAPI.Installer",
        };
        // Everything is in a folder named after the version.
        fs::read_dir(&contents)
            .context("read", &contents)?
            .filter_map(|entry| Some(entry.ok()?.path().join(program)))
            .find(|program| program.is_file())
            .ok_or(Error::SmapiRelease)
    }
}

/// Without prompts, the installer removes the old version before it notices
/// that a file is missing, and never gives up on files it can't delete.
fn check_ready(game: &GameDir) -> Result<()> {
    if is_game_running() {
        return Err(Error::GameRunning);
    }
    check_folder(game)
}

fn check_folder(game: &GameDir) -> Result<()> {
    for name in ["Stardew Valley.dll", "Stardew Valley.deps.json"] {
        if !game.path().join(name).is_file() {
            return Err(Error::GameIncomplete(name));
        }
    }
    // Fails if the folder is read-only.
    staging_dir(game.path()).map(drop)
}

pub(crate) fn is_game_running() -> bool {
    let mut command = if cfg!(windows) {
        let mut command = Command::new("tasklist");
        command.args(["/fo", "csv", "/nh"]);
        command
    } else {
        let mut command = Command::new("ps");
        command.args(["-axo", "comm="]);
        command
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.output().is_ok_and(|output| {
        let list = String::from_utf8_lossy(&output.stdout);
        list.lines().any(is_game_process)
    })
}

/// Understands a line from `ps`, which has a path or a name that's cut short,
/// or from `tasklist`, which has quoted columns.
fn is_game_process(line: &str) -> bool {
    let program = line.split("\",").next().unwrap_or(line);
    let name = program.trim_matches([' ', '"']).rsplit('/').next();
    name.is_some_and(|name| {
        name.starts_with("StardewModdingA")
            || matches!(
                name.trim_end_matches(".exe"),
                "Stardew Valley" | "StardewValley" | "StardewValley-original"
            )
    })
}

struct Outcome {
    succeeded: bool,
    /// What to tell the user if it didn't work.
    reason: String,
}

fn finish(mut command: Command, program: &Path, timeout: Duration) -> Result<Outcome> {
    #[cfg(windows)]
    {
        // It needs a real console there, so its output can't be captured.
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        command.creation_flags(CREATE_NEW_CONSOLE);
    }
    if cfg!(not(windows)) {
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
    }
    let mut child = command.spawn().context("start", program)?;
    let output = child.stdout.take();
    let (send, stuck) = mpsc::channel();
    let reader = thread::spawn(move || {
        let mut reason = None;
        let mut last = String::new();
        let lines = output.map(|output| BufReader::new(output).lines());
        for line in lines.into_iter().flatten().map_while(|line| line.ok()) {
            let line = line.trim().trim_end_matches('.').to_string();
            if line.contains("couldn't delete") {
                // It would try again forever.
                let _ = send.send(());
                return line;
            }
            if reason.is_none() && line.starts_with("System.") {
                reason = Some(line);
            } else if !line.is_empty() {
                last = line;
            }
        }
        reason.unwrap_or(last)
    });

    let status = wait(&mut child, timeout, &stuck).context("wait for", program)?;
    let reason = reader.join().unwrap_or_default();
    Ok(Outcome {
        succeeded: status,
        reason: if reason.is_empty() {
            "it stopped early".to_string()
        } else {
            reason
        },
    })
}

/// Returns whether it finished by itself and without an error.
fn wait(child: &mut Child, timeout: Duration, stuck: &mpsc::Receiver<()>) -> std::io::Result<bool> {
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        if stuck.try_recv().is_ok() || started.elapsed() > timeout {
            child.kill()?;
            child.wait()?;
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// The bundled mods that the user turned off, by lowercase ID.
fn disabled_bundled_mods(library: &ModLibrary) -> Result<Vec<(String, ModId)>> {
    let copies = bundled_mods(library)?;
    let is_enabled = |id: &str| {
        let mut copies = copies.iter();
        copies.any(|(other, copy)| other == id && copy.location() == Location::Enabled)
    };
    let disabled = copies.iter().filter(|(id, _)| !is_enabled(id));
    Ok(disabled.cloned().collect())
}

fn bundled_mods(library: &ModLibrary) -> Result<Vec<(String, ModId)>> {
    let mods = library.scan()?.mods.into_iter().filter_map(|m| {
        let id = m.manifest.unique_id?;
        let id = id.trim();
        let is_bundled = BUNDLED.iter().any(|name| name.eq_ignore_ascii_case(id));
        is_bundled.then(|| (id.to_lowercase(), m.id))
    });
    Ok(mods.collect())
}

/// The installer always adds the bundled mods, so this replaces the copies
/// that were turned off with the new ones instead of leaving both.
fn keep_disabled(library: &ModLibrary, disabled: &[(String, ModId)]) -> Result<()> {
    let mut added = bundled_mods(library)?;
    added.retain(|(_, copy)| copy.location() == Location::Enabled);
    for (id, old) in disabled {
        // Taken out, as there could be more than one old copy.
        let Some(i) = added.iter().position(|(other, _)| other == id) else {
            continue;
        };
        let (_, new) = added.swap_remove(i);
        let old = library.path_of(old);
        let staging = staging_dir(&library.disabled_dir)?;
        let replaced = staging.path().join("replaced");
        fs::rename(&old, &replaced).context("move", &old)?;
        if let Err(e) = move_dir(&library.path_of(&new), &old) {
            let _ = fs::rename(&replaced, &old);
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataDir, test_server::serve};

    fn game(root: &Path) -> (GameDir, ModLibrary) {
        let folder = root.join("game");
        fs::create_dir(&folder).unwrap();
        for name in ["Stardew Valley.dll", "Stardew Valley.deps.json"] {
            fs::write(folder.join(name), "").unwrap();
        }
        let game = GameDir::locate(&folder).unwrap();
        let data = DataDir::open(root.join("data")).unwrap();
        let library = ModLibrary::open(&game, &data).unwrap();
        (game, library)
    }

    /// Enough of a program for its version to be found.
    fn program(version: &str) -> Vec<u8> {
        let details = format!("ProductVersion\0{version}\0");
        details.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn release(address: &str, digest: &str) -> String {
        format!(
            r#"{{"tag_name": "4.5.2", "assets": [
                {{"name": "SMAPI-4.5.2-installer-double-zipped.zip", "browser_download_url": "{address}/wrong"}},
                {{"name": "SMAPI-4.5.2-installer.zip", "browser_download_url": "{address}/zip", "digest": {digest}}}
            ]}}"#
        )
    }

    /// Serves a release whose installer is the text "contents".
    async fn download(game: &GameDir, digest: &'static str) -> Result<Installer> {
        let (address, _) = serve(move |address, path| match path {
            LATEST => (200, release(address, digest)),
            "/zip" => (200, "contents".into()),
            _ => (404, String::new()),
        });
        Installer::download_from(&address, game).await
    }

    const DIGEST: &str =
        r#""sha256:d1b2a59fbea7e20077af9f91b27e95e865061b270be03ff539ab3b73587882e8""#;

    #[tokio::test]
    async fn downloads_only_what_matches_the_checksum() {
        let tmp = tempfile::tempdir().unwrap();
        let (game, _) = game(tmp.path());
        let installer = download(&game, DIGEST).await.unwrap();
        assert_eq!(installer.version, "4.5.2");
        assert_eq!(fs::read(installer.zip_path()).unwrap(), b"contents");

        let wrong = download(&game, r#""sha256:00""#).await;
        assert!(matches!(wrong, Err(Error::SmapiChecksum)));
        for unknown in ["null", r#""md5:00""#] {
            let result = download(&game, unknown).await;
            assert!(matches!(result, Err(Error::SmapiRelease)), "{unknown}");
        }
    }

    #[tokio::test]
    async fn never_replaces_a_version_that_is_as_new() {
        let tmp = tempfile::tempdir().unwrap();
        let (game, _) = game(tmp.path());
        let dll = game.path().join("StardewModdingAPI.dll");
        for version in ["4.5.2", "4.6.0-beta.1"] {
            fs::write(&dll, program(version)).unwrap();
            let result = download(&game, DIGEST).await;
            assert!(matches!(result, Err(Error::SmapiUpToDate(v)) if v == version));
        }
        fs::write(&dll, program("4.3.2")).unwrap();
        assert!(download(&game, DIGEST).await.is_ok());
    }

    #[test]
    fn notices_incomplete_games() {
        let tmp = tempfile::tempdir().unwrap();
        let (game, _) = game(tmp.path());
        check_folder(&game).unwrap();
        fs::remove_file(game.path().join("Stardew Valley.deps.json")).unwrap();
        assert!(matches!(check_folder(&game), Err(Error::GameIncomplete(_))));
    }

    #[test]
    fn recognises_the_game_when_it_runs() {
        for line in [
            "/x/Stardew Valley/Contents/MacOS/StardewModdingAPI",
            "/x/Stardew Valley/Contents/MacOS/Stardew Valley",
            "StardewModdingA",
            "StardewValley",
            r#""StardewModdingAPI.exe","1234","Console","1","300,000 K""#,
            r#""Stardew Valley.exe","1234","Console","1","300,000 K""#,
        ] {
            assert!(is_game_process(line), "{line}");
        }
        for line in [
            "",
            "/x/Stardew Valley/Contents/MacOS/createdump",
            "/Applications/Sprout.app/Contents/MacOS/sprout",
            r#""explorer.exe","1234","Console","1","300,000 K""#,
        ] {
            assert!(!is_game_process(line), "{line}");
        }
    }

    #[cfg(unix)]
    mod with_a_fake_installer {
        use super::*;
        use zip::{ZipWriter, write::SimpleFileOptions};

        /// An installer that runs a shell script inside the game folder.
        fn installer(script: &str) -> Installer {
            let folder = tempfile::tempdir().unwrap();
            let installer = Installer {
                folder,
                version: "4.5.2".into(),
            };
            let mut zip = ZipWriter::new(File::create(installer.zip_path()).unwrap());
            let options = SimpleFileOptions::default().unix_permissions(0o755);
            for os in ["macOS", "linux"] {
                let name = format!("SMAPI 4.5.2 installer/internal/{os}/SMAPI.Installer");
                zip.start_file(name, options).unwrap();
                write!(
                    zip,
                    "#!/bin/sh\n[ \"$1 $2 $3\" = '--install --no-prompt --game-path' ] || exit 9\n\
                     cd \"$4\"\n{script}\n"
                )
                .unwrap();
            }
            zip.finish().unwrap();
            installer
        }

        /// Shell commands that install this version.
        fn install(root: &Path, version: &str) -> String {
            let dll = root.join("new.dll");
            fs::write(&dll, program(version)).unwrap();
            format!(
                "cp '{}' StardewModdingAPI.dll; touch StardewModdingAPI.deps.json",
                dll.display()
            )
        }

        fn failure(result: Result<()>) -> String {
            match result {
                Err(Error::SmapiInstall(reason)) => reason,
                other => panic!("{other:?}"),
            }
        }

        #[test]
        fn installs() {
            let tmp = tempfile::tempdir().unwrap();
            let (game, library) = game(tmp.path());
            let script = install(tmp.path(), "4.5.2+abc");
            installer(&script).run_unchecked(&game, &library).unwrap();
            assert_eq!(library.scan().unwrap().smapi.unwrap().version, "4.5.2");
        }

        #[test]
        fn does_not_trust_the_installer_to_notice_failures() {
            let tmp = tempfile::tempdir().unwrap();
            let (game, library) = game(tmp.path());
            let run = |script: &str| installer(script).run_unchecked(&game, &library);

            let reason = failure(run("echo; echo 'Failed finding your game path.'; echo"));
            assert_eq!(reason, "Failed finding your game path");
            assert_eq!(failure(run("")), "it stopped early");
            let old = install(tmp.path(), "4.3.2");
            failure(run(&old));
            let crash = format!(
                "{}; echo 'System.IO.IOException: Disk full'; echo '  at Main()'; exit 134",
                install(tmp.path(), "4.5.2")
            );
            assert_eq!(failure(run(&crash)), "System.IO.IOException: Disk full");
        }

        #[test]
        fn stops_an_installer_that_never_would() {
            let started = Instant::now();
            let run = |script: &str, timeout| {
                let mut command = Command::new("sh");
                command.args(["-c", script]);
                finish(command, Path::new("sh"), timeout).unwrap()
            };
            let outcome = run(
                "while :; do echo \"Oops! The installer couldn't delete x: denied.\"; done",
                TIMEOUT,
            );
            assert!(!outcome.succeeded);
            assert!(outcome.reason.ends_with("couldn't delete x: denied"));
            assert!(!run("exec sleep 60", Duration::from_millis(200)).succeeded);
            assert!(started.elapsed() < Duration::from_secs(20));
        }

        #[test]
        fn leaves_disabled_mods_disabled() {
            let tmp = tempfile::tempdir().unwrap();
            let (game, library) = game(tmp.path());
            let add = |folder: &Path, id: &str, version: &str| {
                fs::create_dir_all(folder).unwrap();
                let manifest =
                    format!(r#"{{"Name": "x", "Version": "{version}", "UniqueID": "{id}"}}"#);
                fs::write(folder.join("manifest.json"), manifest).unwrap();
            };
            add(
                &library.disabled_dir.join("Tools/SaveBackup"),
                "smapi.savebackup",
                "1",
            );
            let new = tmp.path().join("new");
            add(&new.join("SaveBackup"), "SMAPI.SaveBackup", "2");
            add(&new.join("ConsoleCommands"), "SMAPI.ConsoleCommands", "2");
            let script = format!(
                "{}; cp -R '{}/.' Mods/",
                install(tmp.path(), "4.5.2"),
                new.display()
            );
            installer(&script).run_unchecked(&game, &library).unwrap();

            let mods = library.scan().unwrap().mods;
            let mods: Vec<_> = mods
                .iter()
                .map(|m| {
                    let path = m.id.relative_path().to_str().unwrap();
                    (path, m.is_enabled(), m.manifest.version.as_str())
                })
                .collect();
            assert_eq!(
                mods,
                [
                    ("ConsoleCommands", true, "2"),
                    ("Tools/SaveBackup", false, "2")
                ]
            );
        }
    }

    /// Run with `cargo test -- --ignored real_installer`.
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "downloads 40 MB"]
    async fn real_installer_works() {
        let tmp = tempfile::tempdir().unwrap();
        let (game, library) = game(tmp.path());
        fs::write(game.path().join("StardewValley"), "original").unwrap();
        fs::write(game.path().join("StardewModdingAPI.dll"), program("4.0.0")).unwrap();

        let installer = Installer::download(&game).await.unwrap();
        installer.run(&game, &library).unwrap();
        let smapi = library.scan().unwrap().smapi.unwrap();
        assert_eq!(smapi.version, installer.version);
        assert_eq!(library.scan().unwrap().mods.len(), 2);
        let backup = game.path().join("StardewValley-original");
        assert_eq!(fs::read_to_string(backup).unwrap(), "original");
        let again = Installer::download(&game).await;
        assert!(matches!(again, Err(Error::SmapiUpToDate(_))));
    }
}
