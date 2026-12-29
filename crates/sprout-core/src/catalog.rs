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
}
