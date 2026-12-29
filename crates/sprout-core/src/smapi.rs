use crate::{
    Update,
    catalog::web_url,
    version::{is_update, precedence},
};
use std::{fs, path::Path};

/// The copy of SMAPI installed in a game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Smapi {
    pub version: String,
    /// The newer version SMAPI itself found when the game last ran.
    pub known_update: Option<Update>,
}

impl Smapi {
    /// Returns `None` if SMAPI isn't there or its version can't be read.
    pub(crate) fn find(game: &Path) -> Option<Self> {
        // SMAPI was an .exe before it moved to .NET 5.
        ["StardewModdingAPI.dll", "StardewModdingAPI.exe"]
            .into_iter()
            .filter_map(|name| fs::read(game.join(name)).ok())
            .find_map(|program| product_version(&program))
            .map(|version| Self {
                known_update: known_update(game, &version),
                version,
            })
    }

    /// Whether this is at least the version that a mod asks for. Versions that
    /// can't be understood get the benefit of the doubt.
    pub fn satisfies(&self, minimum: &str) -> bool {
        match (precedence(&self.version), precedence(minimum)) {
            (Some(installed), Some(minimum)) => installed >= minimum,
            _ => true,
        }
    }
}

/// Reads the note SMAPI leaves for itself: a version and a link. It outlives
/// the update, so it may be about a version that's installed by now.
fn known_update(game: &Path, installed: &str) -> Option<Update> {
    let note = game.join("smapi-internal/StardewModdingAPI.update.marker");
    let note = fs::read_to_string(note).ok()?;
    let (version, url) = note.trim().split_once('|')?;
    precedence(version)?;
    is_update(installed, version).then_some(Update {
        version: version.to_string(),
        url: web_url(Some(url))?,
    })
}

/// Reads the version from a Windows program's details, which .NET writes on
/// every platform: a UTF-16 name, zeros for alignment, then a UTF-16 value.
fn product_version(program: &[u8]) -> Option<String> {
    let name: Vec<u8> = "ProductVersion\0"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let start = program.windows(name.len()).position(|w| w == name)? + name.len();
    let value: Vec<u16> = program[start..]
        .as_chunks()
        .0
        .iter()
        .map(|unit| u16::from_le_bytes(*unit))
        .skip_while(|unit| *unit == 0)
        .take_while(|unit| *unit != 0)
        .take(100)
        .collect();
    let value = String::from_utf16(&value).ok()?;
    // What follows the plus is the commit it was built from.
    let version = value.split('+').next()?.trim();
    precedence(version).map(|_| version.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(version: &str) -> Vec<u8> {
        let details = format!("ProductVersion\0\0{version}\0\0Assembly Version\0");
        let details = details.encode_utf16().flat_map(u16::to_le_bytes);
        b"MZ?".iter().copied().chain(details).collect()
    }

    #[test]
    fn finds_the_installed_version() {
        let tmp = tempfile::tempdir().unwrap();
        let find = || Smapi::find(tmp.path()).map(|smapi| smapi.version);
        assert_eq!(find(), None);

        fs::write(tmp.path().join("StardewModdingAPI.exe"), program("3.12.8")).unwrap();
        assert_eq!(find().as_deref(), Some("3.12.8"));

        let dll = tmp.path().join("StardewModdingAPI.dll");
        fs::write(&dll, program("4.3.2+7756abe959")).unwrap();
        assert_eq!(find().as_deref(), Some("4.3.2"));
        fs::write(&dll, program("4.0.0-beta.1")).unwrap();
        assert_eq!(find().as_deref(), Some("4.0.0-beta.1"));
    }

    #[test]
    fn repeats_what_smapi_found_until_it_is_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let dll = tmp.path().join("StardewModdingAPI.dll");
        let internal = tmp.path().join("smapi-internal");
        let note = internal.join("StardewModdingAPI.update.marker");
        let find = || Smapi::find(tmp.path()).unwrap().known_update;
        fs::write(&dll, program("4.3.2")).unwrap();
        assert_eq!(find(), None);

        fs::create_dir(&internal).unwrap();
        fs::write(&note, "4.5.2|https://smapi.io").unwrap();
        let update = find().unwrap();
        assert_eq!(
            (update.version.as_str(), update.url.as_str()),
            ("4.5.2", "https://smapi.io")
        );

        fs::write(&dll, program("4.5.2")).unwrap();
        assert_eq!(find(), None);
        fs::write(&dll, program("4.3.2")).unwrap();
        for bad in ["", "4.5.2", "soon|https://smapi.io", "4.5.2|file:///etc"] {
            fs::write(&note, bad).unwrap();
            assert_eq!(find(), None, "{bad}");
        }
    }

    #[test]
    fn ignores_programs_without_a_usable_version() {
        for bytes in [&b""[..], b"MZ", &program(""), &program("unknown")] {
            assert_eq!(product_version(bytes), None);
        }
    }

    #[test]
    fn compares_versions_by_number() {
        let satisfies = |installed: &str, minimum: &str| {
            let smapi = Smapi {
                version: installed.to_string(),
                known_update: None,
            };
            smapi.satisfies(minimum)
        };
        assert!(satisfies("4.3.2", "4.3.2"));
        assert!(satisfies("4.10.0", "4.9"));
        assert!(satisfies("4.1.0", "4.1"));
        assert!(!satisfies("4.3.2", "4.3.10"));
        assert!(!satisfies("4.0.0-beta.1", "4.0.0"));
        assert!(satisfies("4.0.0", "4.0.0-beta.1"));
        assert!(satisfies("4.3.2", "newest"));
    }
}
