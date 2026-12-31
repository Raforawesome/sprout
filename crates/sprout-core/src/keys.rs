//! The keys that mods react to, as far as their settings tell.
//!
//! Mods don't declare which of their settings are keys. Those values follow a
//! format of SMAPI's though, such as `LeftShift + F1, ControllerA`.

use crate::{ModId, ModLibrary, Scan, farm::split_words};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

/// SMAPI's names of buttons that can't be anything else in a setting, besides
/// letters, digits (D0 to D9), F1 to F24 and NumPad0 to NumPad9.
const BUTTONS: [&str; 72] = [
    "Tab",
    "CapsLock",
    "Escape",
    "PageUp",
    "PageDown",
    "PrintScreen",
    "NumLock",
    "LeftShift",
    "RightShift",
    "LeftControl",
    "RightControl",
    "LeftAlt",
    "RightAlt",
    "LeftWindows",
    "RightWindows",
    "OemSemicolon",
    "OemPlus",
    "OemComma",
    "OemMinus",
    "OemPeriod",
    "OemQuestion",
    "OemTilde",
    "OemOpenBrackets",
    "OemPipe",
    "OemCloseBrackets",
    "OemQuotes",
    "OemBackslash",
    "OemClear",
    "MouseLeft",
    "MouseRight",
    "MouseMiddle",
    "MouseX1",
    "MouseX2",
    "ControllerA",
    "ControllerB",
    "ControllerX",
    "ControllerY",
    "ControllerBack",
    "ControllerStart",
    "BigButton",
    "DPadUp",
    "DPadDown",
    "DPadLeft",
    "DPadRight",
    "LeftShoulder",
    "RightShoulder",
    "LeftTrigger",
    "RightTrigger",
    "LeftStick",
    "RightStick",
    "LeftThumbstickUp",
    "LeftThumbstickDown",
    "LeftThumbstickLeft",
    "LeftThumbstickRight",
    "RightThumbstickUp",
    "RightThumbstickDown",
    "RightThumbstickLeft",
    "RightThumbstickRight",
    "VolumeMute",
    "VolumeDown",
    "VolumeUp",
    "MediaNextTrack",
    "MediaPreviousTrack",
    "MediaStop",
    "MediaPlayPause",
    "BrowserBack",
    "BrowserForward",
    "BrowserRefresh",
    "BrowserStop",
    "BrowserSearch",
    "BrowserFavorites",
    "BrowserHome",
];

/// These could also be where to show something, for example.
const AMBIGUOUS: [&str; 24] = [
    "Back",
    "Enter",
    "Pause",
    "Space",
    "End",
    "Home",
    "Left",
    "Up",
    "Right",
    "Down",
    "Select",
    "Print",
    "Insert",
    "Delete",
    "Help",
    "Apps",
    "Sleep",
    "Multiply",
    "Add",
    "Separator",
    "Subtract",
    "Decimal",
    "Divide",
    "Scroll",
];

/// Settings with these in their names are about keys.
const HINTS: [&str; 6] = ["key", "button", "bind", "control", "shortcut", "press"];

/// A key, or several held together, and what mods do with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// Such as "Left Shift" and "F1".
    pub parts: Vec<String>,
    /// Ordered by mod.
    pub uses: Vec<KeyUse>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyUse {
    pub mod_id: ModId,
    pub mod_name: String,
    unique_id: String,
    /// What the key does, in the words of the mod if it has any.
    pub label: String,
    pub description: Option<String>,
}

impl Key {
    pub fn name(&self) -> String {
        self.parts.join(" + ")
    }

    fn mods(&self) -> BTreeSet<String> {
        let ids = self.uses.iter().map(|u| u.unique_id.to_lowercase());
        ids.collect()
    }

    /// Whether several mods react to it.
    pub fn is_shared(&self) -> bool {
        self.mods().len() > 1
    }

    /// Stands for these mods sharing this key. It changes when another mod
    /// starts to use the key.
    pub fn share_id(&self) -> String {
        let mods: Vec<_> = self.mods().into_iter().collect();
        format!("{}: {}", self.name(), mods.join(", "))
    }
}

impl ModLibrary {
    /// Reads the settings of all enabled mods. Mods only have some once they
    /// ran in the game.
    pub fn keys(&self, scan: &Scan) -> Vec<Key> {
        let mut keys: BTreeMap<Vec<String>, Vec<KeyUse>> = BTreeMap::new();
        for m in scan.mods.iter().filter(|m| m.is_enabled()) {
            let folder = self.path_of(&m.id);
            let Some(config) = read(&folder.join("config.json")) else {
                continue;
            };
            let mut found = vec![];
            find(&config, &mut vec![], &mut found);
            if found.is_empty() {
                continue;
            }
            let texts = Texts::read(&folder);
            let unique_id = m.manifest.unique_id.as_ref();
            let unique_id = unique_id.unwrap_or(&m.manifest.name);
            for (setting, combos) in found {
                let (label, description) = texts.describe(&setting);
                for combo in combos {
                    let uses = keys.entry(combo).or_default();
                    uses.push(KeyUse {
                        mod_id: m.id.clone(),
                        mod_name: m.manifest.name.clone(),
                        unique_id: unique_id.clone(),
                        label: label.clone(),
                        description: description.clone(),
                    });
                }
            }
        }
        let keys = keys.into_iter().map(|(parts, uses)| Key { parts, uses });
        let mut keys: Vec<_> = keys.collect();
        keys.sort_by_key(|key| (key.parts.len(), key.name().to_lowercase()));
        keys
    }
}

/// Mods' files can have comments and trailing commas.
fn read(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    // The strict parser is much faster.
    let strict = serde_json::from_str(text).ok();
    strict.or_else(|| json5::from_str(text).ok())
}

type Setting = (Vec<String>, BTreeSet<Vec<String>>);

fn find(value: &Value, path: &mut Vec<String>, found: &mut Vec<Setting>) {
    match value {
        Value::Object(values) => {
            for (name, value) in values {
                path.push(name.clone());
                find(value, path, found);
                path.pop();
            }
        }
        Value::Array(values) => {
            for value in values {
                find(value, path, found);
            }
        }
        Value::String(text) => {
            let setting = path.join(" ").to_lowercase();
            let has_hint = HINTS.iter().any(|hint| setting.contains(hint));
            if let Some(combos) = parse(text, has_hint).filter(|combos| !combos.is_empty()) {
                found.push((path.clone(), combos));
            }
        }
        _ => {}
    }
}

/// Returns `None` if it isn't about keys. "None" is, but has no combos.
fn parse(text: &str, has_hint: bool) -> Option<BTreeSet<Vec<String>>> {
    let mut combos = BTreeSet::new();
    for combo in text.split(',') {
        if combo.trim().eq_ignore_ascii_case("none") {
            continue;
        }
        let parts = combo.split('+').map(|part| button(part.trim(), has_hint));
        let mut parts: Vec<_> = parts.collect::<Option<_>>()?;
        // The order doesn't matter, but modifiers read better in front.
        parts.sort_by_key(|part| (!is_modifier(part), part.clone()));
        parts.dedup();
        combos.insert(parts);
    }
    Some(combos)
}

fn is_modifier(name: &str) -> bool {
    ["Ctrl", "Shift", "Alt", "Windows"]
        .iter()
        .any(|modifier| name.ends_with(modifier))
}

/// Returns what people call the button.
fn button(id: &str, has_hint: bool) -> Option<String> {
    let numbered = |prefix: &str, numbers: std::ops::RangeInclusive<u8>| {
        let start = id.get(..prefix.len())?;
        let digits = &id[prefix.len()..];
        let is_number = !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit());
        let number = digits.parse().ok().filter(|n| numbers.contains(n))?;
        (is_number && start.eq_ignore_ascii_case(prefix)).then_some(number)
    };
    if id.len() == 1 && id.chars().all(|c| c.is_ascii_alphabetic()) {
        return Some(id.to_uppercase());
    }
    if let Some(number) = numbered("D", 0..=9) {
        return Some(number.to_string());
    }
    if let Some(number) = numbered("F", 1..=24) {
        return Some(format!("F{number}"));
    }
    if let Some(number) = numbered("NumPad", 0..=9) {
        return Some(format!("Numpad {number}"));
    }
    let ambiguous = AMBIGUOUS.iter().filter(|_| has_hint);
    let mut known = BUTTONS.iter().chain(ambiguous);
    let known = known.find(|known| known.eq_ignore_ascii_case(id))?;
    let name = match *known {
        "Back" => "Backspace",
        "LeftControl" => "Left Ctrl",
        "RightControl" => "Right Ctrl",
        "OemSemicolon" => ";",
        "OemPlus" => "=",
        "OemComma" => ",",
        "OemMinus" => "-",
        "OemPeriod" => ".",
        "OemQuestion" => "/",
        "OemTilde" => "`",
        "OemOpenBrackets" => "[",
        "OemCloseBrackets" => "]",
        "OemPipe" | "OemBackslash" => "\\",
        "OemQuotes" => "'",
        "MouseLeft" => "Left Click",
        "MouseRight" => "Right Click",
        "MouseMiddle" => "Middle Click",
        "MouseX1" => "Mouse 4",
        "MouseX2" => "Mouse 5",
        "DPadUp" => "D-Pad Up",
        "DPadDown" => "D-Pad Down",
        "DPadLeft" => "D-Pad Left",
        "DPadRight" => "D-Pad Right",
        "Multiply" => "Numpad *",
        "Add" => "Numpad +",
        "Subtract" => "Numpad -",
        "Decimal" => "Numpad .",
        "Divide" => "Numpad /",
        other => return Some(split_words(other)),
    };
    Some(name.to_string())
}

/// What a mod says in the game. Many have names for their settings there, for
/// showing them in Generic Mod Config Menu.
#[derive(Default)]
struct Texts {
    /// By the setting's name as in [`plain`].
    names: BTreeMap<String, String>,
    descriptions: BTreeMap<String, String>,
}

/// "toggle-ui-key" and "ToggleUi" become "toggleui".
fn plain(name: &str) -> String {
    let name: String = name.chars().filter(|c| c.is_alphanumeric()).collect();
    let name = name.to_lowercase();
    let endings = ["keybind", "hotkey", "button", "key"];
    let shorter = endings.iter().find_map(|end| name.strip_suffix(end));
    match shorter {
        Some(shorter) if !shorter.is_empty() => shorter.to_string(),
        _ => name,
    }
}

impl Texts {
    fn read(folder: &Path) -> Self {
        let mut texts = Self::default();
        let Some(Value::Object(all)) = read(&folder.join("i18n").join("default.json")) else {
            return texts;
        };
        for (key, text) in &all {
            let about_settings = ["config", "option", "setting", "gmcm"];
            let key = key.to_lowercase();
            if !about_settings.iter().any(|about| key.contains(about)) {
                continue;
            }
            // Those with placeholders make no sense on their own.
            let Some(text) = text.as_str().filter(|t| !t.contains("{{")) else {
                continue;
            };
            let mut parts: Vec<_> = key.split('.').collect();
            let target = match parts.last().copied() {
                Some("name" | "title" | "label") => {
                    parts.pop();
                    &mut texts.names
                }
                Some("desc" | "description" | "tooltip") => {
                    parts.pop();
                    &mut texts.descriptions
                }
                _ if key.starts_with("config") => &mut texts.names,
                _ => continue,
            };
            if let Some(setting) = parts.last() {
                target.insert(plain(setting), text.trim().to_string());
            }
        }
        texts
    }

    /// The name and description of a setting.
    fn describe(&self, path: &[String]) -> (String, Option<String>) {
        let setting = path.last().map(String::as_str).unwrap_or_default();
        let wanted = plain(setting);
        let similar = || {
            let mut similar = self
                .names
                .keys()
                .filter(|name| name.starts_with(&wanted) || name.ends_with(&wanted));
            // Only if there's no doubt.
            similar.next().filter(|_| similar.next().is_none())
        };
        let found = self.names.get_key_value(&wanted).map(|(name, _)| name);
        match found.or_else(similar) {
            Some(name) => (
                self.names[name].clone(),
                self.descriptions.get(name).cloned(),
            ),
            None => (split_words(setting), None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DataDir;

    fn combos(text: &str) -> Vec<String> {
        let combos = parse(text, true).unwrap();
        combos.iter().map(|parts| parts.join(" + ")).collect()
    }

    #[test]
    fn reads_the_format_of_smapi() {
        assert_eq!(combos("B"), ["B"]);
        assert_eq!(
            combos("F1 + leftshift, LeftStick"),
            ["Left Shift + F1", "Left Stick"]
        );
        assert_eq!(combos("D1, NumPad2, OemPipe"), ["1", "Numpad 2", "\\"]);
        assert!(combos("None").is_empty());
        for other in [
            "", "Hello", "F25", "D10", "1", "B, or so", "ä", "Déjà", "true",
        ] {
            assert_eq!(parse(other, true), None, "{other}");
        }
        assert_eq!(parse("Left", false), None, "could be a position");
        assert_eq!(combos("Left"), ["Left"]);
    }

    #[test]
    fn finds_keys_that_mods_share() {
        let tmp = tempfile::tempdir().unwrap();
        let mods = tmp.path().join("game").join("Mods");
        let add = |name: &str, config: &str, texts: &str| {
            let folder = mods.join(name);
            fs::create_dir_all(folder.join("i18n")).unwrap();
            let manifest = format!(
                r#"{{"Name":"{name}","Author":"A","Version":"1.0.0","Description":"","UniqueID":"A.{name}"}}"#
            );
            fs::write(folder.join("manifest.json"), manifest).unwrap();
            fs::write(folder.join("config.json"), config).unwrap();
            fs::write(folder.join("i18n").join("default.json"), texts).unwrap();
        };
        add(
            "Chests",
            r#"{"Range":"Up","Controls":{"Toggle":"B","PrevChest":"Left","Sort":"None"}}"#,
            r#"{
                // A comment, and a trailing comma.
                "config.toggle-ui-key.name": "Toggle UI",
                "config.toggle-ui-key.desc": "Shows the chests.",
                "config.navigate-prev-chest.name": "Previous chest",
            }"#,
        );
        add(
            "Speed",
            r#"{"Keys":{"ReloadConfig":"B","Freeze":"N, B"}}"#,
            r#"{"icon.freeze.name": "Not a setting"}"#,
        );
        add("Broken", "{oops", "{}");

        let data = DataDir::open(tmp.path().join("data")).unwrap();
        let library = ModLibrary {
            mods_dir: mods.clone(),
            disabled_dir: data.disabled_mods_dir(),
        };
        fs::create_dir_all(data.disabled_mods_dir()).unwrap();
        let scan = library.scan().unwrap();
        let keys = library.keys(&scan);

        let names: Vec<_> = keys.iter().map(Key::name).collect();
        assert_eq!(names, ["B", "Left", "N"]);
        let uses: Vec<_> = keys[0]
            .uses
            .iter()
            .map(|u| (&*u.mod_name, &*u.label, u.description.as_deref()))
            .collect();
        assert_eq!(
            uses,
            [
                ("Chests", "Toggle UI", Some("Shows the chests.")),
                ("Speed", "Freeze", None),
                ("Speed", "Reload Config", None),
            ]
        );
        assert_eq!(keys[1].uses[0].label, "Previous chest");
        assert!(keys[0].is_shared());
        assert!(!keys[2].is_shared());
        assert_eq!(keys[0].share_id(), "B: a.chests, a.speed");

        // Disabled mods don't react to anything.
        library.set_enabled(&scan.mods[2].id, false).unwrap();
        let keys = library.keys(&library.scan().unwrap());
        assert!(!keys[0].is_shared());
    }
}
