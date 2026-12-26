//! Power plans, and the rules that switch between them automatically.

use crate::catalog::{Tweak, TweakOp};
use crate::model::{PlanState, State, Target, Value};
use crate::safety::write_json;
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use ts_rs::TS;
use uuid::Uuid;
use windows::core::GUID;
use windows::Win32::Foundation::{LocalFree, ERROR_SUCCESS, HLOCAL, WIN32_ERROR};
use windows::Win32::System::Power::*;

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct PowerPlan {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PowerState {
    pub plans: Vec<PowerPlan>,
    pub active: Uuid,
    pub has_battery: bool,
    /// A rule is holding a plan other than the user's own.
    pub is_switched: bool,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct RunningApp {
    pub exe: String,
    pub title: String,
}

fn guid(id: Uuid) -> GUID {
    GUID::from_u128(id.as_u128())
}

fn check(result: WIN32_ERROR) -> Result<()> {
    result.ok().map_err(Error::from)
}

pub fn active() -> Result<Uuid> {
    unsafe {
        let mut scheme: *mut GUID = std::ptr::null_mut();
        check(PowerGetActiveScheme(None, &mut scheme))?;
        let id = Uuid::from_u128((*scheme).to_u128());
        let _ = LocalFree(Some(HLOCAL(scheme as *mut _)));
        Ok(id)
    }
}

pub fn activate(id: Uuid) -> Result<()> {
    check(unsafe { PowerSetActiveScheme(None, Some(&guid(id))) })
}

pub fn name(id: Uuid) -> Option<String> {
    unsafe {
        let scheme = guid(id);
        let mut size = 0;
        let _ = PowerReadFriendlyName(None, Some(&scheme), None, None, None, &mut size);
        let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
        let result = PowerReadFriendlyName(
            None,
            Some(&scheme),
            None,
            None,
            Some(buffer.as_mut_ptr() as *mut u8),
            &mut size,
        );
        let text = String::from_utf16_lossy(&buffer);
        let text = text.trim_end_matches('\0').trim();
        (result == ERROR_SUCCESS && !text.is_empty()).then(|| text.to_owned())
    }
}

/// All plans, by name.
pub fn list() -> Vec<PowerPlan> {
    let mut plans = Vec::new();
    for index in 0.. {
        let mut scheme = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        let buffer = Some(&mut scheme as *mut _ as *mut u8);
        let result =
            unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, index, buffer, &mut size) };
        if result != ERROR_SUCCESS {
            break;
        }
        let id = Uuid::from_u128(scheme.to_u128());
        plans.push(PowerPlan {
            id,
            name: name(id).unwrap_or_else(|| id.to_string()),
        });
    }
    plans.sort_by_key(|p| (p.name.to_lowercase(), p.id));
    plans
}

/// The change that makes a plan active.
pub fn choose(id: Uuid) -> Result<Tweak> {
    let plan = list()
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| Error::Invalid("this power plan no longer exists".into()))?;
    let state = State::present(Value::PowerPlan(PlanState {
        scheme: id,
        name: Some(plan.name.clone()),
    }));
    let operations = vec![TweakOp::new(Target::PowerPlan, state)];
    Ok(Tweak::found(
        "power",
        "power.plan".into(),
        plan.name,
        operations,
    ))
}

/// `Some(true)` on battery, `Some(false)` on the charger, `None` without a battery.
pub fn on_battery() -> Option<bool> {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    let mut status = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut status) }.ok()?;
    let has_battery = status.BatteryFlag != UNKNOWN && status.BatteryFlag & NO_BATTERY == 0;
    has_battery.then_some(status.ACLineStatus == 0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AppRule {
    /// File name of the program, such as `game.exe`.
    pub exe: String,
    pub plan: Uuid,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct PowerRules {
    pub enabled: bool,
    pub on_charger: Option<Uuid>,
    pub on_battery: Option<Uuid>,
    pub apps: Vec<AppRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    PowerSource,
    App,
}

impl PowerRules {
    pub fn has_rules(&self) -> bool {
        self.on_charger.is_some() || self.on_battery.is_some() || !self.apps.is_empty()
    }

    /// The plan that should be active now. The app in front outranks the power source.
    pub fn decide(&self, front: Option<&str>, battery: Option<bool>) -> Option<(Uuid, Reason)> {
        if !self.enabled {
            return None;
        }
        let app = front.and_then(|exe| {
            let rule = self.apps.iter().find(|r| r.exe.eq_ignore_ascii_case(exe));
            Some((rule?.plan, Reason::App))
        });
        let source = match battery {
            Some(true) => self.on_battery,
            Some(false) => self.on_charger,
            None => None,
        };
        app.or(source.map(|plan| (plan, Reason::PowerSource)))
    }
}

/// Access to the active plan. Tests replace this with an in-memory version.
pub trait Plans {
    fn active(&self) -> Result<Uuid>;
    fn activate(&self, id: Uuid) -> Result<()>;
}

pub struct WindowsPlans;

impl Plans for WindowsPlans {
    fn active(&self) -> Result<Uuid> {
        active()
    }
    fn activate(&self, id: Uuid) -> Result<()> {
        activate(id)
    }
}

/// What to return to once no rule applies. Written to disk before each switch, so that
/// the original plan is also restored after a crash.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Session {
    original: Uuid,
    applied: Uuid,
    previous: Option<Uuid>,
}

/// Switches temporarily to the plan of a rule and back.
pub struct Switcher<P> {
    plans: P,
    path: PathBuf,
    session: Option<Session>,
    /// Plan of a rule that the user overruled by picking another plan meanwhile.
    overruled: Option<Uuid>,
}

impl<P: Plans> Switcher<P> {
    /// Picks up a session that a previous run could not finish.
    pub fn new(plans: P, path: PathBuf) -> Self {
        let session = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            plans,
            path,
            session,
            overruled: None,
        }
    }

    /// Makes the wanted plan active, or returns to the original one for `None`.
    pub fn follow(&mut self, wanted: Option<Uuid>) -> Result<()> {
        let current = self.plans.active()?;
        if let Some(s) = &self.session {
            if current != s.applied && Some(current) != s.previous {
                // Somebody picked another plan; their choice stands until the rule changes.
                self.overruled = Some(s.applied);
                self.finish();
            }
        }
        if self.overruled.is_some() && self.overruled != wanted {
            self.overruled = None;
        }
        match (wanted, &self.session) {
            (Some(plan), _) if self.overruled == Some(plan) => Ok(()),
            (Some(plan), Some(s)) if s.original == plan => self.restore(),
            (Some(plan), Some(s)) if s.applied == plan && current == plan => Ok(()),
            (Some(plan), None) if current == plan => Ok(()),
            (Some(plan), session) => {
                let session = Session {
                    original: session.as_ref().map_or(current, |s| s.original),
                    applied: plan,
                    previous: Some(current),
                };
                write_json(&self.path, &session)?;
                self.session = Some(session);
                self.plans.activate(plan)
            }
            (None, Some(_)) => self.restore(),
            (None, None) => Ok(()),
        }
    }

    /// Whether a rule is currently holding a plan that is not the user's own.
    pub fn is_switched(&self) -> bool {
        self.session.is_some()
    }

    fn restore(&mut self) -> Result<()> {
        let result = match &self.session {
            Some(s) => self.plans.activate(s.original),
            None => Ok(()),
        };
        // Also given up if the original plan was deleted, or it would fail forever.
        self.finish();
        result
    }

    fn finish(&mut self) {
        self.session = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    const OWN: Uuid = Uuid::from_u128(1);
    const GAME: Uuid = Uuid::from_u128(2);
    const SAVER: Uuid = Uuid::from_u128(3);

    #[derive(Clone)]
    struct Fake(Rc<Cell<Uuid>>);
    impl Plans for Fake {
        fn active(&self) -> Result<Uuid> {
            Ok(self.0.get())
        }
        fn activate(&self, id: Uuid) -> Result<()> {
            self.0.set(id);
            Ok(())
        }
    }

    fn setup() -> (Switcher<Fake>, Fake, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let fake = Fake(Rc::new(Cell::new(OWN)));
        let switcher = Switcher::new(fake.clone(), dir.path().join("s.json"));
        (switcher, fake, dir)
    }

    #[test]
    fn reads_the_plans_of_this_machine() {
        let plans = list();
        let active = active().unwrap();
        assert!(plans.iter().any(|p| p.id == active));
    }

    #[test]
    fn app_rules_outrank_the_power_source() {
        let mut rules = PowerRules {
            enabled: true,
            on_charger: Some(OWN),
            on_battery: Some(SAVER),
            apps: vec![AppRule {
                exe: "Game.exe".into(),
                plan: GAME,
            }],
        };
        let plan = |r: &PowerRules, f, b| r.decide(f, b).map(|(p, _)| p);
        assert_eq!(plan(&rules, Some("game.EXE"), Some(true)), Some(GAME));
        assert_eq!(plan(&rules, Some("other.exe"), Some(true)), Some(SAVER));
        assert_eq!(plan(&rules, None, Some(false)), Some(OWN));
        assert_eq!(plan(&rules, None, None), None);
        rules.enabled = false;
        assert_eq!(plan(&rules, Some("game.exe"), Some(true)), None);
    }

    #[test]
    fn switches_and_returns_to_the_users_plan() {
        let (mut s, fake, _dir) = setup();
        s.follow(Some(GAME)).unwrap();
        s.follow(Some(SAVER)).unwrap();
        assert_eq!(fake.0.get(), SAVER);
        s.follow(None).unwrap();
        assert_eq!(fake.0.get(), OWN);
        assert!(!s.is_switched());
        assert!(!s.path.exists());
    }

    #[test]
    fn recovers_after_a_crash() {
        let (mut s, fake, dir) = setup();
        s.follow(Some(GAME)).unwrap();
        s.follow(Some(SAVER)).unwrap();
        drop(s);
        let mut s = Switcher::new(fake.clone(), dir.path().join("s.json"));
        s.follow(None).unwrap();
        assert_eq!(fake.0.get(), OWN);
    }

    #[test]
    fn a_crash_between_recording_and_switching_is_recognized() {
        let (mut s, fake, dir) = setup();
        s.follow(Some(GAME)).unwrap();
        s.follow(Some(SAVER)).unwrap();
        // The second switch was recorded, but Windows never received it.
        fake.0.set(GAME);
        let mut s = Switcher::new(fake.clone(), dir.path().join("s.json"));
        s.follow(None).unwrap();
        assert_eq!(fake.0.get(), OWN);
    }

    #[test]
    fn a_manual_choice_wins_until_the_rule_changes() {
        let (mut s, fake, _dir) = setup();
        s.follow(Some(GAME)).unwrap();
        fake.0.set(Uuid::from_u128(9));
        s.follow(Some(GAME)).unwrap();
        s.follow(Some(GAME)).unwrap();
        assert_eq!(fake.0.get(), Uuid::from_u128(9));
        s.follow(None).unwrap();
        assert_eq!(fake.0.get(), Uuid::from_u128(9));
        s.follow(Some(GAME)).unwrap();
        assert_eq!(fake.0.get(), GAME);
        s.follow(None).unwrap();
        assert_eq!(fake.0.get(), Uuid::from_u128(9));
    }
}
