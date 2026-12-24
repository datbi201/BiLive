//! Circuit breaker / cooldown state tracking for providers and Google sub-endpoints.

use crate::diag_log;
use crate::http::{FailureKind, ServiceError};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const MIN_COOLDOWN: Duration = Duration::from_secs(5);
const MAX_COOLDOWN: Duration = Duration::from_secs(600);
const BASE_TRANSIENT_COOLDOWN_SECS: u64 = 15;
const MAX_TRANSIENT_COOLDOWN_SECS: u64 = 60;
const AUTH_COOLDOWN_SECS: u64 = 300;
const QUOTA_COOLDOWN_SECS: u64 = 180;

#[derive(Debug, Clone)]
struct HealthEntry {
    cooldown_until: Option<Instant>,
    last_reason: String,
    last_status: Option<u16>,
    consecutive_failures: u32,
}

/// Snapshot of a provider or endpoint's cooldown status for UI rendering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub remaining_secs: u64,
    pub last_reason: String,
    pub last_status: Option<u16>,
    pub consecutive_failures: u32,
}

/// Thread-safe health registry shared between translation, rewrite, and UI status views.
#[derive(Default)]
pub struct ProviderHealth {
    entries: Mutex<HashMap<String, HealthEntry>>,
}

impl ProviderHealth {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns remaining cooldown duration if `key` is currently cooling down.
    pub fn remaining_cooldown(&self, key: &str) -> Option<Duration> {
        let now = Instant::now();
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(key)?;
        let until = entry.cooldown_until?;
        if until > now {
            Some(until - now)
        } else {
            None
        }
    }

    /// Returns `true` when `key` is not in an active cooldown window.
    pub fn is_available(&self, key: &str) -> bool {
        self.remaining_cooldown(key).is_none()
    }

    /// Returns a snapshot for display in Settings or diagnostics.
    pub fn snapshot(&self, key: &str) -> Option<HealthSnapshot> {
        let now = Instant::now();
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(key)?;
        let remaining_secs = entry
            .cooldown_until
            .filter(|&u| u > now)
            .map(|u| (u - now).as_secs().max(1))
            .unwrap_or(0);
        Some(HealthSnapshot {
            remaining_secs,
            last_reason: entry.last_reason.clone(),
            last_status: entry.last_status,
            consecutive_failures: entry.consecutive_failures,
        })
    }

    /// Marks `key` healthy, clearing any active cooldown and failure streak.
    pub fn record_success(&self, key: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(key);
    }

    /// Records a failure and places `key` into cooldown based on error kind and `Retry-After`.
    pub fn record_failure(&self, key: &str, err: &ServiceError, base_429_secs: u64) -> Duration {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(key.to_string()).or_insert_with(|| HealthEntry {
            cooldown_until: None,
            last_reason: String::new(),
            last_status: None,
            consecutive_failures: 0,
        });
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.last_reason = err.short_reason();
        entry.last_status = err.status;

        let base_429 = base_429_secs.clamp(10, 600);
        let duration = match err.kind {
            FailureKind::RateLimited => err
                .retry_after
                .unwrap_or_else(|| Duration::from_secs(base_429))
                .clamp(MIN_COOLDOWN, MAX_COOLDOWN),
            FailureKind::QuotaExceeded => {
                Duration::from_secs(base_429.max(QUOTA_COOLDOWN_SECS)).clamp(MIN_COOLDOWN, MAX_COOLDOWN)
            }
            FailureKind::AuthOrForbidden => {
                let secs = if err.status == Some(401) {
                    AUTH_COOLDOWN_SECS
                } else {
                    base_429.max(120)
                };
                Duration::from_secs(secs).clamp(MIN_COOLDOWN, MAX_COOLDOWN)
            }
            FailureKind::ServerError | FailureKind::Timeout | FailureKind::Network => {
                let mult = 1u64 << (entry.consecutive_failures.saturating_sub(1).min(2));
                let secs = (BASE_TRANSIENT_COOLDOWN_SECS * mult).min(MAX_TRANSIENT_COOLDOWN_SECS);
                Duration::from_secs(secs)
            }
            FailureKind::InvalidResponse => Duration::from_secs(BASE_TRANSIENT_COOLDOWN_SECS),
            FailureKind::MissingCredentials => Duration::from_secs(AUTH_COOLDOWN_SECS),
            FailureKind::BadRequest => Duration::ZERO,
        };

        if duration > Duration::ZERO {
            entry.cooldown_until = Some(Instant::now() + duration);
            diag_log::record_event(
                "COOLDOWN",
                &format!(
                    "key={key} reason={} secs={} streak={}",
                    entry.last_reason,
                    duration.as_secs(),
                    entry.consecutive_failures
                ),
            );
        }
        duration
    }

    /// Clears cooldown for a single key (e.g. after user updates an API key).
    pub fn reset_key(&self, key: &str) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(key);
    }

    /// Clears cooldowns for all providers and sub-endpoints.
    pub fn reset_all(&self) {
        let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        guard.clear();
        diag_log::record_event("COOLDOWN", "reset_all");
    }

    /// Orders candidate keys so healthy keys run first (preserving priority order),
    /// followed by cooling-down keys sorted by earliest expiry to avoid deadlocks.
    pub fn order_candidates(&self, candidates: &[String]) -> Vec<(String, bool)> {
        let now = Instant::now();
        let guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        let mut ready = Vec::new();
        let mut cooling: Vec<(Instant, String)> = Vec::new();
        for key in candidates {
            match guard.get(key).and_then(|e| e.cooldown_until) {
                Some(until) if until > now => cooling.push((until, key.clone())),
                _ => ready.push((key.clone(), false)),
            }
        }
        cooling.sort_by_key(|(until, _)| *until);
        for (_, key) in cooling {
            ready.push((key, true));
        }
        ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::StatusCode;

    #[test]
    fn cools_down_on_429_respects_retry_after_and_clears_on_success() {
        let health = ProviderHealth::new();
        let err = ServiceError::new(FailureKind::RateLimited, "gemini", "429")
            .with_status(StatusCode::TOO_MANY_REQUESTS)
            .with_retry_after(Some(Duration::from_secs(25)));
        let cd = health.record_failure("gemini", &err, 60);
        assert_eq!(cd, Duration::from_secs(25));
        assert!(!health.is_available("gemini"));
        let snap = health.snapshot("gemini").unwrap();
        assert!(snap.remaining_secs >= 20 && snap.remaining_secs <= 25);
        assert_eq!(snap.last_status, Some(429));

        health.record_success("gemini");
        assert!(health.is_available("gemini"));
        assert!(health.snapshot("gemini").is_none());
    }

    #[test]
    fn orders_ready_candidates_first_and_soonest_expiring_when_all_cooling() {
        let health = ProviderHealth::new();
        let err_short = ServiceError::new(FailureKind::RateLimited, "b", "429")
            .with_status(StatusCode::TOO_MANY_REQUESTS)
            .with_retry_after(Some(Duration::from_secs(10)));
        let err_long = ServiceError::new(FailureKind::RateLimited, "a", "429")
            .with_status(StatusCode::TOO_MANY_REQUESTS)
            .with_retry_after(Some(Duration::from_secs(120)));
        health.record_failure("a", &err_long, 60);
        health.record_failure("b", &err_short, 60);

        let ordered = health.order_candidates(&["a".into(), "b".into(), "c".into()]);
        assert_eq!(ordered[0], ("c".into(), false));
        assert_eq!(ordered[1], ("b".into(), true));
        assert_eq!(ordered[2], ("a".into(), true));
    }

    #[test]
    fn transient_backoff_scales_and_caps() {
        let health = ProviderHealth::new();
        let err = ServiceError::new(FailureKind::Timeout, "ms", "timeout");
        assert_eq!(health.record_failure("ms", &err, 60), Duration::from_secs(15));
        assert_eq!(health.record_failure("ms", &err, 60), Duration::from_secs(30));
        assert_eq!(health.record_failure("ms", &err, 60), Duration::from_secs(60));
        assert_eq!(health.record_failure("ms", &err, 60), Duration::from_secs(60));
    }
}
