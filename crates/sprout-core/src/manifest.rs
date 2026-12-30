use crate::Result;
use serde::{Deserialize, Deserializer};
use serde_json::{Map, Value};

/// The parts of a mod's `manifest.json` that Sprout uses.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    #[serde(rename = "uniqueid")]
    pub unique_id: Option<String>,
    #[serde(rename = "minimumapiversion")]
    pub minimum_api_version: Option<String>,
    /// Where to look for updates, such as `Nexus:541`.
    #[serde(rename = "updatekeys", default, deserialize_with = "strings")]
    pub update_keys: Vec<String>,
}

/// Skips anything unexpected: a mod still works if its update keys don't.
fn strings<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<String>, D::Error> {
    let Value::Array(values) = Value::deserialize(deserializer)? else {
        return Ok(vec![]);
    };
    let strings = values.into_iter().filter_map(|value| match value {
        Value::String(text) => Some(text),
        _ => None,
    });
    Ok(strings.collect())
}

impl Manifest {
    /// Accepts what SMAPI accepts: comments, trailing commas, a leading byte
    /// order mark and property names in any case.
    pub fn parse(text: &str) -> Result<Self> {
        let raw: Map<String, Value> = json5::from_str(text.trim_start_matches('\u{feff}'))?;
        let lowercase: Map<String, Value> = raw
            .into_iter()
            .map(|(key, value)| (key.to_ascii_lowercase(), value))
            .collect();
        // Going back through json5 keeps a single error type for callers.
        Ok(json5::from_str(&Value::Object(lowercase).to_string())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_smapi_leniencies() {
        let text =
            "\u{feff}{ /* hi */ \"name\": \"A\", \"VERSION\": \"1.0\", \"UniqueID\": \"me.a\", }";
        let manifest = Manifest::parse(text).unwrap();
        assert_eq!(manifest.name, "A");
        assert_eq!(manifest.version, "1.0");
        assert_eq!(manifest.unique_id.as_deref(), Some("me.a"));
        assert_eq!(manifest.minimum_api_version, None);
    }

    #[test]
    fn reads_update_keys_without_requiring_them() {
        let keys = |value: &str| {
            let text = format!(r#"{{"Name": "A", "Version": "1", "UpdateKeys": {value}}}"#);
            Manifest::parse(&text).unwrap().update_keys
        };
        assert_eq!(
            keys(r#"["Nexus:1", 2, "GitHub:a/b"]"#),
            ["Nexus:1", "GitHub:a/b"]
        );
        assert!(keys("null").is_empty());
        assert!(keys(r#""Nexus:1""#).is_empty());
    }

    #[test]
    fn rejects_missing_and_malformed_fields() {
        assert!(Manifest::parse(r#"{"Name": "A"}"#).is_err());
        assert!(Manifest::parse(r#"{"Name": "A" "Version": "1"}"#).is_err());
    }
}
