//! Boot grace, host-contact timeout and test-window policy.
//!
//! This is the state machine that used to be inlined in the board `main` loop.
//! It is split so the time-driven transitions are explicit and the queries are
//! pure, which is what makes it testable without hardware:
//!
//! * [`SessionPolicy::tick`] applies transitions (only the host timeout).
//! * [`SessionPolicy::should_jiggle`] and friends are pure reads of the state
//!   as of the last `tick`.
//!
//! All period comparisons use `wrapping_sub`, so the `u32` millisecond counter
//! rolling over cannot flip a decision.

/// Jiggling is paused this long after boot so the host can connect.
pub const BOOT_GRACE_PERIOD_MS: u32 = 15_000;
/// No host contact for this long resumes auto-jiggling.
pub const HOST_TIMEOUT_MS: u32 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionPolicy {
    boot_ms: u32,
    host_connected: bool,
    last_contact_ms: u32,
    /// `(started_ms, duration_ms)` when a test window is active.
    testing: Option<(u32, u32)>,
}

impl SessionPolicy {
    pub fn new(boot_ms: u32) -> Self {
        Self {
            boot_ms,
            host_connected: false,
            last_contact_ms: boot_ms,
            testing: None,
        }
    }

    /// A command arrived from the host: it is present and paused.
    pub fn on_host_contact(&mut self, now_ms: u32) {
        self.host_connected = true;
        self.last_contact_ms = now_ms;
    }

    /// An explicit `PAUSE`: the host is present even if it then goes quiet.
    pub fn on_pause(&mut self, now_ms: u32) {
        self.host_connected = true;
        self.last_contact_ms = now_ms;
    }

    /// An explicit `RESUME`: drop both the host hold and any test window.
    pub fn on_resume(&mut self, _now_ms: u32) {
        self.host_connected = false;
        self.testing = None;
    }

    /// Open a test window for `duration_secs`, saturating the millisecond
    /// duration at `u32::MAX`.
    pub fn on_test(&mut self, now_ms: u32, duration_secs: u32) {
        let duration_ms = duration_secs.saturating_mul(1000);
        self.testing = (duration_ms > 0).then_some((now_ms, duration_ms));
    }

    /// Apply time-driven transitions. Call once per loop iteration, before the
    /// queries below.
    pub fn tick(&mut self, now_ms: u32) {
        if self.host_connected && now_ms.wrapping_sub(self.last_contact_ms) > HOST_TIMEOUT_MS {
            self.host_connected = false;
        }
        if let Some((started_ms, duration_ms)) = self.testing {
            if now_ms.wrapping_sub(started_ms) >= duration_ms {
                self.testing = None;
            }
        }
    }

    fn in_boot_grace(&self, now_ms: u32) -> bool {
        now_ms.wrapping_sub(self.boot_ms) < BOOT_GRACE_PERIOD_MS
    }

    /// True while a test window is open.
    pub fn is_testing(&self, now_ms: u32) -> bool {
        matches!(
            self.testing,
            Some((started_ms, duration_ms)) if now_ms.wrapping_sub(started_ms) < duration_ms
        )
    }

    /// True when the status response should report `paused`.
    pub fn is_paused(&self, now_ms: u32) -> bool {
        (self.host_connected || self.in_boot_grace(now_ms)) && !self.is_testing(now_ms)
    }

    /// True when the engine should be driven this tick.
    pub fn should_jiggle(&self, now_ms: u32) -> bool {
        (!self.host_connected && !self.in_boot_grace(now_ms)) || self.is_testing(now_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_grace_blocks_jiggling_then_expires() {
        let p = SessionPolicy::new(1000);
        assert!(p.is_paused(1000), "grace starts paused");
        assert!(!p.should_jiggle(1000));

        assert!(p.is_paused(1000 + BOOT_GRACE_PERIOD_MS - 1));
        assert!(!p.is_paused(1000 + BOOT_GRACE_PERIOD_MS));
        assert!(p.should_jiggle(1000 + BOOT_GRACE_PERIOD_MS));
    }

    #[test]
    fn host_contact_pauses_and_timeout_resumes() {
        let mut p = SessionPolicy::new(0);
        let after_grace = BOOT_GRACE_PERIOD_MS + 1;
        assert!(p.should_jiggle(after_grace));

        p.on_host_contact(after_grace);
        assert!(p.is_paused(after_grace));
        assert!(!p.should_jiggle(after_grace));

        // The timeout is a transition, not a read: without `tick` the state is
        // unchanged even long past the limit.
        let late = after_grace + HOST_TIMEOUT_MS + 10_000;
        assert!(!p.should_jiggle(late), "stale state until tick runs");

        p.tick(after_grace + HOST_TIMEOUT_MS + 1);
        assert!(p.should_jiggle(after_grace + HOST_TIMEOUT_MS + 1));
    }

    #[test]
    fn tick_inside_the_window_keeps_the_host_connected() {
        let mut p = SessionPolicy::new(0);
        p.on_pause(100_000);
        p.tick(100_000 + HOST_TIMEOUT_MS); // exactly at the limit, not past it
        assert!(p.is_paused(100_000 + HOST_TIMEOUT_MS));
    }

    #[test]
    fn test_window_runs_even_when_paused() {
        let mut p = SessionPolicy::new(0);
        let t = BOOT_GRACE_PERIOD_MS + 1;
        p.on_host_contact(t);
        p.on_test(t, 10);

        assert!(p.is_testing(t + 1));
        assert!(!p.is_paused(t + 1), "testing overrides the pause report");
        assert!(p.should_jiggle(t + 1));

        // The 5 s host timeout fires before the 10 s test window closes; the
        // test must keep running.
        p.tick(t + HOST_TIMEOUT_MS + 1);
        assert!(p.should_jiggle(t + HOST_TIMEOUT_MS + 1));
    }

    #[test]
    fn test_window_ends() {
        let mut p = SessionPolicy::new(0);
        let t = BOOT_GRACE_PERIOD_MS + 1;
        p.on_test(t, 2);
        assert!(p.should_jiggle(t));
        assert!(!p.is_testing(t + 2000));
    }

    #[test]
    fn resume_drops_the_hold_and_any_test() {
        let mut p = SessionPolicy::new(0);
        let t = BOOT_GRACE_PERIOD_MS + 1;
        p.on_host_contact(t);
        p.on_test(t, 60);
        p.on_resume(t);
        assert!(p.should_jiggle(t));
        assert!(!p.is_paused(t));
        assert!(!p.is_testing(t + 1));
    }

    #[test]
    fn decisions_survive_a_counter_wrap() {
        // Boot just below the wrap; every comparison must still be relative.
        let boot = u32::MAX - 1000;
        let p = SessionPolicy::new(boot);
        let past_grace = boot.wrapping_add(BOOT_GRACE_PERIOD_MS);
        assert!(p.is_paused(boot));
        assert!(!p.is_paused(past_grace));
        assert!(p.should_jiggle(past_grace));

        let mut p2 = SessionPolicy::new(boot);
        p2.on_host_contact(past_grace);
        assert!(p2.is_paused(past_grace));
        p2.tick(past_grace.wrapping_add(HOST_TIMEOUT_MS + 1));
        assert!(p2.should_jiggle(past_grace.wrapping_add(HOST_TIMEOUT_MS + 1)));
    }

    #[test]
    fn on_test_saturates_instead_of_overflowing() {
        let mut p = SessionPolicy::new(0);
        p.on_test(1000, u32::MAX);
        assert!(p.is_testing(1000));
    }

    #[test]
    fn on_test_expires_cleanly_across_u32_rollover() {
        let mut p = SessionPolicy::new(0);
        let start = u32::MAX - 1000;
        p.on_test(start, 5);
        assert!(p.is_testing(start));
        assert!(p.is_testing(start.wrapping_add(4999)));

        let expired = start.wrapping_add(5000);
        assert!(!p.is_testing(expired));
        p.tick(expired);
        assert!(!p.is_testing(expired));
    }
}
