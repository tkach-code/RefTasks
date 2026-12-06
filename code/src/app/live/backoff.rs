//! When to try the socket again, and when to ask whether the room still exists.
//! Pure, so it is tested on the server too.

// Only the browser's transport calls these.
#![cfg_attr(not(feature = "hydrate"), allow(dead_code))]

use std::time::Duration;

/// Reconnect delays grow from this, doubling, up to the maximum.
const RETRY_FIRST_MS: u64 = 500;
const RETRY_MAX_MS: u64 = 10_000;
/// After this many failed attempts in a row, ask whether the artifact still exists.
const CHECK_AFTER_FAILURES: u32 = 3;

/// How long to wait after `failures` failed attempts in a row (the first is 1).
pub fn retry_delay(failures: u32) -> Duration {
    let exponent = failures.saturating_sub(1).min(5);
    Duration::from_millis((RETRY_FIRST_MS << exponent).min(RETRY_MAX_MS))
}

/// Whether to ask the server if the room is gone, after `failures` failures in a row.
pub fn check_now(failures: u32) -> bool {
    failures > 0 && failures.is_multiple_of(CHECK_AFTER_FAILURES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_double_up_to_ten_seconds() {
        let ms: Vec<u128> = (1..=8).map(|f| retry_delay(f).as_millis()).collect();
        assert_eq!(
            ms,
            [500, 1_000, 2_000, 4_000, 8_000, 10_000, 10_000, 10_000]
        );
        assert_eq!(
            retry_delay(0).as_millis(),
            500,
            "no failure yet: the shortest"
        );
        assert_eq!(retry_delay(u32::MAX).as_millis(), 10_000);
    }

    #[test]
    fn the_room_is_checked_every_third_failure() {
        let checked: Vec<u32> = (0..=9).filter(|&f| check_now(f)).collect();
        assert_eq!(checked, [3, 6, 9]);
    }
}
