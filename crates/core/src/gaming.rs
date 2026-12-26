//! Game profiles: what changes while a chosen game runs. Nothing here outlives the game,
//! and every change to another process is recorded first, so that a crash of this app
//! does not leave it behind.

use crate::safety::{read_json, write_json};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use ts_rs::TS;
use windows::core::Owned;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, FILETIME, HANDLE};
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GamePriority {
    #[default]
    Unchanged,
    AboveNormal,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum GameCores {
    #[default]
    Unchanged,
    /// One thread per physical core.
    OnePerCore,
    /// Only the fast cores of a processor that has two kinds.
    Performance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GameRule {
    /// File name of the program, such as `game.exe`.
    pub exe: String,
    #[serde(default)]
    pub priority: GamePriority,
    #[serde(default)]
    pub cores: GameCores,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct GameRules {
    pub enabled: bool,
    pub games: Vec<GameRule>,
    /// Programs that run in efficiency mode while a game runs.
    pub slowed: Vec<String>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
pub struct RunningGame {
    pub exe: String,
    /// Why the profile could not be applied, for example because of anti-cheat software.
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameSession {
    pub games: Vec<RunningGame>,
    pub slowed: Vec<String>,
}

/// Windows needs these to stay responsive, and slowing them would slow the game too.
pub const NEVER_SLOWED: [&str; 4] = ["explorer.exe", "dwm.exe", "audiodg.exe", "csrss.exe"];

/// Settings of a process. `None` means "not touched".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tuning {
    pub priority: Option<u32>,
    pub affinity: Option<usize>,
    pub efficiency: Option<bool>,
}

impl Tuning {
    /// Keeps a value only where `keep` says so.
    fn filter(self, keep: impl Fn(&Self) -> [bool; 3]) -> Self {
        let [priority, affinity, efficiency] = keep(&self);
        Self {
            priority: self.priority.filter(|_| priority),
            affinity: self.affinity.filter(|_| affinity),
            efficiency: self.efficiency.filter(|_| efficiency),
        }
    }
}

/// Access to processes. Tests replace this with an in-memory version.
pub trait Processes {
    fn list(&self) -> Vec<(u32, String)>;
    /// Start time, which tells a process from a later one with the same ID.
    fn started(&self, pid: u32) -> Option<u64>;
    fn read(&self, pid: u32) -> Result<Tuning>;
    fn write(&self, pid: u32, tuning: &Tuning) -> Result<()>;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    pid: u32,
    started: u64,
    exe: String,
    before: Tuning,
    after: Tuning,
}

struct Seen {
    pid: u32,
    started: u64,
    exe: String,
    is_game: bool,
    error: Option<String>,
}

/// What a look at the running programs led to.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Games that started. Their end should trigger another look.
    pub started: Vec<u32>,
    pub changed: bool,
    /// The last game has closed.
    pub ended: bool,
}

pub struct Keeper<P> {
    processes: P,
    path: PathBuf,
    rules: Option<GameRules>,
    records: Vec<Record>,
    seen: Vec<Seen>,
}

impl<P: Processes> Keeper<P> {
    /// Also undoes what a previous run could not.
    pub fn new(processes: P, path: PathBuf) -> Self {
        let records = read_json(&path).ok().flatten().unwrap_or_default();
        let mut keeper = Self {
            processes,
            path,
            rules: None,
            records,
            seen: Vec::new(),
        };
        keeper.release();
        keeper
    }

    /// Ends the current session and continues with other rules, or with none.
    pub fn set_rules(&mut self, rules: Option<GameRules>) {
        self.release();
        self.rules = rules;
    }

    pub fn session(&self) -> GameSession {
        let mut session = GameSession::default();
        for seen in &self.seen {
            if seen.is_game {
                session.games.push(RunningGame {
                    exe: seen.exe.clone(),
                    error: seen.error.clone(),
                });
            } else if seen.error.is_none() && !session.slowed.contains(&seen.exe) {
                session.slowed.push(seen.exe.clone());
            }
        }
        session
    }

    /// Compares the running programs with the rules and applies what is missing.
    pub fn look(&mut self) -> Outcome {
        let mut outcome = Outcome::default();
        let Some(rules) = self.rules.clone() else {
            return outcome;
        };
        let had_games = self.seen.iter().any(|s| s.is_game);
        let count = (self.seen.len(), self.records.len());
        let processes = &self.processes;
        let is_alive = |pid, started| processes.started(pid) == Some(started);
        self.seen.retain(|s| is_alive(s.pid, s.started));
        self.records.retain(|r| is_alive(r.pid, r.started));
        if count.1 != self.records.len() {
            self.save();
        }
        outcome.changed = count.0 != self.seen.len();

        let running = self.processes.list();
        for (pid, exe) in &running {
            let rule = rules.games.iter().find(|r| r.exe.eq_ignore_ascii_case(exe));
            let Some(rule) = rule else { continue };
            if self.begin(*pid, exe, true, || wanted(rule)) {
                outcome.started.push(*pid);
            }
        }
        if self.seen.iter().any(|s| s.is_game) {
            for (pid, exe) in &running {
                let is = |name: &String| name.eq_ignore_ascii_case(exe);
                if rules.slowed.iter().any(is)
                    && !rules.games.iter().any(|r| is(&r.exe))
                    && !NEVER_SLOWED.iter().any(|n| n.eq_ignore_ascii_case(exe))
                {
                    let slow = || {
                        Ok(Tuning {
                            efficiency: Some(true),
                            ..Default::default()
                        })
                    };
                    outcome.changed |= self.begin(*pid, exe, false, slow);
                }
            }
        } else if had_games {
            self.release();
            outcome.ended = true;
        }
        outcome.changed |= !outcome.started.is_empty() || outcome.ended;
        outcome
    }

    /// Applies settings to a process that was not seen before.
    fn begin(
        &mut self,
        pid: u32,
        exe: &str,
        is_game: bool,
        wanted: impl FnOnce() -> Result<Tuning>,
    ) -> bool {
        let Some(started) = self.processes.started(pid) else {
            return false;
        };
        if self
            .seen
            .iter()
            .any(|s| (s.pid, s.started) == (pid, started))
        {
            return false;
        }
        let result = wanted().and_then(|after| self.tune(pid, started, exe, after));
        self.seen.push(Seen {
            pid,
            started,
            exe: exe.to_owned(),
            is_game,
            error: result.err().map(|e| e.to_string()),
        });
        true
    }

    fn tune(&mut self, pid: u32, started: u64, exe: &str, after: Tuning) -> Result<()> {
        if after == Tuning::default() {
            return Ok(());
        }
        let current = self.processes.read(pid)?;
        // Only what really changes is recorded, and later undone.
        let differs = |a: &Tuning, b: &Tuning| {
            [
                a.priority != b.priority,
                a.affinity != b.affinity,
                a.efficiency != b.efficiency,
            ]
        };
        let after = after.filter(|t| differs(t, &current));
        if after == Tuning::default() {
            return Ok(());
        }
        let before = current.filter(|_| {
            [
                after.priority.is_some(),
                after.affinity.is_some(),
                after.efficiency.is_some(),
            ]
        });
        self.records.push(Record {
            pid,
            started,
            exe: exe.to_owned(),
            before,
            after,
        });
        // Without a record there is no change.
        let result =
            write_json(&self.path, &self.records).and_then(|()| self.processes.write(pid, &after));
        if result.is_err() {
            // Part of it may have worked.
            if let Some(record) = self.records.pop() {
                self.undo(&record);
            }
            self.save();
        }
        result
    }

    /// Undoes everything that is still in effect.
    pub fn release(&mut self) {
        self.seen.clear();
        if self.records.is_empty() {
            return;
        }
        for record in std::mem::take(&mut self.records) {
            self.undo(&record);
        }
        self.save();
    }

    fn undo(&self, record: &Record) {
        if self.processes.started(record.pid) != Some(record.started) {
            return;
        }
        let Ok(current) = self.processes.read(record.pid) else {
            return;
        };
        // Values that the program or the user changed since then stay.
        let after = &record.after;
        let before = record.before.filter(|_| {
            [
                current.priority == after.priority,
                current.affinity == after.affinity,
                current.efficiency == after.efficiency,
            ]
        });
        if let Err(e) = self.processes.write(record.pid, &before) {
            tracing::warn!("could not restore {}: {e}", record.exe);
        }
    }

    fn save(&self) {
        let result = if self.records.is_empty() {
            let _ = std::fs::remove_file(&self.path);
            Ok(())
        } else {
            write_json(&self.path, &self.records)
        };
        if let Err(e) = result {
            tracing::warn!("could not save the game session: {e}");
        }
    }
}

fn wanted(rule: &GameRule) -> Result<Tuning> {
    Ok(Tuning {
        priority: match rule.priority {
            GamePriority::Unchanged => None,
            GamePriority::AboveNormal => Some(ABOVE_NORMAL_PRIORITY_CLASS.0),
            GamePriority::High => Some(HIGH_PRIORITY_CLASS.0),
        },
        affinity: match rule.cores {
            GameCores::Unchanged => None,
            choice => Some(cores()?.mask(choice).ok_or_else(|| {
                Error::Invalid("this processor does not offer the chosen cores".into())
            })?),
        },
        efficiency: None,
    })
}

/// Physical cores as (efficiency class, threads). Higher classes are faster.
struct Cores(Vec<(u8, usize)>);

#[derive(Debug, Clone, Copy, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct CoreChoices {
    pub one_per_core: bool,
    pub performance: bool,
}

pub fn core_choices() -> CoreChoices {
    let cores = cores().ok();
    let can = |choice| cores.as_ref().is_some_and(|c| c.mask(choice).is_some());
    CoreChoices {
        one_per_core: can(GameCores::OnePerCore),
        performance: can(GameCores::Performance),
    }
}

impl Cores {
    /// `None` where the choice would make no difference on this processor.
    fn mask(&self, choice: GameCores) -> Option<usize> {
        let all = self.0.iter().fold(0, |mask, c| mask | c.1);
        let mask = match choice {
            GameCores::Unchanged => all,
            GameCores::OnePerCore => self
                .0
                .iter()
                .fold(0, |mask, c| mask | c.1.isolate_lowest_one()),
            GameCores::Performance => {
                let best = self.0.iter().map(|c| c.0).max()?;
                let fast = self.0.iter().filter(|c| c.0 == best);
                fast.fold(0, |mask, c| mask | c.1)
            }
        };
        (mask != 0 && mask != all).then_some(mask)
    }
}

fn cores() -> Result<Cores> {
    // One mask cannot describe more than 64 threads.
    if unsafe { GetActiveProcessorGroupCount() } != 1 {
        return Err(Error::Invalid("this processor has too many cores".into()));
    }
    let mut size = 0;
    unsafe {
        // The first call only asks for the buffer size, so its error is expected.
        let _ = GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut size);
        // u64 elements keep the buffer aligned for the structs.
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let start = buffer.as_mut_ptr() as *mut SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX;
        GetLogicalProcessorInformationEx(RelationProcessorCore, Some(start), &mut size)?;
        let mut list = Vec::new();
        let mut offset = 0;
        while offset < size as usize {
            let item = &*(start.byte_add(offset));
            let core = &item.Anonymous.Processor;
            list.push((core.EfficiencyClass, core.GroupMask[0].Mask));
            offset += item.Size as usize;
        }
        Ok(Cores(list))
    }
}

pub struct WindowsProcesses;

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Owned<HANDLE>> {
    match unsafe { OpenProcess(access, false, pid) } {
        Ok(handle) => Ok(unsafe { Owned::new(handle) }),
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {
            Err(Error::AccessDenied("this program".into()))
        }
        Err(e) => Err(e.into()),
    }
}

impl Processes for WindowsProcesses {
    fn list(&self) -> Vec<(u32, String)> {
        crate::system::processes()
    }

    fn started(&self, pid: u32) -> Option<u64> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
        let (mut created, mut exited, mut rest) = (
            FILETIME::default(),
            FILETIME::default(),
            [FILETIME::default(); 2],
        );
        let [kernel, user] = &mut rest;
        unsafe { GetProcessTimes(*process, &mut created, &mut exited, kernel, user) }.ok()?;
        // Others may hold a handle to a process that has already ended.
        if exited != FILETIME::default() {
            return None;
        }
        Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
    }

    fn read(&self, pid: u32) -> Result<Tuning> {
        let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
        let (mut affinity, mut system) = (0, 0);
        let mut power = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ..Default::default()
        };
        unsafe {
            let priority = GetPriorityClass(*process);
            if priority == 0 {
                return Err(windows::core::Error::from_win32().into());
            }
            GetProcessAffinityMask(*process, &mut affinity, &mut system)?;
            GetProcessInformation(
                *process,
                ProcessPowerThrottling,
                &mut power as *mut _ as *mut _,
                size_of_val(&power) as u32,
            )?;
            Ok(Tuning {
                priority: Some(priority),
                affinity: Some(affinity),
                efficiency: Some(power.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0),
            })
        }
    }

    fn write(&self, pid: u32, tuning: &Tuning) -> Result<()> {
        if *tuning == Tuning::default() {
            return Ok(());
        }
        let process = open(pid, PROCESS_SET_INFORMATION)?;
        unsafe {
            if let Some(priority) = tuning.priority {
                SetPriorityClass(*process, PROCESS_CREATION_FLAGS(priority))?;
            }
            if let Some(affinity) = tuning.affinity {
                SetProcessAffinityMask(*process, affinity)?;
            }
            if let Some(efficiency) = tuning.efficiency {
                let speed = if efficiency {
                    PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                } else {
                    // Leaves the decision to Windows again.
                    0
                };
                let power = PROCESS_POWER_THROTTLING_STATE {
                    Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    ControlMask: speed,
                    StateMask: speed,
                };
                SetProcessInformation(
                    *process,
                    ProcessPowerThrottling,
                    &power as *const _ as *const _,
                    size_of_val(&power) as u32,
                )?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "gaming_tests.rs"]
mod tests;
