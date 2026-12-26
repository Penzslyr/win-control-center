use super::*;
use crate::catalog::Supported;
use std::cell::RefCell;
use std::collections::HashMap;

/// In-memory Windows that can be told to refuse writes or to "crash".
#[derive(Default)]
struct Fake {
    values: RefCell<HashMap<String, State>>,
    deny: RefCell<HashSet<String>>,
    crash_on: RefCell<Option<String>>,
}

impl Backend for Fake {
    fn read(&self, target: &Target) -> Result<State> {
        let values = self.values.borrow();
        Ok(values
            .get(&target.id())
            .cloned()
            .unwrap_or_else(State::absent))
    }
    fn write(&self, target: &Target, state: &State) -> Result<Option<String>> {
        let id = target.id();
        if self.crash_on.borrow().as_deref() == Some(&id) {
            panic!("simulated crash");
        }
        if self.deny.borrow().contains(&id) {
            return Err(Error::AccessDenied(id));
        }
        self.values.borrow_mut().insert(id, state.clone());
        Ok(None)
    }
    fn missing_key(&self, _: &Target) -> Result<Option<String>> {
        Ok(None)
    }
    fn remove_created_key(&self, _: &Target, _: &str) -> Result<()> {
        Ok(())
    }
}

fn target(name: &str) -> Target {
    Target::Registry {
        hive: Hive::HKCU,
        key: "Test".into(),
        name: name.into(),
        view: View::Bit64,
    }
}

fn tweak(id: &str, ops: &[(&str, u32)]) -> Tweak {
    Tweak {
        id: id.into(),
        module: "test".into(),
        string_key: id.into(),
        label: None,
        risk: Risk::Safe,
        reversibility: Reversibility::Full,
        scope: Scope::User,
        requires: Requires::None,
        supported: Supported {
            min_build: 0,
            max_build: None,
            editions: vec!["*".into()],
        },
        operations: ops
            .iter()
            .map(|(name, value)| TweakOp {
                target: target(name),
                apply: State::dword(*value),
                windows_default: Some(State::dword(0)),
                absent_is_default: false,
            })
            .collect(),
    }
}

struct Setup {
    engine: Engine<Fake>,
    catalog: Catalog,
    _dir: tempfile::TempDir,
}

fn setup(tweaks: Vec<Tweak>) -> Setup {
    let dir = tempfile::tempdir().unwrap();
    Setup {
        engine: Engine {
            backend: Fake::default(),
            store: Store::new(dir.path().into()),
            scope: Scope::User,
            system: SystemInfo {
                os_build: 26100,
                edition: "Professional".into(),
            },
            user_sid: "S-1-5-21-TEST".into(),
        },
        catalog: Catalog::new(tweaks).unwrap(),
        _dir: dir,
    }
}

impl Setup {
    fn apply(&self, ids: &[&str]) -> Result<ChangeSet> {
        let ids: Vec<String> = ids.iter().map(|s| s.to_string()).collect();
        self.engine.apply(
            &self.catalog,
            ApplyRequest {
                ids: &ids,
                trigger: Trigger::Manual,
                restore_point: Default::default(),
            },
        )
    }
    fn set(&self, name: &str, value: u32) {
        let mut values = self.engine.backend.values.borrow_mut();
        values.insert(target(name).id(), State::dword(value));
    }
    fn get(&self, name: &str) -> State {
        self.engine.backend.read(&target(name)).unwrap()
    }
    fn baseline_len(&self) -> usize {
        self.engine.store.baseline().unwrap().entries.len()
    }
}

#[test]
fn apply_then_rollback_restores_the_original() {
    let s = setup(vec![tweak("t.a", &[("x", 5), ("y", 6)])]);
    s.set("x", 1);
    let change = s.apply(&["t.a"]).unwrap();
    assert_eq!(change.status, ChangeStatus::Applied);
    assert_eq!((s.get("x"), s.get("y")), (State::dword(5), State::dword(6)));
    assert_eq!(s.baseline_len(), 2);

    let change = s.engine.rollback(change.id, None, false).unwrap();
    assert_eq!(change.status, ChangeStatus::Reverted);
    // "y" did not exist before, so it must be gone rather than zero.
    assert_eq!((s.get("x"), s.get("y")), (State::dword(1), State::absent()));
    assert_eq!(s.baseline_len(), 0);
}

#[test]
fn a_failed_part_undoes_its_tweak_but_not_the_others() {
    let s = setup(vec![
        tweak("t.a", &[("x", 5), ("denied", 6)]),
        tweak("t.b", &[("z", 7)]),
    ]);
    s.set("x", 1);
    s.engine
        .backend
        .deny
        .borrow_mut()
        .insert(target("denied").id());
    let change = s.apply(&["t.a", "t.b"]).unwrap();
    assert_eq!(change.status, ChangeStatus::Partial);
    assert_eq!((s.get("x"), s.get("z")), (State::dword(1), State::dword(7)));
    let statuses: Vec<_> = change.operations.iter().map(|o| o.status).collect();
    assert_eq!(
        statuses,
        [OpStatus::Failed, OpStatus::Failed, OpStatus::Applied]
    );
    assert_eq!(s.baseline_len(), 1);
}

#[test]
fn changes_made_elsewhere_are_not_overwritten_unless_forced() {
    let s = setup(vec![tweak("t.a", &[("x", 5)])]);
    s.set("x", 1);
    let id = s.apply(&["t.a"]).unwrap().id;
    s.set("x", 99);
    let change = s.engine.rollback(id, None, false).unwrap();
    assert_eq!(change.operations[0].status, OpStatus::Conflict);
    assert_eq!(s.get("x"), State::dword(99));

    let change = s.engine.rollback(id, None, true).unwrap();
    assert_eq!(change.status, ChangeStatus::Reverted);
    assert_eq!(s.get("x"), State::dword(1));
}

#[test]
fn a_crash_leaves_a_record_that_can_be_undone_or_kept() {
    for undo in [true, false] {
        let s = setup(vec![tweak("t.a", &[("x", 5), ("y", 6)])]);
        s.set("x", 1);
        *s.engine.backend.crash_on.borrow_mut() = Some(target("y").id());
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.apply(&["t.a"])));
        assert!(crashed.is_err());
        *s.engine.backend.crash_on.borrow_mut() = None;

        let (changes, _) = s.engine.store.list().unwrap();
        assert_eq!(changes[0].status, ChangeStatus::Pending);
        assert_eq!(s.get("x"), State::dword(5));
        if undo {
            s.engine.rollback(changes[0].id, None, false).unwrap();
            assert_eq!(s.get("x"), State::dword(1));
            assert_eq!(s.baseline_len(), 0);
        } else {
            let change = s.engine.keep_interrupted(changes[0].id).unwrap();
            assert_eq!(change.status, ChangeStatus::Partial);
            assert_eq!(s.baseline_len(), 1);
            s.engine.revert_all(false).unwrap();
            assert_eq!(s.get("x"), State::dword(1));
        }
    }
}

#[test]
fn revert_all_returns_to_the_state_before_the_first_change() {
    let s = setup(vec![tweak("t.a", &[("x", 5)]), tweak("t.b", &[("z", 7)])]);
    s.set("x", 1);
    s.apply(&["t.a"]).unwrap();
    // Second change of the same target, back to the Windows default of 0.
    assert_eq!(s.engine.non_default(&s.catalog).unwrap(), ["t.a", "t.b"]);
    let defaults = s
        .engine
        .restore_defaults(&s.catalog, Default::default())
        .unwrap();
    assert_eq!(defaults.status, ChangeStatus::Applied);
    assert_eq!(s.get("x"), State::dword(0));

    let report = s.engine.revert_all(false).unwrap();
    assert_eq!((report.reverted, report.conflicts.len()), (2, 0));
    assert_eq!((s.get("x"), s.get("z")), (State::dword(1), State::absent()));
    let (changes, _) = s.engine.store.list().unwrap();
    assert!(changes.iter().all(|c| c.status == ChangeStatus::Reverted));
    assert_eq!(s.baseline_len(), 0);
}

#[test]
fn the_original_is_captured_again_after_a_full_undo() {
    let s = setup(vec![tweak("t.a", &[("x", 5)])]);
    s.set("x", 1);
    let id = s.apply(&["t.a"]).unwrap().id;
    s.engine.rollback(id, None, false).unwrap();
    // The user picks a new value themselves; that is now the original.
    s.set("x", 3);
    s.apply(&["t.a"]).unwrap();
    s.engine.revert_all(false).unwrap();
    assert_eq!(s.get("x"), State::dword(3));
}

#[test]
fn nothing_is_recorded_when_nothing_changes() {
    let s = setup(vec![tweak("t.a", &[("x", 5)])]);
    s.set("x", 5);
    assert_eq!(s.apply(&["t.a"]).unwrap().status, ChangeStatus::Unchanged);
    assert!(s.engine.store.list().unwrap().0.is_empty());
}

#[test]
fn invalid_requests_change_nothing() {
    let mut old = tweak("t.old", &[("o", 1)]);
    old.supported.max_build = Some(19045);
    let s = setup(vec![tweak("t.a", &[("x", 5)]), old]);
    assert!(s.apply(&["t.a", "nope"]).is_err());
    assert!(s.apply(&["t.a", "t.old"]).is_err());
    assert_eq!(s.get("x"), State::absent());
}

#[test]
fn a_damaged_record_does_not_lose_the_original() {
    let s = setup(vec![tweak("t.a", &[("x", 5)]), tweak("t.b", &[("z", 7)])]);
    s.set("x", 1);
    let id = s.apply(&["t.a"]).unwrap().id;
    let path = s._dir.path().join("journal").join(format!("{id}.json"));
    std::fs::write(path, "{ damaged").unwrap();

    // The app stays usable, and the first original is neither dropped nor replaced.
    s.apply(&["t.b"]).unwrap();
    assert_eq!(s.baseline_len(), 2);
    let report = s.engine.revert_all(false).unwrap();
    assert_eq!((report.reverted, report.conflicts.len()), (1, 1));
    assert_eq!(report.failures.len(), 1);
    assert_eq!(s.get("x"), State::dword(5));
    s.engine.revert_all(true).unwrap();
    assert_eq!(s.get("x"), State::dword(1));
}

#[test]
fn one_tweak_can_be_undone_within_a_change() {
    let s = setup(vec![tweak("t.a", &[("x", 5)]), tweak("t.b", &[("z", 7)])]);
    let id = s.apply(&["t.a", "t.b"]).unwrap().id;
    let change = s.engine.rollback(id, Some("t.a"), false).unwrap();
    assert_eq!(change.status, ChangeStatus::Partial);
    assert_eq!((s.get("x"), s.get("z")), (State::absent(), State::dword(7)));
}

#[test]
fn returning_to_the_original_leaves_nothing_active() {
    let s = setup(vec![
        tweak("t.a", &[("x", 5)]),
        tweak("t.other", &[("z", 7)]),
    ]);
    s.set("x", 1);
    s.apply(&["t.a", "t.other"]).unwrap();
    // The same target set back to 1 by a second change instead of an undo.
    let back = tweak("t.back", &[("x", 1)]);
    let change = s
        .engine
        .apply_tweaks(&[back], Trigger::Manual, Default::default())
        .unwrap();
    assert_eq!(change.status, ChangeStatus::Reverted);
    let (changes, _) = s.engine.store.list().unwrap();
    let statuses: Vec<_> = changes[0].operations.iter().map(|o| o.status).collect();
    assert_eq!(statuses, [OpStatus::Reverted, OpStatus::Applied]);
    assert_eq!(s.baseline_len(), 1);
    assert_eq!(s.get("z"), State::dword(7));
}

#[test]
fn turning_off_restores_the_original_and_clears_the_record() {
    let s = setup(vec![tweak("test.a", &[("a", 1)])]);
    s.engine
        .backend
        .write(&target("a"), &State::dword(7))
        .unwrap();
    let state = || s.engine.status(&s.catalog).unwrap()[0].state;
    assert_eq!(state(), TweakState::Off);
    s.apply(&["test.a"]).unwrap();
    assert_eq!(state(), TweakState::On);

    let off = s.engine.turn_off(&s.catalog, "test.a", Default::default());
    assert_eq!(off.unwrap().status, ChangeStatus::Reverted);
    assert_eq!(
        s.engine.backend.read(&target("a")).unwrap(),
        State::dword(7)
    );
    assert!(s.engine.store.baseline().unwrap().entries.is_empty());
}

#[test]
fn turning_off_something_that_was_already_on_uses_the_windows_default() {
    let s = setup(vec![tweak("test.a", &[("a", 1)])]);
    s.engine
        .backend
        .write(&target("a"), &State::dword(1))
        .unwrap();
    assert!(s.engine.status(&s.catalog).unwrap()[0].can_turn_off);
    let off = s.engine.turn_off(&s.catalog, "test.a", Default::default());
    assert_eq!(off.unwrap().status, ChangeStatus::Applied);
    assert_eq!(
        s.engine.backend.read(&target("a")).unwrap(),
        State::dword(0)
    );
}

#[test]
fn turning_off_fails_when_the_original_is_unknown() {
    let mut item = tweak("test.a", &[("a", 1)]);
    item.operations[0].windows_default = None;
    let s = setup(vec![item]);
    s.engine
        .backend
        .write(&target("a"), &State::dword(1))
        .unwrap();
    assert!(!s.engine.status(&s.catalog).unwrap()[0].can_turn_off);
    assert!(s
        .engine
        .turn_off(&s.catalog, "test.a", Default::default())
        .is_err());
    assert_eq!(
        s.engine.backend.read(&target("a")).unwrap(),
        State::dword(1)
    );
}

#[test]
fn a_missing_value_can_count_as_the_default() {
    let mut item = tweak("test.a", &[("a", 1)]);
    item.operations[0].absent_is_default = true;
    let s = setup(vec![item]);
    assert!(s.engine.non_default(&s.catalog).unwrap().is_empty());
    let change = s.engine.restore_defaults(&s.catalog, Default::default());
    assert_eq!(change.unwrap().status, ChangeStatus::Unchanged);
    assert!(!s.engine.backend.read(&target("a")).unwrap().exists);
}

#[test]
fn a_removed_app_is_listed_only_if_it_was_removed_here() {
    let app = Target::App {
        family: "Test_1".into(),
    };
    let mut item = tweak("test.app", &[]);
    item.operations = vec![TweakOp::new(app.clone(), State::absent())];
    let s = setup(vec![item]);
    let state = || s.engine.status(&s.catalog).unwrap()[0].state;
    assert_eq!(state(), TweakState::Missing);

    let package = |package: &str| {
        State::present(Value::App(AppPackage {
            package: package.into(),
        }))
    };
    s.engine.backend.write(&app, &package("Test_1.0")).unwrap();
    assert_eq!(state(), TweakState::Off);
    let change = s.apply(&["test.app"]).unwrap();
    assert_eq!(state(), TweakState::On);

    // Installed again from the Store, in a newer version: undo has nothing left to do.
    s.engine.backend.write(&app, &package("Test_2.0")).unwrap();
    let undone = s.engine.rollback(change.id, None, false).unwrap();
    assert_eq!(undone.status, ChangeStatus::Reverted);
}

#[test]
fn an_update_pause_can_be_extended_and_ended() {
    use crate::updates;
    let mut s = setup(vec![]);
    s.engine.scope = Scope::Machine;
    let now = OffsetDateTime::UNIX_EPOCH;
    let pause = |weeks, day: i64| {
        let tweak = updates::pause(weeks, now + time::Duration::days(day)).unwrap();
        let change = s
            .engine
            .apply_tweaks(&[tweak], Trigger::Manual, Default::default());
        change.unwrap()
    };
    let active = || {
        let changes = s.engine.store.list().unwrap().0;
        let all = changes.iter().flat_map(|c| &c.operations);
        all.filter(|o| o.status.is_active()).count()
    };
    assert_eq!(pause(Some(1), 0).status, ChangeStatus::Applied);
    assert_eq!(pause(Some(3), 2).status, ChangeStatus::Applied);
    assert!(active() > 0);
    // Resuming brings back the state before the first pause, so nothing of ours is left.
    pause(None, 3);
    assert_eq!(active(), 0);
    assert!(s.engine.backend.values.borrow().values().all(|v| !v.exists));

    // Windows removes an expired pause by itself, which is not a conflict.
    let change = pause(Some(1), 10);
    s.engine.backend.values.borrow_mut().clear();
    let undone = s.engine.rollback(change.id, None, false).unwrap();
    assert_eq!(undone.status, ChangeStatus::Reverted);
}
