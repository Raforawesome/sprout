use crate::{Error, GameDir, Result, error::IoContext};
use std::{
    ffi::OsString,
    io,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// How long something that can't start usually takes to give up.
const GRACE: Duration = Duration::from_secs(2);

impl GameDir {
    /// Starts the game with SMAPI, and doesn't wait for it to close. Blocks
    /// for a moment to notice if it fails right away.
    pub fn launch(&self) -> Result<()> {
        let has_smapi = [
            "StardewModdingAPI",
            "StardewModdingAPI.exe",
            "StardewModdingAPI.dll",
        ]
        .iter()
        .any(|name| self.path().join(name).is_file());
        if !has_smapi {
            return Err(Error::SmapiMissing);
        }
        let (program, args) = launcher(self.path(), std::env::consts::OS);
        let mut command = Command::new(&program);
        command.args(args).current_dir(self.path());
        #[cfg(windows)]
        {
            // SMAPI shows its log in a console, which Sprout doesn't have.
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            command.creation_flags(CREATE_NEW_CONSOLE);
        }
        if cfg!(not(windows)) {
            command
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
        }
        start(command).context("start", Path::new(&program))
    }
}

/// The program that starts the game, and its arguments.
fn launcher(game: &Path, os: &str) -> (OsString, Vec<OsString>) {
    let from_steam = game
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case("steamapps"));
    // SMAPI's installer replaces this one, except on Windows.
    let script = game.join("StardewValley").into_os_string();
    // Going through Steam counts playtime and achievements.
    let steam = || vec!["steam://rungameid/413150".into()];
    match os {
        // Steam would start the game without SMAPI here, unless the user has
        // changed its launch options.
        "windows" => (game.join("StardewModdingAPI.exe").into(), vec![]),
        "macos" if from_steam => ("open".into(), steam()),
        // Opens a terminal, which SMAPI shows its log in.
        "macos" => ("open".into(), vec![script]),
        _ if from_steam => ("xdg-open".into(), steam()),
        _ => (script, vec![]),
    }
}

fn start(mut command: Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    let started = Instant::now();
    while started.elapsed() < GRACE {
        if let Some(status) = child.try_wait()? {
            return if status.success() {
                Ok(())
            } else {
                Err(io::Error::other(format!("it stopped with {status}")))
            };
        }
        thread::sleep(Duration::from_millis(50));
    }
    // Finished processes linger on Unix until something waits for them.
    thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn picks_a_launcher_that_includes_smapi() {
        let launcher = |game: &str, os| {
            let (program, args) = launcher(Path::new(game), os);
            let parts = std::iter::once(program).chain(args);
            // Joined paths use this system's separator.
            let parts = parts.map(|part| part.to_string_lossy().replace('\\', "/"));
            parts.collect::<Vec<_>>().join(" ")
        };
        let steam = "/x/SteamApps/common/Stardew Valley";
        let url = "steam://rungameid/413150";
        assert_eq!(launcher(steam, "macos"), format!("open {url}"));
        assert_eq!(launcher(steam, "linux"), format!("xdg-open {url}"));
        assert_eq!(
            launcher(steam, "windows"),
            format!("{steam}/StardewModdingAPI.exe")
        );
        assert_eq!(launcher("/gog", "macos"), "open /gog/StardewValley");
        assert_eq!(launcher("/gog", "linux"), "/gog/StardewValley");
        assert_eq!(launcher("/gog", "windows"), "/gog/StardewModdingAPI.exe");
    }

    #[test]
    fn refuses_to_start_without_smapi() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join("Mods")).unwrap();
        fs::write(tmp.path().join("StardewValley"), "").unwrap();
        let game = GameDir::locate(tmp.path()).unwrap();
        assert!(matches!(game.launch(), Err(Error::SmapiMissing)));
    }

    #[cfg(unix)]
    #[test]
    fn notices_quick_failures_but_does_not_wait_for_the_game() {
        let run = |script: &str| {
            let mut command = Command::new("sh");
            command.args(["-c", script]);
            start(command)
        };
        assert!(run("exit 0").is_ok());
        assert!(run("exit 3").is_err());
        assert!(start(Command::new("/no/such/program")).is_err());
        let started = Instant::now();
        assert!(run("sleep 6").is_ok());
        assert!(started.elapsed() < Duration::from_secs(5));
    }
}
