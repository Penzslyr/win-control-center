use super::*;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::process::Command;
use std::rc::Rc;

struct Program {
    exe: &'static str,
    started: u64,
    tuning: Tuning,
    is_protected: bool,
}

#[derive(Clone, Default)]
struct Fake(Rc<RefCell<BTreeMap<u32, Program>>>);

const NORMAL: Tuning = Tuning {
    priority: Some(32),
    affinity: Some(0xfff),
    efficiency: Some(false),
};

impl Fake {
    fn start(&self, pid: u32, exe: &'static str) {
        let program = Program {
            exe,
            started: u64::from(pid) * 10,
            tuning: NORMAL,
            is_protected: false,
        };
        self.0.borrow_mut().insert(pid, program);
    }
    fn tuning(&self, pid: u32) -> Tuning {
        self.0.borrow()[&pid].tuning
    }
}

impl Processes for Fake {
    fn list(&self) -> Vec<(u32, String)> {
        let all = self.0.borrow();
        all.iter().map(|(pid, p)| (*pid, p.exe.into())).collect()
    }
    fn started(&self, pid: u32) -> Option<u64> {
        self.0.borrow().get(&pid).map(|p| p.started)
    }
    fn read(&self, pid: u32) -> Result<Tuning> {
        Ok(self.tuning(pid))
    }
    fn write(&self, pid: u32, tuning: &Tuning) -> Result<()> {
        let mut all = self.0.borrow_mut();
        let program = all.get_mut(&pid).unwrap();
        if program.is_protected {
            return Err(Error::AccessDenied("this program".into()));
        }
        let old = program.tuning;
        program.tuning = Tuning {
            priority: tuning.priority.or(old.priority),
            affinity: tuning.affinity.or(old.affinity),
            efficiency: tuning.efficiency.or(old.efficiency),
        };
        Ok(())
    }
}

fn rules() -> GameRules {
    GameRules {
        enabled: true,
        games: vec![GameRule {
            exe: "Game.exe".into(),
            priority: GamePriority::High,
            cores: GameCores::Unchanged,
        }],
        slowed: vec!["chat.exe".into(), "explorer.exe".into()],
    }
}

fn setup() -> (Keeper<Fake>, Fake, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let fake = Fake::default();
    fake.start(1, "chat.exe");
    fake.start(2, "explorer.exe");
    let mut keeper = Keeper::new(fake.clone(), dir.path().join("game.json"));
    keeper.set_rules(Some(rules()));
    (keeper, fake, dir)
}

#[test]
fn a_session_lasts_as_long_as_the_game() {
    let (mut keeper, fake, _dir) = setup();
    assert_eq!(keeper.look(), Outcome::default());
    fake.start(5, "game.EXE");
    let outcome = keeper.look();
    assert_eq!((outcome.started, outcome.ended), (vec![5], false));
    assert_eq!(fake.tuning(5).priority, Some(HIGH_PRIORITY_CLASS.0));
    assert_eq!(fake.tuning(1).efficiency, Some(true));
    assert_eq!(fake.tuning(2), NORMAL, "Explorer is never slowed");
    assert_eq!(keeper.session().slowed, ["chat.exe"]);
    assert_eq!(keeper.look(), Outcome::default());

    fake.0.borrow_mut().remove(&5);
    let outcome = keeper.look();
    assert!(outcome.ended && outcome.changed);
    assert_eq!(fake.tuning(1), NORMAL);
    assert!(!keeper.path.exists());
}

#[test]
fn a_crash_leaves_nothing_behind() {
    let (mut keeper, fake, dir) = setup();
    fake.start(5, "game.exe");
    keeper.look();
    let path = dir.path().join("game.json");
    let saved = std::fs::read(&path).unwrap();
    drop(keeper);
    // One process ID now belongs to another program.
    fake.0.borrow_mut().get_mut(&1).unwrap().started = 99;
    let _ = Keeper::new(fake.clone(), path.clone());
    assert_eq!(fake.tuning(5), NORMAL);
    assert_eq!(fake.tuning(1).efficiency, Some(true), "not ours any more");
    assert!(!path.exists() && !saved.is_empty());
}

#[test]
fn a_protected_game_is_left_alone() {
    let (mut keeper, fake, _dir) = setup();
    fake.start(5, "game.exe");
    fake.0.borrow_mut().get_mut(&5).unwrap().is_protected = true;
    keeper.look();
    let session = keeper.session();
    assert!(session.games[0].error.is_some());
    assert_eq!(session.slowed, ["chat.exe"], "the rest still applies");
    assert!(keeper.records.iter().all(|r| r.pid != 5));
}

#[test]
fn later_changes_by_others_stay() {
    let (mut keeper, fake, _dir) = setup();
    fake.start(5, "game.exe");
    keeper.look();
    fake.0.borrow_mut().get_mut(&5).unwrap().tuning.priority = Some(64);
    keeper.set_rules(None);
    assert_eq!(fake.tuning(5).priority, Some(64));
    assert_eq!(fake.tuning(1), NORMAL);
}

#[test]
fn chooses_cores_by_their_kind() {
    // Two fast cores with two threads each, and two slow ones with one.
    let hybrid = Cores(vec![(1, 0b11), (1, 0b1100), (0, 0b1_0000), (0, 0b10_0000)]);
    assert_eq!(hybrid.mask(GameCores::Performance), Some(0b1111));
    assert_eq!(hybrid.mask(GameCores::OnePerCore), Some(0b11_0101));
    let plain = Cores(vec![(0, 0b1), (0, 0b10)]);
    assert_eq!(plain.mask(GameCores::Performance), None);
    assert_eq!(plain.mask(GameCores::OnePerCore), None);
    assert!(!cores().unwrap().0.is_empty());
}

#[test]
fn changes_and_restores_a_real_process() {
    let mut child = Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let (pid, windows) = (child.id(), WindowsProcesses);
    let before = windows.read(pid).unwrap();
    let one_core = before.affinity.map(|mask| mask.isolate_lowest_one());
    let after = Tuning {
        priority: Some(ABOVE_NORMAL_PRIORITY_CLASS.0),
        affinity: one_core,
        efficiency: Some(true),
    };
    windows.write(pid, &after).unwrap();
    let changed = windows.read(pid).unwrap();
    windows.write(pid, &before).unwrap();
    let restored = windows.read(pid).unwrap();
    assert!(windows.started(pid).is_some());
    assert!(windows.list().iter().any(|(p, _)| *p == pid));
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(changed, after);
    assert_eq!(restored, before);
    assert_eq!(windows.started(pid), None);
}
