//! Export and import of chosen items. A profile holds catalog IDs only, so a file from
//! somebody else cannot smuggle in other changes.

use crate::catalog::Catalog;
use crate::model::{Reversibility, TweakInfo, TweakState, SCHEMA_VERSION};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

const KIND: &str = "profile";

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Profile {
    schema_version: u32,
    kind: String,
    tweaks: Vec<Entry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Entry {
    id: String,
    enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
pub struct ImportedProfile {
    pub ids: Vec<String>,
    /// Number of items that this version of the app does not know.
    pub unknown: u32,
}

/// Everything that is on now. Removed apps are left out: they are a matter of each PC.
pub fn export(tweaks: &[TweakInfo]) -> Result<String> {
    let on = tweaks
        .iter()
        .filter(|t| t.state == TweakState::On && t.reversibility != Reversibility::Reinstall);
    let profile = Profile {
        schema_version: SCHEMA_VERSION,
        kind: KIND.into(),
        tweaks: on
            .map(|t| Entry {
                id: t.id.clone(),
                enabled: true,
            })
            .collect(),
    };
    serde_json::to_string_pretty(&profile).map_err(|e| Error::Invalid(e.to_string()))
}

pub fn import(catalog: &Catalog, text: &str) -> Result<ImportedProfile> {
    let invalid = |why: String| Error::Invalid(format!("this is not a usable profile ({why})"));
    let profile: Profile = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| invalid(e.to_string()))?;
    if profile.kind != KIND {
        return Err(invalid("wrong kind of file".into()));
    }
    if profile.schema_version != SCHEMA_VERSION {
        return Err(invalid("made by a different version".into()));
    }
    let mut result = ImportedProfile::default();
    for entry in profile.tweaks.into_iter().filter(|e| e.enabled) {
        if catalog.get(&entry.id).is_err() {
            result.unknown += 1;
        } else if !result.ids.contains(&entry.id) {
            result.ids.push(entry.id);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_known_items_only() {
        let catalog = Catalog::builtin().unwrap();
        let text = r#"{"schemaVersion":1,"kind":"profile","name":"Mine","tweaks":[
            {"id":"privacy.tips","enabled":true},{"id":"privacy.tips","enabled":true},
            {"id":"privacy.languageList","enabled":false},{"id":"HKLM\\Evil","enabled":true}]}"#;
        let found = import(&catalog, text).unwrap();
        assert_eq!(found.ids, ["privacy.tips"]);
        assert_eq!(found.unknown, 1);
        for bad in [
            "",
            "{}",
            r#"{"schemaVersion":1,"kind":"other","tweaks":[]}"#,
        ] {
            assert!(import(&catalog, bad).is_err());
        }
    }
}
