//! Which app the system opens for `nxm://` links.
//!
//! On macOS, the app bundle says that Sprout opens them.

use crate::Result;

#[cfg(any(windows, target_os = "linux"))]
const SCHEME: &str = "nxm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkHandler {
    /// This copy of Sprout.
    Sprout,
    /// Such as another mod manager, or a Sprout in another folder.
    Other,
    Nothing,
}

impl LinkHandler {
    #[cfg(any(windows, target_os = "linux"))]
    pub fn current() -> Self {
        let Ok(exe) = std::env::current_exe() else {
            return Self::Nothing;
        };
        system::System::default().current(SCHEME, &exe)
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn current() -> Self {
        Self::Sprout
    }

    /// Makes this copy of Sprout open the links, for this user only.
    #[cfg(any(windows, target_os = "linux"))]
    pub fn use_sprout() -> Result<()> {
        use crate::Error;
        let exe = std::env::current_exe().map_err(|e| Error::LinkHandler(e.to_string()))?;
        let system = system::System::default();
        system.set(SCHEME, &exe).map_err(Error::LinkHandler)?;
        match system.current(SCHEME, &exe) {
            Self::Sprout => Ok(()),
            _ => Err(Error::LinkHandler(
                "your system settings pick another app for them".into(),
            )),
        }
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn use_sprout() -> Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
mod system {
    use super::LinkHandler;
    use std::path::Path;
    use windows_registry::{CLASSES_ROOT, CURRENT_USER};

    #[derive(Default)]
    pub struct System {}

    fn command(exe: &Path) -> String {
        format!("\"{}\" \"%1\"", exe.display())
    }

    impl System {
        pub fn current(&self, scheme: &str, exe: &Path) -> LinkHandler {
            // Set when the user picks an app in the system's own dialog.
            let choice = format!(
                r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{scheme}\UserChoice"
            );
            let class = CURRENT_USER
                .open(choice)
                .and_then(|key| key.get_string("ProgId"))
                .unwrap_or_else(|_| scheme.to_string());
            // Has both the user's and the computer's classes.
            let opened_by = CLASSES_ROOT
                .open(format!(r"{class}\shell\open\command"))
                .and_then(|key| key.get_string(""));
            match opened_by {
                Ok(opened_by) if opened_by == command(exe) => LinkHandler::Sprout,
                Ok(opened_by) if !opened_by.trim().is_empty() => LinkHandler::Other,
                _ => LinkHandler::Nothing,
            }
        }

        pub fn set(&self, scheme: &str, exe: &Path) -> Result<(), String> {
            let set = || {
                let class = CURRENT_USER.create(format!(r"Software\Classes\{scheme}"))?;
                class.set_string("", "URL:Nexus Mods download")?;
                class.set_string("URL Protocol", "")?;
                class
                    .create(r"shell\open\command")?
                    .set_string("", command(exe))
            };
            set().map_err(|e| e.to_string())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registers_a_scheme() {
            let scheme = format!("sprout-test-{}", std::process::id());
            let (sprout, other) = (Path::new(r"C:\My apps\sprout.exe"), Path::new("vortex.exe"));
            let system = System::default();
            let current = || system.current(&scheme, sprout);
            let before = current();
            system.set(&scheme, other).unwrap();
            let with_other = current();
            system.set(&scheme, sprout).unwrap();
            let with_sprout = current();
            CURRENT_USER
                .remove_tree(format!(r"Software\Classes\{scheme}"))
                .unwrap();
            assert_eq!(
                [before, with_other, with_sprout],
                [
                    LinkHandler::Nothing,
                    LinkHandler::Other,
                    LinkHandler::Sprout
                ]
            );
        }
    }
}

/// The file that tells Linux desktops about an app.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(scheme: &str, exe: &std::path::Path) -> String {
    let mut quoted = String::new();
    for c in exe.display().to_string().chars() {
        match c {
            // Escaped once for the quotes, and again for the file.
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '`' | '$' => quoted.extend([r"\\", &c.to_string()]),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Sprout\n\
         Comment=Installs mods from Nexus Mods\n\
         Exec=\"{quoted}\" %u\n\
         MimeType=x-scheme-handler/{scheme};\n\
         NoDisplay=true\n"
    )
}

#[cfg(target_os = "linux")]
mod system {
    use super::{LinkHandler, desktop_entry};
    use std::{
        fs, io,
        path::{Path, PathBuf},
        process::Command,
    };

    #[derive(Default)]
    pub struct System {
        /// Replaces the user's folders in tests.
        home: Option<PathBuf>,
    }

    impl System {
        fn applications(&self) -> Option<PathBuf> {
            let data = self.home.clone().or_else(dirs::data_dir)?;
            Some(data.join("applications"))
        }

        fn xdg_mime(&self, args: &[&str]) -> io::Result<String> {
            let mut command = Command::new("xdg-mime");
            command.args(args);
            if let Some(home) = &self.home {
                command
                    .env("HOME", home)
                    .env("XDG_DATA_HOME", home)
                    .env("XDG_CONFIG_HOME", home);
            }
            let output = command.output()?;
            if !output.status.success() {
                let message = String::from_utf8_lossy(&output.stderr);
                return Err(io::Error::other(format!("xdg-mime: {}", message.trim())));
            }
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        }

        pub fn current(&self, scheme: &str, exe: &Path) -> LinkHandler {
            let mime = format!("x-scheme-handler/{scheme}");
            let app = self.xdg_mime(&["query", "default", &mime]);
            match app.unwrap_or_default() {
                app if app.is_empty() => LinkHandler::Nothing,
                app if app == file_name(scheme) => {
                    let entry = self
                        .applications()
                        .and_then(|folder| fs::read_to_string(folder.join(app)).ok());
                    // Sprout may have been moved since.
                    if entry == Some(desktop_entry(scheme, exe)) {
                        LinkHandler::Sprout
                    } else {
                        LinkHandler::Other
                    }
                }
                _ => LinkHandler::Other,
            }
        }

        pub fn set(&self, scheme: &str, exe: &Path) -> Result<(), String> {
            let set = || {
                let folder = self.applications().ok_or(io::ErrorKind::NotFound)?;
                fs::create_dir_all(&folder)?;
                let name = file_name(scheme);
                fs::write(folder.join(&name), desktop_entry(scheme, exe))?;
                // Some desktops only look at this cache, others don't have it.
                let _ = Command::new("update-desktop-database")
                    .arg(&folder)
                    .output();
                self.xdg_mime(&["default", &name, &format!("x-scheme-handler/{scheme}")])
            };
            set().map(drop).map_err(|e: io::Error| e.to_string())
        }
    }

    fn file_name(scheme: &str) -> String {
        format!("sprout-{scheme}.desktop")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn registers_a_scheme() {
            let tmp = tempfile::tempdir().unwrap();
            let system = System {
                home: Some(tmp.path().to_path_buf()),
            };
            let sprout = Path::new("/opt/My apps/sprout");
            let current = || system.current("sprout-test", sprout);
            assert_eq!(current(), LinkHandler::Nothing);
            system.set("sprout-test", Path::new("/old/sprout")).unwrap();
            assert_eq!(current(), LinkHandler::Other);
            system.set("sprout-test", sprout).unwrap();
            assert_eq!(current(), LinkHandler::Sprout);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_paths_for_linux_desktops() {
        let entry = desktop_entry("nxm", r#"/My apps/100%/$a"\sprout"#.as_ref());
        let exec = entry.lines().find(|line| line.starts_with("Exec="));
        let expected = r#"Exec="/My apps/100%%/\\$a\\"\\\\sprout" %u"#;
        assert_eq!(exec, Some(expected));
    }
}
