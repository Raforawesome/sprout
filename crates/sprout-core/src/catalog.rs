//! The list of known mods, from SMAPI's public compatibility data.

use crate::{Error, Result};
use serde::Deserialize;
use serde_json::Value;

const URL: &str = "https://raw.githubusercontent.com/Pathoschild/SmapiCompatibilityList/refs/heads/develop/data/mods.jsonc";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Listing {
    pub name: String,
    pub author: String,
    pub id: String,
    nexus: Option<u32>,
    moddrop: Option<u32>,
    curse: Option<u32>,
    url: Option<String>,
    github: Option<String>,
    source: Option<String>,
    status: Option<String>,
    #[serde(rename = "brokeIn")]
    broke_in: Option<String>,
    #[serde(rename = "unofficialUpdate")]
    unofficial_update: Option<Value>,
    summary: Option<String>,
}

/// Why a mod may not work in the current version of the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    Broken,
    /// Broken, but someone else has published a fixed version.
    UnofficialUpdate,
    /// Broken, but another mod can be used instead.
    Replaced,
    Abandoned,
    /// The game or SMAPI does this by itself now.
    Obsolete,
}

/// Where a mod can be found on the web.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModPage {
    pub site: &'static str,
    pub url: String,
}

impl Listing {
    /// Some mods are listed under several names, with the main one first.
    pub fn main_name(&self) -> &str {
        self.name.split(',').next().unwrap_or_default().trim()
    }

    /// Mods that changed their ID are listed with all of them.
    pub fn has_id(&self, id: &str) -> bool {
        let mut ids = self.id.split(',');
        ids.any(|own| own.trim().eq_ignore_ascii_case(id.trim()))
    }

    /// Follows SMAPI's own rules for entries without a status.
    pub fn problem(&self) -> Option<Problem> {
        match self.status.as_deref() {
            Some("broken") => Some(Problem::Broken),
            Some("unofficial") => Some(Problem::UnofficialUpdate),
            Some("workaround") => Some(Problem::Replaced),
            Some("abandoned") => Some(Problem::Abandoned),
            Some("obsolete") => Some(Problem::Obsolete),
            Some(_) => None,
            None if self.unofficial_update.is_some() => Some(Problem::UnofficialUpdate),
            None if self.broke_in.is_some() => Some(Problem::Broken),
            None => None,
        }
    }

    /// Advice about the mod, such as what to use instead.
    pub fn note(&self) -> Option<String> {
        self.summary.as_deref().map(without_links)
    }

    /// The best page for this mod: one with downloads if there is one, and
    /// its source code if there isn't.
    pub fn page(&self) -> Option<ModPage> {
        let page = |site, url| Some(ModPage { site, url });
        if let Some(id) = self.nexus {
            let url = format!("https://www.nexusmods.com/stardewvalley/mods/{id}");
            return page("Nexus Mods", url);
        }
        if let Some(id) = self.moddrop {
            let url = format!("https://www.moddrop.com/stardew-valley/mod/{id}");
            return page("ModDrop", url);
        }
        if let Some(id) = self.curse {
            return page(
                "CurseForge",
                format!("https://www.curseforge.com/projects/{id}"),
            );
        }
        if let Some(url) = web_url(self.url.as_deref()) {
            return page("Website", url);
        }
        if let Some(repo) = &self.github {
            return page("GitHub", format!("https://github.com/{repo}"));
        }
        page("Source code", web_url(self.source.as_deref())?)
    }
}

/// Turns Markdown links into just their text.
fn without_links(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some((before, link)) = rest.split_once('[') {
        let Some((label, after)) = link.split_once("](") else {
            break;
        };
        let Some((_, after)) = after.split_once(')') else {
            break;
        };
        result += before;
        result += label;
        rest = after;
    }
    result + rest
}

/// The list is downloaded, so its links could be anything, such as local files.
pub(crate) fn web_url(url: Option<&str>) -> Option<String> {
    url.filter(|url| url.starts_with("https://") || url.starts_with("http://"))
        .map(str::to_string)
}

pub async fn download() -> Result<String> {
    let response = reqwest::get(URL).await?.error_for_status()?;
    Ok(response.text().await?)
}

/// Takes a while on the full list. Entries that can't be read are skipped.
pub fn parse(text: &str) -> Result<Vec<Listing>> {
    #[derive(Deserialize)]
    struct Catalog {
        mods: Vec<Value>,
    }
    let catalog: Catalog = json5::from_str(text).map_err(Error::Catalog)?;
    Ok(catalog
        .mods
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_bad_entries_but_reports_bad_files() {
        let text = r#"{
            "$schema": "schema.json",
            "mods": [
                { "name": "24h Clock", "author": "Lajna", "id": "Lajna.24hClock", "nexus": 1695 }, // ok
                { "name": "No author" },
            ],
        }"#;
        let mods = parse(text).unwrap();
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0].name, "24h Clock");
        assert!(parse("<html>").is_err());
    }

    #[test]
    fn links_to_the_best_page() {
        let page = |links: &str| {
            let text =
                format!(r#"{{"mods": [{{"name": "A", "author": "B", "id": "c", {links}}}]}}"#);
            let page = parse(&text).unwrap()[0].page();
            page.map(|page| (page.site, page.url))
        };
        let expect = |site, url: &str| Some((site, url.to_string()));

        assert_eq!(
            page(r#""curse": 3, "moddrop": 2, "nexus": 1, "github": "a/b""#),
            expect(
                "Nexus Mods",
                "https://www.nexusmods.com/stardewvalley/mods/1"
            )
        );
        assert_eq!(
            page(r#""nexus": null, "curse": 3, "moddrop": 2"#),
            expect("ModDrop", "https://www.moddrop.com/stardew-valley/mod/2")
        );
        assert_eq!(
            page(r#""curse": 3"#),
            expect("CurseForge", "https://www.curseforge.com/projects/3")
        );
        assert_eq!(
            page(r#""github": "a/b", "url": "https://example.com/mod""#),
            expect("Website", "https://example.com/mod")
        );
        assert_eq!(
            page(r#""github": "a/b", "url": "file:///etc/passwd""#),
            expect("GitHub", "https://github.com/a/b")
        );
        assert_eq!(
            page(r#""source": "https://gitlab.com/a/b""#),
            expect("Source code", "https://gitlab.com/a/b")
        );
        assert_eq!(page(r#""source": "javascript:alert(1)""#), None);
    }

    #[test]
    fn reports_problems_and_notes() {
        let listing = |fields: &str| {
            let text =
                format!(r#"{{"mods": [{{"name": "A, B", "author": "B", "id": "c"{fields}}}]}}"#);
            parse(&text).unwrap().remove(0)
        };
        let problem = |fields: &str| listing(fields).problem();

        assert_eq!(problem(""), None);
        assert_eq!(problem(r#", "status": "ok", "brokeIn": "1.6""#), None);
        assert_eq!(problem(r#", "brokeIn": "1.6""#), Some(Problem::Broken));
        assert_eq!(
            problem(r#", "brokeIn": "1.6", "unofficialUpdate": {"version": "1"}"#),
            Some(Problem::UnofficialUpdate)
        );
        assert_eq!(
            problem(r#", "brokeIn": "1.6", "status": "workaround""#),
            Some(Problem::Replaced)
        );

        assert_eq!(listing("").main_name(), "A");
        let renamed = listing(r#", "id": "me.New, me.Old""#);
        assert!(renamed.has_id("ME.old") && !renamed.has_id("me"));
        assert_eq!(listing("").note(), None);
        let note = listing(r##", "summary": "use [A](#) or [B](https://b.c) [now].""##).note();
        assert_eq!(note.as_deref(), Some("use A or B [now]."));
    }
}
