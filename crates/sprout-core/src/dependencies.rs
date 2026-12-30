//! Which mods need which others, by the same rules as SMAPI.

use crate::{Dependency, Manifest, Mod, ModId, Scan, version::precedence};
use std::collections::HashSet;

/// Something an enabled mod needs but doesn't have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmet {
    pub unique_id: String,
    /// The needed mod's name if it's installed, and its ID if it isn't.
    pub name: String,
    pub reason: Reason,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reason {
    NotInstalled,
    Disabled(ModId),
    TooOld { installed: String, minimum: String },
}

impl Manifest {
    fn has_id(&self, id: &str) -> bool {
        self.unique_id
            .as_deref()
            .is_some_and(|own| own.trim().eq_ignore_ascii_case(id))
    }

    /// Versions that can't be understood get the benefit of the doubt.
    fn is_new_enough(&self, dependency: &Dependency) -> bool {
        let minimum = dependency.minimum_version.as_deref().and_then(precedence);
        match (precedence(&self.version), minimum) {
            (Some(installed), Some(minimum)) => installed >= minimum,
            _ => true,
        }
    }
}

impl Scan {
    fn copies<'a>(&'a self, id: &'a str) -> impl Iterator<Item = &'a Mod> {
        self.mods.iter().filter(move |m| m.manifest.has_id(id))
    }

    /// Why SMAPI won't load this mod. Always empty for disabled mods.
    pub fn unmet(&self, m: &Mod) -> Vec<Unmet> {
        if !m.is_enabled() {
            return vec![];
        }
        let mut unmet: Vec<Unmet> = vec![];
        for dependency in m.manifest.dependencies() {
            let is_listed = |u: &Unmet| u.unique_id.eq_ignore_ascii_case(&dependency.unique_id);
            if !unmet.iter().any(is_listed) {
                unmet.extend(self.check(dependency));
            }
        }
        unmet
    }

    fn check(&self, dependency: &Dependency) -> Option<Unmet> {
        let unmet = |name: &str, reason| {
            Some(Unmet {
                unique_id: dependency.unique_id.clone(),
                name: name.to_string(),
                reason,
            })
        };
        let newest = |enabled: bool| {
            self.copies(&dependency.unique_id)
                .filter(|copy| copy.is_enabled() == enabled)
                .max_by_key(|copy| precedence(&copy.manifest.version))
        };
        if let Some(copy) = newest(true) {
            // SMAPI also insists on this for optional ones.
            if copy.manifest.is_new_enough(dependency) {
                return None;
            }
            let reason = Reason::TooOld {
                installed: copy.manifest.version.clone(),
                minimum: dependency.minimum_version.clone().unwrap_or_default(),
            };
            return unmet(&copy.manifest.name, reason);
        }
        if !dependency.is_required {
            return None;
        }
        match newest(false) {
            Some(copy) => unmet(&copy.manifest.name, Reason::Disabled(copy.id.clone())),
            None => unmet(&dependency.unique_id, Reason::NotInstalled),
        }
    }

    /// This mod and the disabled ones it can't load without.
    pub fn with_requirements(&self, id: &ModId) -> Vec<ModId> {
        let mut ids = vec![id.clone()];
        let mut next = 0;
        while let Some(id) = ids.get(next) {
            next += 1;
            let Some(m) = self.mods.iter().find(|m| m.id == *id) else {
                continue;
            };
            let unmet = m.manifest.dependencies().filter_map(|d| self.check(d));
            for Unmet { reason, .. } in unmet {
                if let Reason::Disabled(id) = reason
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        ids
    }

    /// The enabled mods that would stop loading without the given ones,
    /// directly or because of each other.
    pub fn dependents(&self, ids: &[ModId]) -> Vec<&Mod> {
        let mut gone: HashSet<&ModId> = ids.iter().collect();
        let mut dependents = vec![];
        loop {
            let found: Vec<&Mod> = self
                .mods
                .iter()
                .filter(|m| m.is_enabled() && !gone.contains(&m.id))
                .filter(|m| {
                    let mut required = m.manifest.dependencies().filter(|d| d.is_required);
                    required.any(|d| {
                        let copies = self.copies(&d.unique_id);
                        let mut copies = copies.filter(|c| c.is_enabled()).peekable();
                        // One that's missing already doesn't count.
                        copies.peek().is_some() && copies.all(|c| gone.contains(&c.id))
                    })
                })
                .collect();
            if found.is_empty() {
                break;
            }
            gone.extend(found.iter().map(|m| &m.id));
            dependents.extend(found);
        }
        dependents.sort_by_cached_key(|m| m.manifest.name.to_lowercase());
        dependents
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Location::{self, Disabled, Enabled};

    fn scan(mods: &[(&str, Location, &str)]) -> Scan {
        let mods = mods.iter().map(|(name, location, fields)| Mod {
            id: ModId {
                location: *location,
                relative: name.into(),
            },
            manifest: Manifest::parse(&format!(
                r#"{{"Version": "1.0", "Name": "{name}", "UniqueID": "me.{name}", {fields}}}"#
            ))
            .unwrap(),
        });
        Scan {
            mods: mods.collect(),
            ..Scan::default()
        }
    }

    fn needs(ids: &[&str]) -> String {
        let ids = ids.iter().map(|id| format!(r#"{{"UniqueID": "{id}"}}"#));
        let ids: Vec<_> = ids.collect();
        format!(r#""Dependencies": [{}]"#, ids.join(","))
    }

    fn names(mods: Vec<&Mod>) -> Vec<&str> {
        mods.iter().map(|m| m.manifest.name.as_str()).collect()
    }

    #[test]
    fn tells_why_a_mod_will_not_load() {
        let scan = scan(&[
            (
                "Main",
                Enabled,
                r#""ContentPackFor": {"UniqueID": "ME.off"}, "Dependencies": [
                    {"UniqueID": "me.Fine", "MinimumVersion": "1.0.0"},
                    {"UniqueID": "me.Old", "MinimumVersion": "1.5"},
                    {"UniqueID": "me.Gone"},
                    {"UniqueID": "me.gone"},
                    {"UniqueID": "me.Extra", "IsRequired": false},
                    {"UniqueID": "me.Off", "IsRequired": false}
                ]"#,
            ),
            ("Fine", Enabled, ""),
            ("Old", Enabled, ""),
            ("Off", Disabled, &needs(&["me.Gone"])),
        ]);
        let unmet = |id: &str, name: &str, reason| Unmet {
            unique_id: id.into(),
            name: name.into(),
            reason,
        };
        let too_old = Reason::TooOld {
            installed: "1.0".into(),
            minimum: "1.5".into(),
        };
        assert_eq!(
            scan.unmet(&scan.mods[0]),
            [
                unmet("ME.off", "Off", Reason::Disabled(scan.mods[3].id.clone())),
                unmet("me.Old", "Old", too_old),
                unmet("me.Gone", "me.Gone", Reason::NotInstalled),
            ]
        );
        assert_eq!(scan.unmet(&scan.mods[1]), []);
        assert_eq!(scan.unmet(&scan.mods[3]), [], "it's disabled");
    }

    #[test]
    fn optional_mods_may_be_missing_but_not_too_old() {
        let optional = r#""Dependencies": [
            {"UniqueID": "me.B", "MinimumVersion": "2.0", "IsRequired": false}
        ]"#;
        let missing = scan(&[("A", Enabled, optional), ("B", Disabled, "")]);
        assert_eq!(missing.unmet(&missing.mods[0]), []);
        let old = scan(&[("A", Enabled, optional), ("B", Enabled, "")]);
        assert_eq!(old.unmet(&old.mods[0]).len(), 1);
    }

    #[test]
    fn enables_everything_a_mod_needs() {
        let scan = scan(&[
            ("A", Disabled, &needs(&["me.B", "me.On", "me.Gone"])),
            ("B", Disabled, &needs(&["me.C"])),
            ("C", Disabled, &needs(&["me.A"])),
            ("On", Enabled, ""),
            ("Other", Disabled, ""),
        ]);
        let ids = scan.with_requirements(&scan.mods[0].id);
        let expected: Vec<_> = scan.mods[..3].iter().map(|m| m.id.clone()).collect();
        assert_eq!(ids, expected);
    }

    #[test]
    fn finds_mods_that_would_stop_loading() {
        let scan = scan(&[
            ("Base", Enabled, ""),
            (
                "Pack",
                Enabled,
                r#""ContentPackFor": {"UniqueID": "me.base"}"#,
            ),
            ("Addon", Enabled, &needs(&["me.Pack"])),
            ("Off", Disabled, &needs(&["me.Base"])),
            ("Broken", Enabled, &needs(&["me.Gone"])),
            (
                "Optional",
                Enabled,
                r#""Dependencies": [{"UniqueID": "me.Base", "IsRequired": "false"}]"#,
            ),
        ]);
        let of = |i: usize| names(scan.dependents(&[scan.mods[i].id.clone()]));
        assert_eq!(of(0), ["Addon", "Pack"]);
        assert_eq!(of(1), ["Addon"]);
        assert!(of(2).is_empty());
        assert!(of(3).is_empty());
        let both = [scan.mods[0].id.clone(), scan.mods[1].id.clone()];
        assert_eq!(names(scan.dependents(&both)), ["Addon"]);
    }
}
