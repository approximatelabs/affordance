//! Shared provider cooldowns across bindings sharing a `quota_group`.
use super::{lock, now_ms};
use serde::{Deserialize, Serialize};
use serde_json::{Value as J, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Upper bound on any provider cooldown duration (matches `RetryPolicy`'s `RETRY_AFTER_MAX_MS`).
const MAX_COOLDOWN_MS: u64 = 300_000;
/// Base wait when a 429 carries no `Retry-After` or rate-limit reset header.
const FALLBACK_BASE_MS: u64 = 1_000;
/// Advisory cooldown snapshot file stored inside the run directory.
pub(super) const COOLDOWNS_FILE: &str = "cooldowns.json";

/// A lease granted by a [`QuotaCoordinator`] for one model attempt in a quota group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaLease {
    /// The quota group this lease belongs to.
    pub group: String,
    /// Cooldown epoch when this lease was granted (fences late completions).
    pub epoch: u64,
    /// True when this attempt is the single recovery probe after a cooldown expired.
    pub is_probe: bool,
}

/// Admission decision returned by [`QuotaCoordinator::try_acquire`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuotaAdmission {
    /// Proceed with the attempt under this lease.
    Allow(QuotaLease),
    /// Group is cooling or a recovery probe is already in flight; retry admission after `Duration`.
    Wait(Duration),
}

/// How a leased attempt ended, reported to [`QuotaCoordinator::finish`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaOutcome {
    /// A real non-429 HTTP response head arrived from the provider (proves recovery for a probe).
    Recovered,
    /// The attempt did not reach a non-429 response head (unsent, cancelled, aborted before
    /// headers, pre-head transport failure, or panic). For a probe, hands the probe immediately
    /// to the next queued call without reopening the group.
    Inconclusive,
    /// The attempt hit a provider rate limit (already recorded via `record_rate_limit`).
    RateLimited,
}

/// Snapshot of one active cooling or probing quota group, reported in [`super::Control::status`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaStatus {
    /// Cooldown state: `"cooling"` or `"probing"`.
    pub state: String,
    /// Remaining milliseconds until cooldown expires (0 while probing).
    pub remaining_ms: u64,
    /// Consecutive provider rate limits observed without an intervening recovery.
    pub consecutive: u32,
    /// Monotonic cooldown epoch.
    pub epoch: u64,
}

/// Coordinates shared provider cooldowns across bindings in the same `quota_group`.
///
/// Implementations must keep `try_acquire` fast and non-blocking because the model gate calls it
/// while selecting the next lane to dispatch.
pub trait QuotaCoordinator: Send + Sync {
    /// Attempt to admit one call for `group` at `now`.
    fn try_acquire(&self, group: &str, now: Instant) -> QuotaAdmission;
    /// Record an explicit provider rate limit for `group`.
    ///
    /// `retry_after` is the server-supplied delay when present; when `None`, the coordinator uses
    /// exponential fallback backoff. Never shortens an existing longer cooldown.
    fn record_rate_limit(&self, group: &str, now: Instant, retry_after: Option<Duration>);
    /// Finish a previously acquired lease. Must be called at most once per lease (and always for
    /// probe leases).
    fn finish(&self, lease: &QuotaLease, outcome: QuotaOutcome, now: Instant);
    /// Active cooling or probing groups at `now`, for observability (`Control::status`).
    fn status(&self, now: Instant) -> BTreeMap<String, QuotaStatus>;
    /// Earliest instant at which a cooling group becomes eligible to probe, if any.
    fn next_wake(&self, now: Instant) -> Option<Instant>;
    /// Persist any advisory cooldown state on shutdown (no-op by default).
    fn flush(&self, _now: Instant) {}
}

impl std::fmt::Debug for dyn QuotaCoordinator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("QuotaCoordinator")
    }
}

#[derive(Debug, Clone, Copy)]
enum GroupState {
    Open,
    Cooling { until: Instant },
    Probing { probe_epoch: u64 },
}

#[derive(Debug, Clone, Copy)]
struct GroupEntry {
    state: GroupState,
    epoch: u64,
    consecutive: u32,
}

impl Default for GroupEntry {
    fn default() -> Self {
        GroupEntry {
            state: GroupState::Open,
            epoch: 0,
            consecutive: 0,
        }
    }
}

/// In-process [`QuotaCoordinator`] with single-probe recovery, epoch fencing, and optional
/// advisory `<dir>/cooldowns.json` persistence across restarts.
pub struct LocalQuotaCoordinator {
    groups: Mutex<BTreeMap<String, GroupEntry>>,
    persist_path: Option<PathBuf>,
}

impl LocalQuotaCoordinator {
    /// An in-memory coordinator without disk persistence.
    pub fn new() -> Self {
        LocalQuotaCoordinator {
            groups: Mutex::new(BTreeMap::new()),
            persist_path: None,
        }
    }

    /// A coordinator backed by advisory `<dir>/cooldowns.json` persistence.
    ///
    /// Loads any still-valid deadlines from disk (clamped to the maximum cooldown bound); missing
    /// or unreadable files are ignored so advisory state can never block a restore.
    pub fn with_dir(dir: &Path, now: Instant) -> Self {
        let path = dir.join(COOLDOWNS_FILE);
        let loaded = load_cooldowns(&path, now, now_ms());
        LocalQuotaCoordinator {
            groups: Mutex::new(loaded),
            persist_path: Some(path),
        }
    }

    fn persist_snapshot(&self, snapshot: Vec<(String, u64, u32)>) {
        let Some(path) = &self.persist_path else {
            return;
        };
        let wall = now_ms();
        let mut groups = serde_json::Map::new();
        for (name, remaining_ms, consecutive) in snapshot {
            if remaining_ms > 0 {
                let until_wall_ms = wall.saturating_add(remaining_ms as i64);
                groups.insert(
                    name,
                    json!({"until_wall_ms": until_wall_ms, "consecutive": consecutive}),
                );
            }
        }
        if groups.is_empty() {
            let _ = std::fs::remove_file(path);
            return;
        }
        let body = json!({"groups": groups}).to_string();
        let temp = path.with_extension("tmp");
        if std::fs::write(&temp, body.as_bytes()).is_ok() {
            let _ = std::fs::rename(&temp, path);
        }
    }

    fn snapshot_for_disk(map: &BTreeMap<String, GroupEntry>, now: Instant) -> Vec<(String, u64, u32)> {
        map.iter()
            .filter_map(|(name, entry)| match entry.state {
                GroupState::Cooling { until } if until > now => Some((
                    name.clone(),
                    until.saturating_duration_since(now).as_millis() as u64,
                    entry.consecutive,
                )),
                _ => None,
            })
            .collect()
    }
}

impl Default for LocalQuotaCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

fn load_cooldowns(path: &Path, now: Instant, wall_now: i64) -> BTreeMap<String, GroupEntry> {
    let mut out = BTreeMap::new();
    let Ok(bytes) = std::fs::read(path) else {
        return out;
    };
    let Ok(doc) = serde_json::from_slice::<J>(&bytes) else {
        return out;
    };
    let Some(groups) = doc.get("groups").and_then(J::as_object) else {
        return out;
    };
    for (name, entry) in groups {
        let Some(until_wall_ms) = entry.get("until_wall_ms").and_then(J::as_i64) else {
            continue;
        };
        let remaining_ms = until_wall_ms.saturating_sub(wall_now);
        if remaining_ms <= 0 {
            continue;
        }
        let clamped = (remaining_ms as u64).min(MAX_COOLDOWN_MS);
        let consecutive = entry
            .get("consecutive")
            .and_then(J::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(1)
            .max(1);
        out.insert(
            name.clone(),
            GroupEntry {
                state: GroupState::Cooling {
                    until: now + Duration::from_millis(clamped),
                },
                epoch: 1,
                consecutive,
            },
        );
    }
    out
}

fn fallback_wait(consecutive: u32) -> Duration {
    let shift = consecutive.saturating_sub(1).min(9);
    let ms = FALLBACK_BASE_MS.saturating_mul(1u64 << shift).min(MAX_COOLDOWN_MS);
    Duration::from_millis(ms)
}

impl QuotaCoordinator for LocalQuotaCoordinator {
    fn try_acquire(&self, group: &str, now: Instant) -> QuotaAdmission {
        let mut map = lock(&self.groups);
        let Some(entry) = map.get_mut(group) else {
            return QuotaAdmission::Allow(QuotaLease {
                group: group.to_string(),
                epoch: 0,
                is_probe: false,
            });
        };
        match entry.state {
            GroupState::Open => QuotaAdmission::Allow(QuotaLease {
                group: group.to_string(),
                epoch: entry.epoch,
                is_probe: false,
            }),
            GroupState::Cooling { until } => {
                if now < until {
                    QuotaAdmission::Wait(until.saturating_duration_since(now))
                } else {
                    entry.state = GroupState::Probing {
                        probe_epoch: entry.epoch,
                    };
                    QuotaAdmission::Allow(QuotaLease {
                        group: group.to_string(),
                        epoch: entry.epoch,
                        is_probe: true,
                    })
                }
            }
            GroupState::Probing { .. } => QuotaAdmission::Wait(Duration::from_millis(50)),
        }
    }

    fn record_rate_limit(&self, group: &str, now: Instant, retry_after: Option<Duration>) {
        let snapshot = {
            let mut map = lock(&self.groups);
            let entry = map.entry(group.to_string()).or_default();
            entry.consecutive = entry.consecutive.saturating_add(1);
            entry.epoch = entry.epoch.wrapping_add(1);
            let wait = retry_after
                .map(|d| d.min(Duration::from_millis(MAX_COOLDOWN_MS)))
                .unwrap_or_else(|| fallback_wait(entry.consecutive));
            let candidate = now + wait;
            let until = match entry.state {
                GroupState::Cooling { until } => until.max(candidate),
                GroupState::Open | GroupState::Probing { .. } => candidate,
            };
            entry.state = GroupState::Cooling { until };
            Self::snapshot_for_disk(&map, now)
        };
        self.persist_snapshot(snapshot);
    }

    fn finish(&self, lease: &QuotaLease, outcome: QuotaOutcome, now: Instant) {
        let snapshot = {
            let mut map = lock(&self.groups);
            let Some(entry) = map.get_mut(&lease.group) else {
                return;
            };
            // Epoch fence: stale completions from before a newer 429 must never reopen or alter
            // the active cooldown.
            if lease.epoch != entry.epoch {
                return;
            }
            let mut changed_disk = false;
            match (entry.state, outcome) {
                (GroupState::Probing { probe_epoch }, QuotaOutcome::Recovered) if probe_epoch == lease.epoch => {
                    entry.state = GroupState::Open;
                    entry.consecutive = 0;
                    changed_disk = true;
                }
                (GroupState::Open, QuotaOutcome::Recovered) => {
                    entry.consecutive = 0;
                }
                (GroupState::Probing { probe_epoch }, QuotaOutcome::Inconclusive) if probe_epoch == lease.epoch => {
                    // Hand the single probe to the next queued call without opening the floodgates.
                    entry.state = GroupState::Cooling { until: now };
                }
                (_, QuotaOutcome::RateLimited) => {}
                _ => {}
            }
            changed_disk.then(|| Self::snapshot_for_disk(&map, now))
        };
        if let Some(snapshot) = snapshot {
            self.persist_snapshot(snapshot);
        }
    }

    fn status(&self, now: Instant) -> BTreeMap<String, QuotaStatus> {
        let map = lock(&self.groups);
        let mut out = BTreeMap::new();
        for (name, entry) in map.iter() {
            match entry.state {
                GroupState::Open => {}
                GroupState::Cooling { until } => {
                    out.insert(
                        name.clone(),
                        QuotaStatus {
                            state: "cooling".into(),
                            remaining_ms: until.saturating_duration_since(now).as_millis() as u64,
                            consecutive: entry.consecutive,
                            epoch: entry.epoch,
                        },
                    );
                }
                GroupState::Probing { .. } => {
                    out.insert(
                        name.clone(),
                        QuotaStatus {
                            state: "probing".into(),
                            remaining_ms: 0,
                            consecutive: entry.consecutive,
                            epoch: entry.epoch,
                        },
                    );
                }
            }
        }
        out
    }

    fn next_wake(&self, now: Instant) -> Option<Instant> {
        let map = lock(&self.groups);
        map.values()
            .filter_map(|entry| match entry.state {
                GroupState::Cooling { until } => Some(until.max(now)),
                _ => None,
            })
            .min()
    }

    fn flush(&self, now: Instant) {
        let snapshot = {
            let map = lock(&self.groups);
            Self::snapshot_for_disk(&map, now)
        };
        self.persist_snapshot(snapshot);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_probe_recovery_and_epoch_fencing() {
        let coord = LocalQuotaCoordinator::new();
        let t0 = Instant::now();

        let QuotaAdmission::Allow(old_lease) = coord.try_acquire("or", t0) else {
            panic!("initial group must be open");
        };
        assert!(!old_lease.is_probe);

        coord.record_rate_limit("or", t0, Some(Duration::from_secs(2)));
        assert!(matches!(
            coord.try_acquire("or", t0 + Duration::from_millis(500)),
            QuotaAdmission::Wait(_)
        ));

        // Stale completion from before the 429 must NOT clear the cooldown.
        coord.finish(&old_lease, QuotaOutcome::Recovered, t0 + Duration::from_millis(500));
        assert!(matches!(
            coord.try_acquire("or", t0 + Duration::from_millis(600)),
            QuotaAdmission::Wait(_)
        ));

        // After 2s, exactly one probe is admitted; a second caller must wait.
        let t2 = t0 + Duration::from_secs(2);
        let QuotaAdmission::Allow(probe1) = coord.try_acquire("or", t2) else {
            panic!("first caller after cooldown must become probe");
        };
        assert!(probe1.is_probe);
        assert!(matches!(coord.try_acquire("or", t2), QuotaAdmission::Wait(_)));

        // An inconclusive probe hands the probe to the next caller without reopening the group.
        coord.finish(&probe1, QuotaOutcome::Inconclusive, t2);
        let QuotaAdmission::Allow(probe2) = coord.try_acquire("or", t2) else {
            panic!("next caller after inconclusive probe must become probe");
        };
        assert!(probe2.is_probe);
        assert!(matches!(coord.try_acquire("or", t2), QuotaAdmission::Wait(_)));

        // A real non-429 response head recovers the group so concurrent calls proceed.
        coord.finish(&probe2, QuotaOutcome::Recovered, t2);
        let QuotaAdmission::Allow(open1) = coord.try_acquire("or", t2) else {
            panic!("group should be open after probe recovery");
        };
        let QuotaAdmission::Allow(open2) = coord.try_acquire("or", t2) else {
            panic!("concurrent calls should proceed once open");
        };
        assert!(!open1.is_probe && !open2.is_probe);
    }

    #[test]
    fn shorter_retry_after_never_shortens_longer_cooldown_and_fallback_backs_off() {
        let coord = LocalQuotaCoordinator::new();
        let t0 = Instant::now();

        coord.record_rate_limit("or", t0, Some(Duration::from_secs(10)));
        // A concurrent 429 with a shorter Retry-After must not shorten the 10s deadline.
        coord.record_rate_limit("or", t0 + Duration::from_secs(1), Some(Duration::from_secs(2)));
        match coord.try_acquire("or", t0 + Duration::from_secs(5)) {
            QuotaAdmission::Wait(rem) => assert!(rem >= Duration::from_secs(4), "got {rem:?}"),
            QuotaAdmission::Allow(_) => panic!("cooldown was shortened"),
        }

        // Without Retry-After, exponential fallback grows across consecutive 429s.
        let coord2 = LocalQuotaCoordinator::new();
        coord2.record_rate_limit("g", t0, None);
        assert_eq!(coord2.status(t0)["g"].remaining_ms, 1_000);
        coord2.record_rate_limit("g", t0, None);
        assert_eq!(coord2.status(t0)["g"].remaining_ms, 2_000);
        coord2.record_rate_limit("g", t0, None);
        assert_eq!(coord2.status(t0)["g"].remaining_ms, 4_000);
    }

    #[test]
    fn advisory_cooldowns_persist_and_reload_clamped() {
        let dir = std::env::temp_dir().join(format!("aff-quota-persist-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let t0 = Instant::now();
        let coord = LocalQuotaCoordinator::with_dir(&dir, t0);
        coord.record_rate_limit("openrouter", t0, Some(Duration::from_secs(30)));
        assert!(dir.join(COOLDOWNS_FILE).exists());

        let reloaded = LocalQuotaCoordinator::with_dir(&dir, Instant::now());
        let st = reloaded.status(Instant::now());
        assert_eq!(st["openrouter"].state, "cooling");
        assert!(st["openrouter"].remaining_ms > 20_000);
        assert!(st["openrouter"].remaining_ms <= 30_000);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
