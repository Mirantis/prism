//! When an event task checks next, and when its failed checks pause it.

use chrono::{DateTime, Duration, Utc};

/// The wait after a check that found something new, and the shortest fixed interval.
pub const SHORTEST_WAIT_MINUTES: i64 = 5;
/// The longest wait the doubling reaches.
const LONGEST_WAIT_MINUTES: i64 = 60;
/// The longest fixed interval: a week.
pub(crate) const LONGEST_INTERVAL_MINUTES: i64 = 7 * 24 * 60;
/// Failed checks in a row that pause the task.
const MAX_FAILED_CHECKS: i64 = 5;
/// How long checks may keep failing before the task pauses.
const MAX_FAILING_HOURS: i64 = 24;

/// Minutes until the next check. A fixed interval always applies. Otherwise the wait
/// starts at five minutes, doubles after each check that found nothing new (a failed
/// one included) up to an hour, and starts over when one finds something.
pub fn next_wait_minutes(fixed: Option<i64>, previous: Option<i64>, found_new: bool) -> i64 {
    if let Some(fixed) = fixed {
        return fixed;
    }
    match previous {
        Some(previous) if !found_new => {
            (previous * 2).clamp(SHORTEST_WAIT_MINUTES, LONGEST_WAIT_MINUTES)
        }
        _ => SHORTEST_WAIT_MINUTES,
    }
}

/// Whether the failed checks so far pause the task: five in a row, or a day of them.
pub fn pauses(failed_checks: i64, failing_since: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    failed_checks >= MAX_FAILED_CHECKS || now - failing_since >= Duration::hours(MAX_FAILING_HOURS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles_while_nothing_is_new_and_starts_over_on_a_new_item() {
        let mut wait = None;
        let waits: Vec<i64> = (0..6)
            .map(|_| {
                let next = next_wait_minutes(None, wait, false);
                wait = Some(next);
                next
            })
            .collect();
        assert_eq!(waits, vec![5, 10, 20, 40, 60, 60]);
        assert_eq!(next_wait_minutes(None, Some(60), true), 5);
    }

    #[test]
    fn a_fixed_interval_always_applies() {
        assert_eq!(next_wait_minutes(Some(15), Some(40), false), 15);
        assert_eq!(next_wait_minutes(Some(15), None, true), 15);
    }

    #[test]
    fn pauses_after_five_failures_or_a_day_of_them() {
        let now = Utc::now();
        assert!(!pauses(4, now - Duration::hours(23), now));
        assert!(pauses(5, now, now));
        assert!(pauses(2, now - Duration::hours(24), now));
    }
}
