//! Pauses a few background services for a while. How they are configured stays as it is,
//! so even without this app they are back after a restart.

use crate::model::{StartType, Value};
use crate::safety::{read_json, write_json};
use crate::targets::service;
use crate::{Error, Result};
use serde::Serialize;
use std::path::PathBuf;
use ts_rs::TS;

pub const FILE: &str = "paused-services.json";
/// Search index, preloading of apps, and diagnostic data. The helper accepts no others.
const SERVICES: [&str; 3] = ["WSearch", "SysMain", "DiagTrack"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PauseState {
    Running,
    Paused,
    /// Not running, for reasons that have nothing to do with a pause.
    Stopped,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct PausableService {
    pub name: String,
    pub state: PauseState,
}

/// Access to services. Tests replace this with an in-memory version.
pub trait Control {
    /// Whether the service runs and whether it may be started, or `None` if missing.
    fn read(&self, name: &str) -> Result<Option<(bool, bool)>>;
    fn set_running(&self, name: &str, running: bool) -> Result<bool>;
}

pub struct WindowsControl;

impl Control for WindowsControl {
    fn read(&self, name: &str) -> Result<Option<(bool, bool)>> {
        Ok(match service::read(name)?.value {
            Some(Value::Service(s)) => {
                Some((s.running == Some(true), s.start_type != StartType::Disabled))
            }
            _ => None,
        })
    }
    fn set_running(&self, name: &str, running: bool) -> Result<bool> {
        service::set_running(name, running)
    }
}

pub struct Pause<C> {
    pub control: C,
    pub path: PathBuf,
}

impl<C: Control> Pause<C> {
    fn recorded(&self) -> Result<Vec<String>> {
        let mut names: Vec<String> = read_json(&self.path)?.unwrap_or_default();
        names.retain(|n| SERVICES.contains(&n.as_str()));
        Ok(names)
    }

    fn record(&self, names: &[String]) -> Result<()> {
        if !names.is_empty() {
            return write_json(&self.path, &names);
        }
        match std::fs::remove_file(&self.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                Err(Error::io("delete", &self.path.display().to_string(), e))
            }
            _ => Ok(()),
        }
    }

    pub fn state(&self) -> Result<Vec<PausableService>> {
        let recorded = self.recorded()?;
        let mut list = Vec::new();
        for name in SERVICES {
            let Some((is_running, _)) = self.control.read(name)? else {
                continue;
            };
            let state = match (is_running, recorded.iter().any(|r| r == name)) {
                (true, _) => PauseState::Running,
                (false, true) => PauseState::Paused,
                (false, false) => PauseState::Stopped,
            };
            list.push(PausableService {
                name: name.to_owned(),
                state,
            });
        }
        Ok(list)
    }

    /// Stops the services that run now. Each is recorded before it is stopped.
    pub fn pause(&self) -> Result<()> {
        let mut recorded = self.recorded()?;
        let mut failed = Vec::new();
        for name in SERVICES {
            if !matches!(self.control.read(name)?, Some((true, _))) {
                continue;
            }
            if !recorded.iter().any(|r| r == name) {
                recorded.push(name.to_owned());
                self.record(&recorded)?;
            }
            if !self.control.set_running(name, false).unwrap_or(false) {
                failed.push(name);
            }
        }
        // One that refused to stop is still running, so there is nothing to resume.
        recorded.retain(|r| !failed.contains(&r.as_str()));
        self.record(&recorded)?;
        report("could not be paused", &failed)
    }

    /// Starts again whatever `pause` stopped, also in an earlier run of the helper.
    pub fn resume(&self) -> Result<()> {
        let mut recorded = self.recorded()?;
        for name in recorded.clone() {
            let is_done = match self.control.read(&name)? {
                // Turned off for good or uninstalled in the meantime.
                None | Some((_, false)) => true,
                Some((true, _)) => true,
                Some((false, true)) => self.control.set_running(&name, true).unwrap_or(false),
            };
            if is_done {
                recorded.retain(|r| *r != name);
            }
        }
        self.record(&recorded)?;
        report("could not be started again", &recorded)
    }
}

fn report(what: &str, names: &[impl AsRef<str>]) -> Result<()> {
    if names.is_empty() {
        return Ok(());
    }
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    Err(Error::Invalid(format!(
        "these services {what}: {}",
        names.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Services by name: whether they run, may be started, and obey.
    #[derive(Default)]
    struct Fake(RefCell<HashMap<&'static str, (bool, bool, bool)>>);

    impl Control for Fake {
        fn read(&self, name: &str) -> Result<Option<(bool, bool)>> {
            Ok(self.0.borrow().get(name).map(|s| (s.0, s.1)))
        }
        fn set_running(&self, name: &str, running: bool) -> Result<bool> {
            let mut all = self.0.borrow_mut();
            let service = all.get_mut(name).unwrap();
            if service.2 {
                service.0 = running;
            }
            Ok(service.2)
        }
    }

    fn setup(services: &[(&'static str, (bool, bool, bool))]) -> (Pause<Fake>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let pause = Pause {
            control: Fake(RefCell::new(services.iter().copied().collect())),
            path: dir.path().join(FILE),
        };
        (pause, dir)
    }

    fn states(pause: &Pause<Fake>) -> Vec<PauseState> {
        pause.state().unwrap().iter().map(|s| s.state).collect()
    }

    #[test]
    fn resumes_only_what_it_paused() {
        use PauseState::*;
        let on = (true, true, true);
        let (pause, _dir) = setup(&[("WSearch", on), ("SysMain", (false, true, true))]);
        assert_eq!(states(&pause), [Running, Stopped]);
        pause.pause().unwrap();
        pause.pause().unwrap();
        assert_eq!(states(&pause), [Paused, Stopped]);
        pause.resume().unwrap();
        assert_eq!(states(&pause), [Running, Stopped]);
        assert!(!pause.path.exists());
    }

    #[test]
    fn copes_with_services_that_refuse_or_change() {
        let (pause, _dir) = setup(&[
            ("WSearch", (true, true, false)),
            ("SysMain", (true, true, true)),
        ]);
        assert!(pause.pause().unwrap_err().to_string().contains("WSearch"));
        assert_eq!(states(&pause), [PauseState::Running, PauseState::Paused]);
        // The user turned it off for good while it was paused.
        pause.control.0.borrow_mut().get_mut("SysMain").unwrap().1 = false;
        pause.resume().unwrap();
        assert!(!pause.path.exists());
    }

    #[test]
    fn keeps_the_record_until_a_service_is_back() {
        let (pause, _dir) = setup(&[("SysMain", (true, true, true))]);
        pause.pause().unwrap();
        pause.control.0.borrow_mut().get_mut("SysMain").unwrap().2 = false;
        assert!(pause.resume().is_err());
        assert!(pause.path.exists());
    }

    #[test]
    fn reads_the_services_of_this_machine() {
        let dir = tempfile::tempdir().unwrap();
        let pause = Pause {
            control: WindowsControl,
            path: dir.path().join(FILE),
        };
        let states = pause.state().unwrap();
        assert!(states.iter().all(|s| s.state != PauseState::Paused));
    }
}
