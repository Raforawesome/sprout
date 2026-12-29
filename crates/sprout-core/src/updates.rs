//! Finds newer versions of mods and SMAPI, using SMAPI's own update service.

use crate::{Error, Manifest, Result, Scan, Smapi, catalog::web_url, version};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

const URL: &str = "https://smapi.io/api/v4.0.0/mods";
const SMAPI_ID: &str = "Pathoschild.SMAPI";
/// Sent if SMAPI isn't installed, because the service needs a version.
const DEFAULT_SMAPI_VERSION: &str = "4.0.0";

/// A newer version and the page to get it from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub url: String,
}

/// A mod that may or may not have an update.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unchecked {
    pub name: String,
    /// Shown after the name, like a log message.
    pub reason: String,
}

/// What a check found. It stays correct when mods are changed afterwards,
/// since updates are compared with the version that's installed by then.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Updates {
    /// By lowercase mod ID.
    found: HashMap<String, Update>,
    pub unchecked: Vec<Unchecked>,
}

impl Updates {
    pub fn for_mod(&self, manifest: &Manifest) -> Option<&Update> {
        self.newer_than(manifest.unique_id.as_deref()?, &manifest.version)
    }

    pub fn for_smapi(&self, smapi: &Smapi) -> Option<&Update> {
        self.newer_than(SMAPI_ID, &smapi.version)
    }

    fn newer_than(&self, id: &str, installed: &str) -> Option<&Update> {
        self.found
            .get(&id.trim().to_lowercase())
            .filter(|update| version::is_update(installed, &update.version))
    }
}

/// Sends the IDs and versions of all mods to smapi.io, as SMAPI does itself
/// whenever the game starts.
pub async fn check(scan: &Scan) -> Result<Updates> {
    let (request, unchecked) = prepare(scan);
    let answers = send(&request).await.map_err(Error::Updates)?;
    Ok(interpret(&request, answers, unchecked))
}

async fn send(request: &Request) -> reqwest::Result<Vec<Answer>> {
    reqwest::Client::new()
        .post(URL)
        .timeout(Duration::from_secs(30))
        .json(request)
        .send()
        .await?
        .error_for_status()?
        .json()
        .await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    mods: Vec<Query>,
    api_version: String,
    platform: &'static str,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Query {
    #[serde(skip)]
    name: String,
    id: String,
    update_keys: Vec<String>,
    installed_version: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answer {
    id: String,
    suggested_update: Option<Suggestion>,
    #[serde(default)]
    errors: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Suggestion {
    version: String,
    url: String,
}

/// Leaves out mods the service can't handle: a single invalid version makes it
/// return nothing at all, for any mod.
fn prepare(scan: &Scan) -> (Request, Vec<Unchecked>) {
    let mut unchecked = vec![];
    // The service gives one answer per ID, whatever its case.
    let mut queries = BTreeMap::<String, Query>::new();

    let smapi = scan.smapi.as_ref().map(|smapi| smapi.version.clone());
    let smapi = smapi.filter(|version| version::is_strictly_valid(version));
    if let Some(version) = &smapi {
        let query = Query {
            name: "SMAPI".into(),
            id: SMAPI_ID.into(),
            update_keys: vec!["GitHub:Pathoschild/SMAPI".into()],
            installed_version: version.clone(),
        };
        queries.insert(SMAPI_ID.to_lowercase(), query);
    }

    for Manifest {
        name,
        version,
        unique_id,
        update_keys,
        ..
    } in scan.mods.iter().map(|m| &m.manifest)
    {
        let mut skip = |reason: String| {
            unchecked.push(Unchecked {
                name: name.clone(),
                reason,
            });
        };
        let id = unique_id.as_deref().unwrap_or_default().trim();
        if id.is_empty() {
            skip("has no ID".into());
            continue;
        }
        if !version::is_strictly_valid(version) {
            skip(format!("invalid version \"{version}\""));
            continue;
        }
        let query = Query {
            name: name.clone(),
            id: id.to_string(),
            update_keys: update_keys.clone(),
            installed_version: version.trim().to_string(),
        };
        // Of two copies, the older one is sure to be offered any update.
        let is_oldest = queries.get(&id.to_lowercase()).is_none_or(|other| {
            version::precedence(version) < version::precedence(&other.installed_version)
        });
        if is_oldest {
            queries.insert(id.to_lowercase(), query);
        }
    }

    let request = Request {
        mods: queries.into_values().collect(),
        api_version: smapi.unwrap_or_else(|| DEFAULT_SMAPI_VERSION.into()),
        platform: match std::env::consts::OS {
            "macos" => "Mac",
            "windows" => "Windows",
            _ => "Linux",
        },
    };
    (request, unchecked)
}

fn interpret(request: &Request, answers: Vec<Answer>, unchecked: Vec<Unchecked>) -> Updates {
    let mut answers: HashMap<String, Answer> = answers
        .into_iter()
        .map(|answer| (answer.id.to_lowercase(), answer))
        .collect();
    let mut updates = Updates {
        found: HashMap::new(),
        unchecked,
    };
    for query in &request.mods {
        let id = query.id.to_lowercase();
        let reason = match answers.remove(&id) {
            None => "no response from the update service".to_string(),
            Some(answer) => {
                let suggested = answer.suggested_update.and_then(|update| {
                    Some(Update {
                        url: web_url(Some(&update.url))?,
                        version: update.version,
                    })
                });
                if let Some(update) = suggested {
                    updates.found.insert(id, update);
                    continue;
                }
                if !answer.errors.is_empty() {
                    answer.errors.join(" ")
                } else if query.update_keys.is_empty() && !id.starts_with("smapi.") {
                    // Mods that come with SMAPI are updated along with it.
                    "has no update keys".to_string()
                } else {
                    continue;
                }
            }
        };
        updates.unchecked.push(Unchecked {
            name: query.name.clone(),
            reason,
        });
    }
    updates
        .unchecked
        .sort_by_cached_key(|mod_| mod_.name.to_lowercase());
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DataDir, GameDir, ModLibrary};
    use std::fs;

    /// Scans real folders holding one mod for each set of manifest fields.
    fn scan(smapi: Option<&str>, mods: &[&str]) -> Scan {
        let tmp = tempfile::tempdir().unwrap();
        fs::write(tmp.path().join("StardewValley"), "").unwrap();
        fs::create_dir(tmp.path().join("Mods")).unwrap();
        for (i, fields) in mods.iter().enumerate() {
            let dir = tmp.path().join(format!("Mods/{i}"));
            fs::create_dir(&dir).unwrap();
            let manifest = format!(r#"{{"Name": "{i}", {fields}}}"#);
            fs::write(dir.join("manifest.json"), manifest).unwrap();
        }
        let data = DataDir::open(tmp.path().join("data")).unwrap();
        let library = ModLibrary::open(&GameDir::locate(tmp.path()).unwrap(), &data).unwrap();
        let mut scan = library.scan().unwrap();
        assert_eq!(scan.mods.len(), mods.len());
        scan.smapi = smapi.map(|version| Smapi {
            version: version.into(),
            known_update: None,
        });
        scan
    }

    fn run(scan: &Scan, answers: &str) -> Updates {
        let (request, unchecked) = prepare(scan);
        interpret(&request, serde_json::from_str(answers).unwrap(), unchecked)
    }

    fn unchecked(updates: &Updates) -> Vec<&str> {
        updates.unchecked.iter().map(|m| m.name.as_str()).collect()
    }

    #[test]
    fn sends_what_the_service_expects() {
        let scan = scan(
            Some("4.3.2"),
            &[
                r#""Version": "1.0", "UniqueID": "a.b", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "0.9", "UniqueID": "A.B", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "1.0.0.5", "UniqueID": "bad.version""#,
                r#""Version": "1.0""#,
            ],
        );
        let (request, unchecked) = prepare(&scan);
        let mut json = serde_json::to_value(&request).unwrap();
        json.as_object_mut().unwrap().remove("platform");
        assert_eq!(
            json,
            serde_json::json!({
                "apiVersion": "4.3.2",
                "mods": [
                    {"id": "A.B", "installedVersion": "0.9", "updateKeys": ["Nexus:4"]},
                    {
                        "id": "Pathoschild.SMAPI",
                        "installedVersion": "4.3.2",
                        "updateKeys": ["GitHub:Pathoschild/SMAPI"],
                    },
                ],
            })
        );
        let names: Vec<_> = unchecked.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["2", "3"]);
        assert_eq!(unchecked[0].reason, "invalid version \"1.0.0.5\"");
        assert_eq!(unchecked[1].reason, "has no ID");
    }

    #[test]
    fn matches_updates_to_installed_versions() {
        let scan = scan(
            Some("4.3.2"),
            &[
                r#""Version": "1.0", "UniqueID": "a.b", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "2.0", "UniqueID": "A.B", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "1.0", "UniqueID": "c.d", "UpdateKeys": ["Nexus:5"]"#,
            ],
        );
        let updates = run(
            &scan,
            r#"[
                {"id": "Pathoschild.SMAPI", "suggestedUpdate": {"version": "4.5.2", "url": "https://smapi.io"}, "errors": []},
                {"id": "a.B", "suggestedUpdate": {"version": "2.0.0", "url": "https://example.com"}, "errors": []},
                {"id": "c.d", "errors": []}
            ]"#,
        );
        let version = |i: usize| Some(&updates.for_mod(&scan.mods[i].manifest)?.version);
        assert_eq!(version(0).map(String::as_str), Some("2.0.0"));
        assert_eq!(version(1), None, "already has it");
        assert_eq!(version(2), None);
        let smapi = updates.for_smapi(scan.smapi.as_ref().unwrap()).unwrap();
        assert_eq!(smapi.version, "4.5.2");
        assert_eq!(updates.unchecked, []);
    }

    #[test]
    fn never_mistakes_silence_for_being_up_to_date() {
        let scan = scan(
            None,
            &[
                r#""Version": "1.0", "UniqueID": "a.a", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "1.0", "UniqueID": "b.b""#,
                r#""Version": "1.0", "UniqueID": "c.c", "UpdateKeys": ["junk"]"#,
                r#""Version": "1.0", "UniqueID": "d.d", "UpdateKeys": ["Nexus:4"]"#,
                r#""Version": "1.0", "UniqueID": "SMAPI.SaveBackup""#,
            ],
        );
        assert_eq!(unchecked(&run(&scan, "[]")), ["0", "1", "2", "3", "4"]);

        let updates = run(
            &scan,
            r#"[
                {"id": "a.a", "errors": []},
                {"id": "b.b", "errors": []},
                {"id": "c.c", "errors": ["Bad key."]},
                {"id": "d.d", "suggestedUpdate": {"version": "2.0", "url": "file:///etc"}, "errors": ["Bad link."]},
                {"id": "SMAPI.SaveBackup", "errors": []}
            ]"#,
        );
        assert_eq!(unchecked(&updates), ["1", "2", "3"]);
        assert_eq!(updates.found, HashMap::new());
    }

    /// Run with `cargo test -- --ignored real_service`.
    #[tokio::test]
    #[ignore = "needs the internet"]
    async fn real_service_answers() {
        let scan = scan(
            Some("4.0.0"),
            &[
                r#""Version": "1.0.0", "UniqueID": "Pathoschild.LookupAnything", "UpdateKeys": ["Nexus:541"]"#,
                r#""Version": "1.0.0.5", "UniqueID": "bad.version""#,
            ],
        );
        let updates = check(&scan).await.unwrap();
        assert!(updates.for_mod(&scan.mods[0].manifest).is_some());
        assert!(updates.for_smapi(scan.smapi.as_ref().unwrap()).is_some());
        assert_eq!(unchecked(&updates), ["1"]);
    }
}
