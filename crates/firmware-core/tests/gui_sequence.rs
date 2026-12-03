//! Reproduces the sequences the desktop GUI actually generates.
//!
//! These are integration tests rather than unit tests because the bug they
//! pin is a *timing* interaction between the GUI's heartbeat and the test
//! window, which the per-method unit tests in `session` cannot express.

use firmware_core::session::SessionPolicy;

/// The GUI sends `SetConfig` then `StartTest` on one button click, and
/// heartbeats `GetStatus` every 1500 ms while connected.
fn click_test_jiggle(policy: &mut SessionPolicy, now_ms: u32) {
    policy.tick(now_ms);
    policy.on_host_contact(now_ms);
    policy.on_test(now_ms, 10);
}

#[test]
fn test_window_ends_while_the_gui_keeps_heartbeating() {
    let mut policy = SessionPolicy::new(0);
    let connected_at = 2_000;
    policy.tick(connected_at);
    policy.on_host_contact(connected_at);

    let started = 3_000;
    click_test_jiggle(&mut policy, started);
    assert!(policy.should_jiggle(started + 1), "test must start moving");

    let mut last_jiggled = true;
    for beat in (started..=started + 20_000).step_by(1_500) {
        policy.tick(beat);
        policy.on_host_contact(beat);
        last_jiggled = policy.should_jiggle(beat);
    }

    assert!(
        !policy.is_testing(started + 10_001),
        "the 10 s window must be over"
    );
    assert!(
        !last_jiggled,
        "movement must stop after the window, even though the GUI is still connected"
    );
}

#[test]
fn status_reports_not_testing_after_the_window() {
    let mut policy = SessionPolicy::new(0);
    policy.tick(2_000);
    policy.on_host_contact(2_000);
    click_test_jiggle(&mut policy, 3_000);

    let after = 3_000 + 10_001;
    policy.tick(after);
    policy.on_host_contact(after);
    assert!(!policy.is_testing(after));
    assert!(
        policy.is_paused(after),
        "still connected, so paused for config"
    );
}

#[test]
fn a_second_click_restarts_the_window() {
    let mut policy = SessionPolicy::new(0);
    policy.tick(2_000);
    policy.on_host_contact(2_000);
    click_test_jiggle(&mut policy, 3_000);
    assert!(!policy.is_testing(3_000 + 10_001));

    click_test_jiggle(&mut policy, 30_000);
    assert!(policy.is_testing(30_001));
    assert!(!policy.is_testing(30_000 + 10_001));
}
