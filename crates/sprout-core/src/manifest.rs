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
    /// The mod that reads this one, if this is a content pack.
    #[serde(
        rename = "contentpackfor",
        default,
        deserialize_with = "content_pack_for"
    )]
    content_pack_for: Option<Dependency>,
    #[serde(default, deserialize_with = "dependencies")]
    dependencies: Vec<Dependency>,
}

/// Another mod that a mod uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dependency {
    pub unique_id: String,
    pub minimum_version: Option<String>,
    pub is_required: bool,
}

impl Dependency {
    fn read(value: Value) -> Option<Self> {
        let Value::Object(fields) = value else {
            return None;
        };
        let fields = lowercase_keys(fields);
        let text = |key: &str| {
            let text = fields.get(key)?.as_str()?.trim();
            (!text.is_empty()).then(|| text.to_string())
        };
        let is_optional = match fields.get("isrequired") {
            Some(Value::Bool(required)) => !required,
            Some(Value::String(text)) => text.trim().eq_ignore_ascii_case("false"),
            _ => false,
        };
        Some(Self {
            unique_id: text("uniqueid")?,
            minimum_version: text("minimumversion"),
            is_required: !is_optional,
        })
    }
}

fn content_pack_for<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Option<Dependency>, D::Error> {
    let dependency = Dependency::read(Value::deserialize(deserializer)?);
    Ok(dependency.map(|dependency| Dependency {
        is_required: true,
        ..dependency
    }))
}

fn dependencies<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<Vec<Dependency>, D::Error> {
    let Value::Array(values) = Value::deserialize(deserializer)? else {
        return Ok(vec![]);
    };
    Ok(values.into_iter().filter_map(Dependency::read).collect())
}

fn lowercase_keys(fields: Map<String, Value>) -> Map<String, Value> {
    fields
        .into_iter()
        .map(|(key, value)| (key.to_ascii_lowercase(), value))
        .collect()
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
        let lowercase = lowercase_keys(raw);
        // Going back through json5 keeps a single error type for callers.
        Ok(json5::from_str(&Value::Object(lowercase).to_string())?)
    }

    /// The other mods this one uses, including the one it's a content pack for.
    pub fn dependencies(&self) -> impl Iterator<Item = &Dependency> {
        self.content_pack_for.iter().chain(&self.dependencies)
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
    fn skips_dependencies_it_cannot_read() {
        let text = r#"{
            "Name": "A", "Version": "1",
            "contentPackFor": {"uniqueid": " me.a ", "MINIMUMVERSION": "2.0"},
            "Dependencies": [{"UniqueId": "me.b", "isRequired": false}, "me.c", {"UniqueID": ""}]
        }"#;
        let manifest = Manifest::parse(text).unwrap();
        let found: Vec<_> = manifest
            .dependencies()
            .map(|d| (&*d.unique_id, d.minimum_version.as_deref(), d.is_required))
            .collect();
        assert_eq!(found, [("me.a", Some("2.0"), true), ("me.b", None, false)]);

        let odd = r#"{"Name": "A", "Version": "1", "ContentPackFor": "x", "Dependencies": null}"#;
        assert_eq!(Manifest::parse(odd).unwrap().dependencies().count(), 0);
    }

    #[test]
    fn rejects_missing_and_malformed_fields() {
        assert!(Manifest::parse(r#"{"Name": "A"}"#).is_err());
        assert!(Manifest::parse(r#"{"Name": "A" "Version": "1"}"#).is_err());
    }
}
