//! Limits on starting a sign-in or sign-up, so nobody can test emails or fill the
//! session table as fast as they like.
//!
//! Each start counts against its email (at most [`PER_EMAIL`] in [`EMAIL_WINDOW`]) and
//! against everyone (at most [`OVERALL`] in [`OVERALL_WINDOW`]). Limits key on the email
//! and a global count, not on addresses: behind the Cloudflare Tunnel the client's IP is
//! only in a header, which can be faked on the LAN. Kept in memory: a restart clears them.
//!
//! The email window is short on purpose. Anyone can use up a person's attempts by
//! trying their email, which would keep that person out until the window passes.

use crate::shared::Field;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::shared::AppError;

pub const PER_EMAIL: usize = 10;
pub const EMAIL_WINDOW: Duration = Duration::from_secs(15 * 60);
pub const OVERALL: usize = 60;
pub const OVERALL_WINDOW: Duration = Duration::from_secs(60);

pub const TOO_MANY: &str = "Too many attempts, try again in a few minutes.";

/// Recent starts. Cheap to clone; one per server, in the Leptos context.
#[derive(Clone, Default)]
pub struct Attempts {
    inner: Arc<Mutex<Recent>>,
}

#[derive(Default)]
struct Recent {
    by_email: HashMap<String, VecDeque<Instant>>,
    overall: VecDeque<Instant>,
}

/// Drop the times in `times` that are `window` or more before `now`.
fn forget_old(times: &mut VecDeque<Instant>, now: Instant, window: Duration) {
    while times
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= window)
    {
        times.pop_front();
    }
}

impl Attempts {
    /// Count a start for `email` at `now`, or refuse it with [`TOO_MANY`] as an error on
    /// the email field. A refused start doesn't count. Emails differing only in case
    /// or surrounding spaces count as one.
    pub fn try_start(&self, email: &str, now: Instant) -> Result<(), AppError> {
        let key = email.trim().to_lowercase();
        let mut recent = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let recent = &mut *recent;

        forget_old(&mut recent.overall, now, OVERALL_WINDOW);
        // Forget emails with nothing recent, so the map stays small.
        recent.by_email.retain(|_, times| {
            forget_old(times, now, EMAIL_WINDOW);
            !times.is_empty()
        });

        let for_email = recent.by_email.get(&key).map_or(0, VecDeque::len);
        if for_email >= PER_EMAIL || recent.overall.len() >= OVERALL {
            return Err(AppError::validation(Field::Email, TOO_MANY));
        }
        recent.overall.push_back(now);
        recent.by_email.entry(key).or_default().push_back(now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(result: Result<(), AppError>) -> bool {
        result.is_err_and(|e| e.for_field(Field::Email).as_deref() == Some(TOO_MANY))
    }

    #[test]
    fn each_email_gets_a_few_tries_per_window() {
        let attempts = Attempts::default();
        let start = Instant::now();
        // Spread out, so only the per-email limit applies.
        let at = |i: u32| start + OVERALL_WINDOW * i;
        for i in 0..PER_EMAIL as u32 {
            assert!(
                attempts.try_start("ann@example.com", at(i)).is_ok(),
                "try {i}"
            );
        }
        let next = at(PER_EMAIL as u32);
        assert!(refused(attempts.try_start("ann@example.com", next)));
        assert!(
            refused(attempts.try_start("  ANN@Example.com ", next)),
            "same email"
        );
        assert!(
            attempts.try_start("bob@example.com", next).is_ok(),
            "others unaffected"
        );
        // Once the first try is a window old, one more is allowed.
        assert!(
            attempts
                .try_start("ann@example.com", start + EMAIL_WINDOW)
                .is_ok()
        );
        assert!(refused(
            attempts.try_start("ann@example.com", start + EMAIL_WINDOW)
        ));
    }

    #[test]
    fn everyone_together_gets_a_limited_rate() {
        let attempts = Attempts::default();
        let now = Instant::now();
        for i in 0..OVERALL {
            let email = format!("person{i}@example.com");
            assert!(attempts.try_start(&email, now).is_ok(), "try {i}");
        }
        assert!(refused(attempts.try_start("new@example.com", now)));
        assert!(
            attempts
                .try_start("new@example.com", now + OVERALL_WINDOW)
                .is_ok()
        );
    }

    #[test]
    fn refused_tries_do_not_count() {
        let attempts = Attempts::default();
        let start = Instant::now();
        for i in 0..PER_EMAIL as u32 {
            attempts
                .try_start("ann@example.com", start + Duration::from_secs(i.into()))
                .unwrap();
        }
        for _ in 0..50 {
            assert!(refused(
                attempts.try_start("ann@example.com", start + Duration::from_secs(60))
            ));
        }
        // Only the ten allowed tries count: the window runs from them, not from the refusals.
        assert!(
            attempts
                .try_start(
                    "ann@example.com",
                    start + EMAIL_WINDOW + Duration::from_secs(1)
                )
                .is_ok()
        );
    }

    #[test]
    fn old_emails_are_forgotten() {
        let attempts = Attempts::default();
        let start = Instant::now();
        for i in 0..20 {
            attempts
                .try_start(&format!("p{i}@example.com"), start)
                .unwrap();
        }
        attempts
            .try_start("late@example.com", start + EMAIL_WINDOW)
            .unwrap();
        let kept = attempts.inner.lock().unwrap().by_email.len();
        assert_eq!(kept, 1);
    }
}
