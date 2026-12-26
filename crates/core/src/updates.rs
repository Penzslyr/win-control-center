//! Pausing Windows Update, in the same place where the Settings app does it. Windows
//! resumes by itself at the end date, so updates can never stay off for good.

use crate::catalog::{Tweak, TweakOp};
use crate::model::*;
use crate::targets::registry;
use crate::{Error, Result};
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};

const KEY: &str = "SOFTWARE\\Microsoft\\WindowsUpdate\\UX\\Settings";
const EXPIRY: &str = "PauseUpdatesExpiryTime";
const STARTS: [&str; 3] = [
    "PauseUpdatesStartTime",
    "PauseFeatureUpdatesStartTime",
    "PauseQualityUpdatesStartTime",
];
const ENDS: [&str; 3] = [
    EXPIRY,
    "PauseFeatureUpdatesEndTime",
    "PauseQualityUpdatesEndTime",
];
/// The longest pause that Windows itself offers.
pub const MAX_WEEKS: u8 = 5;

/// Pauses updates from now on, or resumes them for `None`.
pub fn pause(weeks: Option<u8>, now: OffsetDateTime) -> Result<Tweak> {
    if weeks.is_some_and(|w| w == 0 || w > MAX_WEEKS) {
        let message = format!("updates can be paused for 1 to {MAX_WEEKS} weeks");
        return Err(Error::Invalid(message));
    }
    let text = |at: OffsetDateTime| {
        at.to_offset(time::UtcOffset::UTC)
            .replace_nanosecond(0)
            .ok()
            .and_then(|at| at.format(&Rfc3339).ok())
            .ok_or_else(|| Error::Invalid("the clock of this PC is not usable".into()))
    };
    let state = |after: Option<Duration>| {
        Ok::<_, Error>(match after {
            Some(after) => State::present(Value::Registry(RegData::Sz(text(now + after)?))),
            None => State::absent(),
        })
    };
    let start = state(weeks.map(|_| Duration::ZERO))?;
    let end = state(weeks.map(|w| Duration::weeks(w.into())))?;
    let target = |name: &str| Target::Registry {
        hive: Hive::HKLM,
        key: KEY.into(),
        name: name.into(),
        view: View::Bit64,
    };
    let operations = STARTS
        .iter()
        .map(|name| TweakOp::new(target(name), start.clone()))
        .chain(
            ENDS.iter()
                .map(|name| TweakOp::new(target(name), end.clone())),
        )
        .collect();
    let label = "Windows Update pause".into();
    let mut tweak = Tweak::found("privacy", "privacy.updatePause".into(), label, operations);
    tweak.scope = Scope::Machine;
    Ok(tweak)
}

/// End of the current pause, whoever started it.
pub fn paused_until(now: OffsetDateTime) -> Result<Option<String>> {
    let state = registry::read(Hive::HKLM, View::Bit64, KEY, EXPIRY)?;
    let Some(Value::Registry(RegData::Sz(text))) = state.value else {
        return Ok(None);
    };
    let is_ahead = OffsetDateTime::parse(&text, &Rfc3339).is_ok_and(|end| end > now);
    Ok(is_ahead.then_some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn writes_the_dates_that_windows_expects() {
        let now = datetime!(2026-12-26 13:04:45.5 +7);
        let tweak = pause(Some(5), now).unwrap();
        let value = |name: &str| {
            let op = tweak
                .operations
                .iter()
                .find(|o| matches!(&o.target, Target::Registry { name: n, .. } if n == name));
            match &op.unwrap().apply.value {
                Some(Value::Registry(RegData::Sz(text))) => text.clone(),
                other => panic!("unexpected {other:?}"),
            }
        };
        assert_eq!(tweak.operations.len(), 6);
        assert_eq!(value("PauseUpdatesStartTime"), "2026-12-26T06:04:45Z");
        assert_eq!(value("PauseQualityUpdatesEndTime"), "2027-01-30T06:04:45Z");
        assert!(pause(None, now)
            .unwrap()
            .operations
            .iter()
            .all(|o| !o.apply.exists));
        assert!(pause(Some(0), now).is_err() && pause(Some(6), now).is_err());
    }

    #[test]
    fn reads_this_machine() {
        paused_until(OffsetDateTime::now_utc()).unwrap();
    }
}
