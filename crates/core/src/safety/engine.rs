//! Apply and undo. The order is always: record the original, then change it, then verify.

use super::Store;
use crate::catalog::{Catalog, Tweak, TweakOp};
use crate::model::*;
use crate::targets::Backend;
use crate::{Error, Result};
use std::collections::HashSet;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use uuid::Uuid;

pub struct Engine<B> {
    pub backend: B,
    pub store: Store,
    pub scope: Scope,
    pub system: SystemInfo,
    pub user_sid: String,
}

pub struct ApplyRequest<'a> {
    pub ids: &'a [String],
    pub trigger: Trigger,
    pub restore_point: RestorePointRef,
}

fn now() -> String {
    let now = OffsetDateTime::now_utc();
    now.replace_nanosecond(0)
        .unwrap_or(now)
        .format(&Rfc3339)
        .unwrap_or_default()
}

impl<B: Backend> Engine<B> {
    /// Applies catalog tweaks. See `apply_tweaks`.
    pub fn apply(&self, catalog: &Catalog, request: ApplyRequest) -> Result<ChangeSet> {
        let mut seen = HashSet::new();
        let mut tweaks = Vec::new();
        for id in request.ids {
            let tweak = catalog.get(id)?;
            if seen.insert(id) {
                tweaks.push(tweak.clone());
            }
        }
        self.apply_tweaks(&tweaks, request.trigger, request.restore_point)
    }

    /// Applies tweaks of this engine's scope. Fails before touching anything if one is
    /// invalid or unsupported; later failures are recorded per item in the result.
    pub fn apply_tweaks(
        &self,
        tweaks: &[Tweak],
        trigger: Trigger,
        restore_point: RestorePointRef,
    ) -> Result<ChangeSet> {
        let mut targets = HashSet::new();
        for tweak in tweaks {
            if tweak.scope != self.scope {
                let message = format!("{} belongs to another scope", tweak.id);
                return Err(Error::Invalid(message));
            }
            if !tweak.supports(&self.system) {
                return Err(Error::Unsupported(tweak.id.clone()));
            }
            for op in &tweak.operations {
                if !op.target.fits(&op.apply) || !targets.insert(op.target.id()) {
                    return Err(Error::Invalid(format!("{} is not consistent", tweak.id)));
                }
            }
        }
        let plan = tweaks
            .iter()
            .flat_map(|t| t.operations.iter().map(move |op| (t, op, &op.apply)))
            .collect();
        self.execute(plan, trigger, restore_point)
    }

    /// Sets every supported item that has a known Windows default back to it.
    pub fn restore_defaults(
        &self,
        catalog: &Catalog,
        restore_point: RestorePointRef,
    ) -> Result<ChangeSet> {
        let mut plan = Vec::new();
        for item in self.default_plan(catalog) {
            if !item.1.is_default(&self.backend.read(&item.1.target)?) {
                plan.push(item);
            }
        }
        self.execute(plan, Trigger::RestoreDefaults, restore_point)
    }

    /// Returns one catalog item to its recorded original, or to the Windows default if
    /// it already had our value before this app was used.
    pub fn turn_off(
        &self,
        catalog: &Catalog,
        id: &str,
        restore_point: RestorePointRef,
    ) -> Result<ChangeSet> {
        let mut tweak = catalog.get(id)?.clone();
        let baseline = self.store.baseline()?;
        for op in &mut tweak.operations {
            op.apply = original(&baseline, op).ok_or_else(|| {
                Error::Invalid("the original state of this item is not known".into())
            })?;
        }
        self.apply_tweaks(&[tweak], Trigger::Manual, restore_point)
    }

    /// Present state of every catalog item of this scope that this PC supports.
    pub fn status(&self, catalog: &Catalog) -> Result<Vec<TweakInfo>> {
        let baseline = self.store.baseline()?;
        let mut list = Vec::new();
        for tweak in &catalog.tweaks {
            if tweak.scope != self.scope || !tweak.supports(&self.system) {
                continue;
            }
            let mut states = Vec::new();
            for op in &tweak.operations {
                states.push((op, self.backend.read(&op.target)?));
            }
            // A removed app is only of interest if it was removed here.
            let is_missing = |(op, current): &(&TweakOp, State)| {
                !current.exists
                    && match op.target {
                        Target::Service { .. } => true,
                        Target::App { .. } => !baseline.entries.contains_key(&op.target.id()),
                        _ => false,
                    }
            };
            let present = || states.iter().filter(|s| !is_missing(s));
            let state = if present().next().is_none() {
                TweakState::Missing
            } else if present().all(|(op, current)| current.matches(&op.apply)) {
                TweakState::On
            } else {
                TweakState::Off
            };
            list.push(TweakInfo {
                id: tweak.id.clone(),
                module: tweak.module.clone(),
                scope: tweak.scope,
                risk: tweak.risk,
                reversibility: tweak.reversibility,
                requires: tweak.requires,
                state,
                can_turn_off: tweak
                    .operations
                    .iter()
                    .all(|op| original(&baseline, op).is_some()),
                target: tweak.operations[0].target.clone(),
                current: states.swap_remove(0).1,
            });
        }
        Ok(list)
    }

    fn default_plan<'a>(&self, catalog: &'a Catalog) -> Plan<'a> {
        catalog
            .tweaks
            .iter()
            .filter(|t| t.scope == self.scope && t.supports(&self.system))
            .flat_map(|t| t.operations.iter().map(move |op| (t, op)))
            .filter_map(|(t, op)| Some((t, op, op.windows_default.as_ref()?)))
            .collect()
    }

    /// IDs of items that `restore_defaults` would change.
    pub fn non_default(&self, catalog: &Catalog) -> Result<Vec<String>> {
        let mut ids: Vec<String> = Vec::new();
        for (tweak, op, default) in self.default_plan(catalog) {
            let current = self.backend.read(&op.target)?;
            // A service that is not installed cannot be reset.
            let is_gone = !current.exists && matches!(default.value, Some(Value::Service(_)));
            let differs = !is_gone && !op.is_default(&current);
            if differs && ids.last() != Some(&tweak.id) {
                ids.push(tweak.id.clone());
            }
        }
        Ok(ids)
    }

    /// Whether every operation of a tweak already has its applied value.
    pub fn is_applied(&self, tweak: &Tweak) -> Result<bool> {
        for op in &tweak.operations {
            if !self.backend.read(&op.target)?.matches(&op.apply) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn execute(
        &self,
        plan: Plan,
        trigger: Trigger,
        restore_point: RestorePointRef,
    ) -> Result<ChangeSet> {
        let mut operations = Vec::new();
        for (tweak, op, desired) in plan {
            let before = self.backend.read(&op.target)?;
            // An uninstalled service or a removed task cannot be configured.
            let is_gone = !before.exists
                && match &desired.value {
                    Some(Value::Service(_)) => true,
                    Some(Value::Task(task)) => task.xml.is_none(),
                    _ => false,
                };
            let unchanged = is_gone || before.matches(desired);
            operations.push(Operation {
                seq: operations.len() as u32 + 1,
                tweak_id: tweak.id.clone(),
                label: tweak.label.clone(),
                risk: tweak.risk,
                reversibility: tweak.reversibility,
                requires: tweak.requires,
                target: op.target.clone(),
                created_key: if unchanged || !desired.exists {
                    None
                } else {
                    self.backend.missing_key(&op.target)?
                },
                after: if unchanged {
                    before.clone()
                } else {
                    desired.clone()
                },
                before,
                status: if unchanged {
                    OpStatus::Unchanged
                } else {
                    OpStatus::Pending
                },
                error: None,
                reverted_at: None,
            });
        }
        let module = match operations
            .first()
            .and_then(|o| o.tweak_id.split('.').next())
        {
            Some(m)
                if operations
                    .iter()
                    .all(|o| o.tweak_id.split('.').next() == Some(m)) =>
            {
                m
            }
            _ => "multiple",
        };
        let mut change = ChangeSet {
            schema_version: SCHEMA_VERSION,
            id: Uuid::now_v7(),
            created_at: now(),
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
            scope: self.scope,
            user_sid: self.user_sid.clone(),
            origin: Origin {
                module: module.to_owned(),
                trigger,
            },
            system: self.system.clone(),
            restore_point,
            status: ChangeStatus::Pending,
            operations,
        };
        change.refresh_status();
        if change.status == ChangeStatus::Unchanged {
            return Ok(change);
        }

        // Nothing below runs unless the original state is safely on disk.
        self.record_baseline(&change)?;
        self.store.save(&change)?;

        let mut start = 0;
        while start < change.operations.len() {
            let id = change.operations[start].tweak_id.clone();
            let len = change.operations[start..]
                .iter()
                .take_while(|o| o.tweak_id == id)
                .count();
            self.apply_tweak(&mut change.operations[start..start + len]);
            start += len;
            change.refresh_status();
            self.store.save(&change)?;
        }
        self.collapse(&mut change)?;
        self.prune_baseline()?;
        Ok(change)
    }

    /// When a change happens to bring a target back to its recorded original, nothing of
    /// ours is left on it. All records of that target then count as undone.
    fn collapse(&self, change: &mut ChangeSet) -> Result<()> {
        let baseline = self.store.baseline()?;
        let back: HashSet<String> = change
            .operations
            .iter()
            .filter(|op| op.status == OpStatus::Applied)
            .filter(|op| {
                let original = baseline.entries.get(&op.target.id());
                original.is_some_and(|e| e.value.matches(&op.after))
            })
            .map(|op| op.target.id())
            .collect();
        if back.is_empty() {
            return Ok(());
        }
        for mut record in self.store.list()?.0 {
            let mut touched = false;
            for op in &mut record.operations {
                if !op.status.is_active() || !back.contains(&op.target.id()) {
                    continue;
                }
                if let (false, Some(top)) = (op.before.exists, &op.created_key) {
                    if let Err(e) = self.backend.remove_created_key(&op.target, top) {
                        tracing::warn!("could not remove {top}: {e}");
                    }
                }
                settle::<Error>(op, Ok(Some(None)));
                touched = true;
            }
            if touched {
                record.refresh_status();
                self.store.save(&record)?;
                if record.id == change.id {
                    *change = record;
                }
            }
        }
        Ok(())
    }

    /// Applies one tweak completely or not at all.
    fn apply_tweak(&self, operations: &mut [Operation]) {
        let mut failure = None;
        for (index, op) in operations.iter_mut().enumerate() {
            if op.status != OpStatus::Pending {
                continue;
            }
            match self.write_verified(&op.target, &op.after) {
                Ok(note) => {
                    op.status = OpStatus::Applied;
                    op.error = note;
                }
                Err(e) => {
                    failure = Some((index, e.to_string()));
                    break;
                }
            }
        }
        let Some((failed, message)) = failure else {
            return;
        };
        for (index, op) in operations.iter_mut().enumerate().rev() {
            if !op.status.is_active() {
                continue;
            }
            // The failing write may have gone through in part, so it is undone as well.
            let undone = index > failed
                || self
                    .restore(&op.target, op.created_key.as_deref(), &op.before)
                    .is_ok();
            op.status = if undone {
                OpStatus::Failed
            } else {
                OpStatus::Conflict
            };
            op.error = Some(match (index == failed, undone) {
                (true, _) => message.clone(),
                (false, true) => "Undone because another part of this item failed.".into(),
                (false, false) => {
                    "Another part of this item failed, and undoing this part failed too.".into()
                }
            });
        }
    }

    fn write_verified(&self, target: &Target, state: &State) -> Result<Option<String>> {
        let note = self.backend.write(target, state)?;
        if self.backend.read(target)?.matches(state) {
            return Ok(note);
        }
        Err(Error::Invalid(
            "Windows accepted the change but did not keep it".into(),
        ))
    }

    fn restore(
        &self,
        target: &Target,
        created_key: Option<&str>,
        state: &State,
    ) -> Result<Option<String>> {
        // Avoids an unnecessary write, which could be denied, when nothing changed.
        let note = if self.backend.read(target)? == *state {
            None
        } else {
            self.write_verified(target, state)?
        };
        if let (false, Some(top)) = (state.exists, created_key) {
            // The value is already restored; a leftover empty key is harmless.
            if let Err(e) = self.backend.remove_created_key(target, top) {
                tracing::warn!("could not remove {top}: {e}");
            }
        }
        Ok(note)
    }

    /// Undoes one change, or a single tweak within it. With `force`, values that
    /// something else has modified since are overwritten too.
    pub fn rollback(&self, id: Uuid, tweak_id: Option<&str>, force: bool) -> Result<ChangeSet> {
        let mut change = self.store.load(id)?;
        for op in change.operations.iter_mut().rev() {
            if !op.status.is_active() || tweak_id.is_some_and(|t| t != op.tweak_id) {
                continue;
            }
            let result = self.backend.read(&op.target).and_then(|current| {
                if !force && !current.matches(&op.after) && !current.matches(&op.before) {
                    return Ok(None);
                }
                self.restore(&op.target, op.created_key.as_deref(), &op.before)
                    .map(Some)
            });
            settle(op, result);
        }
        change.refresh_status();
        self.store.save(&change)?;
        self.prune_baseline()?;
        Ok(change)
    }

    /// Returns every changed item to the state it had before this app touched it.
    pub fn revert_all(&self, force: bool) -> Result<RevertReport> {
        let baseline = self.store.baseline()?;
        let (mut changes, unreadable) = self.store.list()?;
        let mut report = RevertReport {
            failures: unreadable,
            ..Default::default()
        };
        for (key, entry) in &baseline.entries {
            let mut active: Vec<&mut Operation> = changes
                .iter_mut()
                .flat_map(|c| c.operations.iter_mut())
                .filter(|o| o.status.is_active() && o.target.id() == *key)
                .collect();
            let latest = active.last().map(|o| (**o).clone());
            let label = latest
                .as_ref()
                .map_or(key, |o| o.label.as_ref().unwrap_or(&o.tweak_id))
                .clone();
            let result = self.backend.read(&entry.target).and_then(|current| {
                // An interrupted change may have left either of its two values. Without a
                // readable record, only the original itself is recognized.
                let known = current.matches(&entry.value)
                    || latest.as_ref().is_some_and(|o| {
                        current.matches(&o.after)
                            || (o.status == OpStatus::Pending && current.matches(&o.before))
                    });
                if !force && !known {
                    return Ok(None);
                }
                self.restore(&entry.target, entry.created_key.as_deref(), &entry.value)
                    .map(Some)
            });
            match &result {
                Ok(Some(_)) => report.reverted += 1,
                Ok(None) => report.conflicts.push(label),
                Err(e) => report.failures.push(format!("{label}: {e}")),
            }
            let result = result.map_err(|e| e.to_string());
            for op in &mut active {
                settle(op, result.clone());
            }
        }
        for change in &mut changes {
            let before = change.status;
            change.refresh_status();
            if change.status != before
                || change
                    .operations
                    .iter()
                    .any(|o| o.status == OpStatus::Conflict)
            {
                self.store.save(change)?;
            }
        }
        self.prune_baseline()?;
        Ok(report)
    }

    /// Accepts the current state of an interrupted change instead of undoing it.
    pub fn keep_interrupted(&self, id: Uuid) -> Result<ChangeSet> {
        let mut change = self.store.load(id)?;
        for op in &mut change.operations {
            if op.status != OpStatus::Pending {
                continue;
            }
            let current = self.backend.read(&op.target)?;
            (op.status, op.error) = if current.matches(&op.after) {
                (OpStatus::Applied, None)
            } else if current.matches(&op.before) {
                let message = "Interrupted before it was applied.";
                (OpStatus::Failed, Some(message.into()))
            } else {
                (OpStatus::Conflict, Some(CHANGED_ELSEWHERE.into()))
            };
        }
        change.refresh_status();
        self.store.save(&change)?;
        self.prune_baseline()?;
        Ok(change)
    }

    /// Targets that may still carry a value written by this app. While any record is
    /// damaged, every known original counts, because its owner may be the damaged one.
    fn active_targets(&self, baseline: &Baseline) -> Result<HashSet<String>> {
        let (changes, unreadable) = self.store.list()?;
        let mut active: HashSet<String> = changes
            .iter()
            .flat_map(|c| &c.operations)
            .filter(|o| o.status.is_active())
            .map(|o| o.target.id())
            .collect();
        if !unreadable.is_empty() {
            active.extend(baseline.entries.keys().cloned());
        }
        Ok(active)
    }

    /// Remembers originals of targets that carry no change of ours yet.
    fn record_baseline(&self, change: &ChangeSet) -> Result<()> {
        let mut baseline = self.store.baseline()?;
        let active = self.active_targets(&baseline)?;
        for op in &change.operations {
            let key = op.target.id();
            if op.status != OpStatus::Pending || active.contains(&key) {
                continue;
            }
            let entry = BaselineEntry {
                first_seen_at: change.created_at.clone(),
                journal_id: change.id,
                target: op.target.clone(),
                value: op.before.clone(),
                created_key: op.created_key.clone(),
            };
            baseline.entries.insert(key, entry);
        }
        self.store.save_baseline(&baseline)
    }

    /// Forgets originals once nothing of ours is left on a target, so that later
    /// changes made by the user are not undone by "Revert My Changes".
    fn prune_baseline(&self) -> Result<()> {
        let mut baseline = self.store.baseline()?;
        let count = baseline.entries.len();
        if count == 0 {
            return Ok(());
        }
        let active = self.active_targets(&baseline)?;
        baseline.entries.retain(|key, _| active.contains(key));
        if baseline.entries.len() == count {
            return Ok(());
        }
        self.store.save_baseline(&baseline)
    }
}

/// Items with the state each of their operations should get.
type Plan<'a> = Vec<(&'a Tweak, &'a TweakOp, &'a State)>;

fn original(baseline: &Baseline, op: &TweakOp) -> Option<State> {
    let recorded = baseline.entries.get(&op.target.id());
    recorded
        .map(|e| e.value.clone())
        .or_else(|| op.windows_default.clone())
}

const CHANGED_ELSEWHERE: &str = "Changed by Windows or another app since then.";

/// Records the outcome of an undo attempt. `Ok(None)` means the value was modified elsewhere.
fn settle<E: ToString>(op: &mut Operation, result: std::result::Result<Option<Option<String>>, E>) {
    match result {
        Ok(Some(note)) => {
            op.status = OpStatus::Reverted;
            op.reverted_at = Some(now());
            op.error = note;
        }
        Ok(None) => {
            op.status = OpStatus::Conflict;
            op.error = Some(CHANGED_ELSEWHERE.into());
        }
        // The status stays active, so the undo can be tried again.
        Err(e) => op.error = Some(e.to_string()),
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
