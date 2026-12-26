//! Built-in list of tweaks. The helper accepts IDs from this list and nothing else.

use crate::model::*;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use ts_rs::TS;

const FILES: &[&str] = &[
    include_str!("../../catalog/selftest.json"),
    include_str!("../../catalog/privacy.json"),
    include_str!("../../catalog/services.json"),
    include_str!("../../catalog/apps.json"),
    include_str!("../../catalog/updates.json"),
    include_str!("../../catalog/network.json"),
    include_str!("../../catalog/gaming.json"),
];

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
#[ts(export)]
pub struct Supported {
    pub min_build: u32,
    pub max_build: Option<u32>,
    /// Edition IDs as reported by Windows, or `*` for all.
    pub editions: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TweakOp {
    pub target: Target,
    pub apply: State,
    /// `None` when Windows has no fixed default for this item.
    pub windows_default: Option<State>,
    /// Windows treats a missing value the same as the default.
    #[serde(default)]
    pub absent_is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Tweak {
    pub id: String,
    pub module: String,
    pub string_key: String,
    /// Set for items built at run time, which have no `string_key` text.
    #[serde(default)]
    pub label: Option<String>,
    pub risk: Risk,
    pub reversibility: Reversibility,
    pub scope: Scope,
    pub requires: Requires,
    pub supported: Supported,
    pub operations: Vec<TweakOp>,
}

impl TweakOp {
    pub fn new(target: Target, apply: State) -> Self {
        Self {
            target,
            apply,
            windows_default: None,
            absent_is_default: false,
        }
    }

    /// Whether a state is what Windows would have by itself, if that is known.
    pub fn is_default(&self, current: &State) -> bool {
        self.windows_default.as_ref().is_none_or(|default| {
            current.matches(default) || (self.absent_is_default && !current.exists)
        })
    }
}

impl Tweak {
    /// A safe, reversible per-user change of something that was found on this PC.
    pub fn found(module: &str, id: String, label: String, operations: Vec<TweakOp>) -> Self {
        Self {
            id,
            module: module.to_owned(),
            string_key: String::new(),
            label: Some(label),
            risk: Risk::Safe,
            reversibility: Reversibility::Full,
            scope: Scope::User,
            requires: Requires::None,
            supported: Supported {
                min_build: 0,
                max_build: None,
                editions: vec!["*".into()],
            },
            operations,
        }
    }

    /// Whether some edition of Windows could offer both items.
    fn overlaps(&self, other: &Self) -> bool {
        let (a, b) = (&self.supported.editions, &other.supported.editions);
        let any = |list: &[String]| list.iter().any(|e| e == "*");
        any(a) || any(b) || a.iter().any(|e| b.contains(e))
    }

    pub fn supports(&self, system: &SystemInfo) -> bool {
        let s = &self.supported;
        system.os_build >= s.min_build
            && s.max_build.is_none_or(|max| system.os_build <= max)
            && s.editions
                .iter()
                .any(|e| e == "*" || e.eq_ignore_ascii_case(&system.edition))
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CatalogFile {
    schema_version: u32,
    tweaks: Vec<Tweak>,
}

#[derive(Debug, Clone)]
pub struct Catalog {
    pub tweaks: Vec<Tweak>,
}

impl Catalog {
    pub fn builtin() -> Result<Self> {
        let mut tweaks = Vec::new();
        for text in FILES {
            let file: CatalogFile =
                serde_json::from_str(text).map_err(|e| Error::Invalid(format!("catalog: {e}")))?;
            if file.schema_version != SCHEMA_VERSION {
                return Err(Error::Invalid("catalog: unknown schema version".into()));
            }
            tweaks.extend(file.tweaks);
        }
        Self::new(tweaks)
    }

    pub fn new(tweaks: Vec<Tweak>) -> Result<Self> {
        let mut ids = HashSet::new();
        let mut targets: HashMap<String, Vec<&Tweak>> = HashMap::new();
        for tweak in &tweaks {
            let fail = |why: &str| Err(Error::Invalid(format!("catalog item {}: {why}", tweak.id)));
            if !ids.insert(tweak.id.as_str()) {
                return fail("duplicate ID");
            }
            if tweak.operations.is_empty() {
                return fail("no operations");
            }
            for op in &tweak.operations {
                // Two tweaks sharing a target could not be undone independently.
                let owners = targets.entry(op.target.id()).or_default();
                if owners.iter().any(|o| o.overlaps(tweak)) {
                    return fail("target is already used by another item");
                }
                owners.push(tweak);
                let is_machine = !matches!(
                    op.target,
                    Target::PowerPlan
                        | Target::App { .. }
                        | Target::Registry {
                            hive: Hive::HKCU,
                            ..
                        }
                );
                if is_machine != (tweak.scope == Scope::Machine) {
                    return fail("scope does not match its target");
                }
                for state in std::iter::once(&op.apply).chain(&op.windows_default) {
                    if !op.target.fits(state) {
                        return fail("value does not fit its target");
                    }
                }
            }
        }
        Ok(Self { tweaks })
    }

    pub fn get(&self, id: &str) -> Result<&Tweak> {
        self.tweaks
            .iter()
            .find(|t| t.id == id)
            .ok_or_else(|| Error::UnknownTweak(id.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_is_valid() {
        assert!(!Catalog::builtin().unwrap().tweaks.is_empty());
    }

    #[test]
    fn rejects_shared_targets() {
        let tweak = Catalog::builtin().unwrap().tweaks[0].clone();
        let mut copy = tweak.clone();
        copy.id = "other".into();
        assert!(Catalog::new(vec![tweak, copy]).is_err());
    }

    #[test]
    fn support_range_and_edition() {
        let mut tweak = Catalog::builtin().unwrap().tweaks[0].clone();
        tweak.supported = Supported {
            min_build: 22000,
            max_build: Some(26100),
            editions: vec!["Professional".into()],
        };
        let on = |os_build, edition: &str| {
            tweak.supports(&SystemInfo {
                os_build,
                edition: edition.into(),
            })
        };
        assert!(on(22631, "professional"));
        assert!(!on(19045, "Professional"));
        assert!(!on(26300, "Professional"));
        assert!(!on(22631, "Core"));
    }
}
