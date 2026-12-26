//! Ping measurements, and an honest comparison of two of them. The network is used only
//! while the user runs a measurement.

use crate::safety::{read_json, write_json};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::net::{IpAddr, Ipv4Addr, ToSocketAddrs};
use std::path::Path;
use std::time::{Duration, Instant};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;
use ts_rs::TS;
use windows::Win32::NetworkManagement::IpHelper::{
    IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY,
};

const SAMPLES: u32 = 100;
const PAUSE: Duration = Duration::from_millis(100);
const TIMEOUT_MS: u32 = 1000;
/// Gives up when a target does not answer at all.
const GIVE_UP_AFTER: u32 = 5;
/// Differences below this cannot be noticed, whatever the statistics say.
const SMALLEST_CHANGE_MS: f64 = 1.0;
const SMALLEST_CHANGE: f64 = 0.05;
/// 99% confidence, two-sided.
const Z_LIMIT: f64 = 2.576;
const ENOUGH_ANSWERS: usize = 30;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Run {
    taken_at: String,
    sent: u32,
    /// Answer times in milliseconds, in the order they were measured.
    times: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Saved {
    host: String,
    reference: Run,
    latest: Option<Run>,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PingStats {
    pub taken_at: String,
    /// Middle value, in milliseconds.
    pub ping: f64,
    /// Average difference between one answer and the next, in milliseconds.
    pub jitter: f64,
    pub lost: u32,
    pub sent: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PingVerdict {
    Faster,
    Slower,
    NoChange,
    /// Too many answers were lost to compare.
    Unclear,
}

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct PingReport {
    pub host: String,
    pub reference: PingStats,
    pub latest: Option<PingStats>,
    pub verdict: Option<PingVerdict>,
}

impl Run {
    fn stats(&self) -> PingStats {
        let steps = self.times.windows(2).map(|w| (w[1] - w[0]).abs());
        let count = self.times.len().saturating_sub(1).max(1);
        PingStats {
            taken_at: self.taken_at.clone(),
            ping: median(&self.times),
            jitter: steps.sum::<f64>() / count as f64,
            lost: self.sent.saturating_sub(self.times.len() as u32),
            sent: self.sent,
        }
    }

    /// How far the ping moved by itself between the two halves of this run.
    fn drift(&self) -> f64 {
        let (a, b) = self.times.split_at(self.times.len() / 2);
        (median(a) - median(b)).abs()
    }
}

impl Saved {
    fn report(&self) -> PingReport {
        PingReport {
            host: self.host.clone(),
            reference: self.reference.stats(),
            latest: self.latest.as_ref().map(Run::stats),
            verdict: self.latest.as_ref().map(|l| compare(&self.reference, l)),
        }
    }
}

fn median(times: &[f64]) -> f64 {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    match sorted.len() {
        0 => 0.0,
        n if n % 2 == 1 => sorted[n / 2],
        n => (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0,
    }
}

/// Calls something a change only if it is large enough to matter, larger than what the
/// connection does by itself, and unlikely to be chance (Mann-Whitney U test).
fn compare(before: &Run, after: &Run) -> PingVerdict {
    if before.times.len().min(after.times.len()) < ENOUGH_ANSWERS {
        return PingVerdict::Unclear;
    }
    let (old, new) = (median(&before.times), median(&after.times));
    let needed = SMALLEST_CHANGE_MS
        .max(old * SMALLEST_CHANGE)
        .max(before.drift())
        .max(after.drift());
    if (new - old).abs() < needed || z_score(&before.times, &after.times).abs() < Z_LIMIT {
        PingVerdict::NoChange
    } else if new < old {
        PingVerdict::Faster
    } else {
        PingVerdict::Slower
    }
}

fn z_score(a: &[f64], b: &[f64]) -> f64 {
    let mut wins = 0.0;
    for x in a {
        for y in b {
            wins += match x.total_cmp(y) {
                std::cmp::Ordering::Greater => 1.0,
                std::cmp::Ordering::Equal => 0.5,
                std::cmp::Ordering::Less => 0.0,
            };
        }
    }
    let (n, m) = (a.len() as f64, b.len() as f64);
    (wins - n * m / 2.0) / (n * m * (n + m + 1.0) / 12.0).sqrt()
}

/// Finds the address of a host name, or reads an address.
fn resolve(host: &str) -> Result<Ipv4Addr> {
    let is_plain = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
    if host.is_empty() || host.len() > 253 || !host.chars().all(is_plain) {
        let message = "enter a host name or an IPv4 address, without http:// or a port";
        return Err(Error::Invalid(message.into()));
    }
    (host, 0)
        .to_socket_addrs()
        .ok()
        .and_then(|mut found| {
            found.find_map(|a| match a.ip() {
                IpAddr::V4(ip) => Some(ip),
                IpAddr::V6(_) => None,
            })
        })
        .ok_or_else(|| Error::Invalid(format!("no IPv4 address was found for {host}")))
}

/// Time until the answer in milliseconds, or `None` if it was lost.
fn ping(handle: windows::Win32::Foundation::HANDLE, address: Ipv4Addr) -> Option<f64> {
    let data = [0u8; 32];
    // Room for the reply, the echoed data and an error message, aligned for the struct.
    let mut buffer = [0u64; 32];
    let size = size_of_val(&buffer) as u32;
    let start = Instant::now();
    let count = unsafe {
        IcmpSendEcho(
            handle,
            u32::from_ne_bytes(address.octets()),
            data.as_ptr() as *const _,
            data.len() as u16,
            None,
            buffer.as_mut_ptr() as *mut _,
            size,
            TIMEOUT_MS,
        )
    };
    // Windows reports whole milliseconds only, so the time is taken here.
    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
    let reply = unsafe { &*(buffer.as_ptr() as *const ICMP_ECHO_REPLY) };
    (count > 0 && reply.Status == 0).then_some((elapsed * 100.0).round() / 100.0)
}

struct Icmp(windows::Win32::Foundation::HANDLE);

impl Drop for Icmp {
    fn drop(&mut self) {
        let _ = unsafe { IcmpCloseHandle(self.0) };
    }
}

fn run(address: Ipv4Addr, samples: u32) -> Result<Run> {
    let icmp = Icmp(unsafe { IcmpCreateFile()? });
    // Not counted: it also has to find the way to the target.
    ping(icmp.0, address);
    let mut times = Vec::new();
    for sent in 1..=samples {
        times.extend(ping(icmp.0, address));
        if times.is_empty() && sent >= GIVE_UP_AFTER {
            let message = "the target does not answer. Many servers ignore pings; try another one";
            return Err(Error::Invalid(message.into()));
        }
        std::thread::sleep(PAUSE);
    }
    let taken_at = OffsetDateTime::now_utc().format(&Rfc3339);
    Ok(Run {
        taken_at: taken_at.unwrap_or_default(),
        sent: samples,
        times,
    })
}

/// The saved measurements, if any. A damaged file only costs a new measurement.
pub fn load(path: &Path) -> Option<PingReport> {
    saved(path).map(|s| s.report())
}

fn saved(path: &Path) -> Option<Saved> {
    read_json(path).ok().flatten()
}

/// Measures a target. The first result for it becomes the reference, which is kept on
/// disk because some settings need a restart before they can be compared.
pub fn measure(path: &Path, host: &str) -> Result<PingReport> {
    let host = host.trim().to_lowercase();
    let result = run(resolve(&host)?, SAMPLES)?;
    keep(path, host, result)
}

fn keep(path: &Path, host: String, result: Run) -> Result<PingReport> {
    let new = match saved(path).filter(|s| s.host == host) {
        Some(old) => Saved {
            latest: Some(result),
            ..old
        },
        None => Saved {
            host,
            reference: result,
            latest: None,
        },
    };
    write_json(path, &new)?;
    Ok(new.report())
}

/// Compares later measurements with the latest one instead.
pub fn use_latest(path: &Path) -> Result<Option<PingReport>> {
    let Some(mut saved) = saved(path) else {
        return Ok(None);
    };
    if let Some(latest) = saved.latest.take() {
        saved.reference = latest;
        write_json(path, &saved)?;
    }
    Ok(Some(saved.report()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Repeatable values around a center, spread evenly by up to `spread` to each side.
    fn around(center: f64, spread: f64) -> Run {
        let times = (0..100)
            .map(|i| center + spread * (f64::from(i * 37 % 100) / 50.0 - 1.0))
            .collect();
        Run {
            taken_at: String::new(),
            sent: 100,
            times,
        }
    }

    #[test]
    fn tells_real_changes_from_noise() {
        let before = around(30.0, 3.0);
        assert_eq!(compare(&before, &around(24.0, 3.0)), PingVerdict::Faster);
        assert_eq!(compare(&before, &around(36.0, 3.0)), PingVerdict::Slower);
        assert_eq!(compare(&before, &around(30.2, 3.0)), PingVerdict::NoChange);
        // Clearly different by the statistics, yet too small to notice.
        assert_eq!(
            compare(&around(2.0, 0.1), &around(2.6, 0.1)),
            PingVerdict::NoChange
        );
        // The connection got slower by itself during the first run.
        let mut drifting = around(20.0, 1.0);
        drifting.times[50..].iter_mut().for_each(|t| *t += 20.0);
        assert_eq!(
            compare(&drifting, &around(22.0, 1.0)),
            PingVerdict::NoChange
        );
        let mut lossy = around(10.0, 1.0);
        lossy.times.truncate(10);
        assert_eq!(compare(&before, &lossy), PingVerdict::Unclear);
    }

    #[test]
    fn counts_loss_and_jitter() {
        let run = Run {
            taken_at: String::new(),
            sent: 5,
            times: vec![10.0, 12.0, 11.0],
        };
        let stats = run.stats();
        assert_eq!((stats.ping, stats.jitter, stats.lost), (11.0, 1.5, 2));
    }

    #[test]
    fn the_first_result_is_the_reference_until_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ping.json");
        assert!(load(&path).is_none());
        let first = keep(&path, "a".into(), around(30.0, 1.0)).unwrap();
        assert!(first.latest.is_none() && first.verdict.is_none());
        let second = keep(&path, "a".into(), around(10.0, 1.0)).unwrap();
        assert_eq!(second.verdict, Some(PingVerdict::Faster));
        let moved = use_latest(&path).unwrap().unwrap();
        assert!(moved.latest.is_none() && moved.reference.ping < 11.0);
        // Another target cannot be compared with this one.
        let other = keep(&path, "b".into(), around(50.0, 1.0)).unwrap();
        assert_eq!((other.host.as_str(), other.latest.is_none()), ("b", true));
    }

    #[test]
    fn pings_this_machine() {
        let result = run(Ipv4Addr::LOCALHOST, 3).unwrap();
        assert_eq!(result.times.len(), 3);
        for bad in ["", "http://x", "a b", "1.1.1.1:80", "&calc"] {
            assert!(resolve(bad).is_err(), "{bad}");
        }
    }
}
