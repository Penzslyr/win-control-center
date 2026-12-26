use crate::gaming::GameRules;
use crate::power::PowerRules;
use crate::safety::write_json;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Settings {
    pub theme: Theme,
    /// Module IDs that the user removed from the sidebar.
    pub hidden_modules: Vec<String>,
    /// Keep running in the notification area after the window is closed.
    pub close_to_tray: bool,
    /// Ask Windows for a restore point before system-wide changes.
    pub restore_point_before_changes: bool,
    pub power: PowerRules,
    pub gaming: GameRules,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            hidden_modules: Vec::new(),
            close_to_tray: false,
            restore_point_before_changes: true,
            power: PowerRules::default(),
            gaming: GameRules::default(),
        }
    }
}

impl Settings {
    /// Damaged or missing settings are harmless, so they fall back to the defaults.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn is_hidden(&self, module: &str) -> bool {
        self.hidden_modules.iter().any(|m| m == module)
    }

    /// Game profiles that should be running now. A hidden module does nothing.
    pub fn active_game_rules(&self) -> Option<GameRules> {
        let is_active = self.gaming.enabled && !self.gaming.games.is_empty();
        (is_active && !self.is_hidden("gaming")).then(|| self.gaming.clone())
    }

    /// Power rules that should be running now.
    pub fn active_power_rules(&self) -> Option<PowerRules> {
        let is_active = self.power.enabled && self.power.has_rules() && !self.is_hidden("power");
        is_active.then(|| self.power.clone())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        if self.is_hidden("dashboard") {
            return Err(Error::Invalid("the dashboard cannot be hidden".into()));
        }
        write_json(path, self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_tolerate_damage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let settings = Settings {
            hidden_modules: vec!["network".into()],
            ..Default::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        // Files from older versions may lack newer fields.
        std::fs::write(&path, r#"{"theme":"dark"}"#).unwrap();
        assert!(Settings::load(&path).restore_point_before_changes);
        std::fs::write(&path, "oops").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }
}
