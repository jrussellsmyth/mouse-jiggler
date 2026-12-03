//! Simulates the board's engine loop together with the GUI's traffic, so the
//! interaction is exercised the way the hardware runs it.

use common::{Command, JiggleConfig};
use firmware_core::session::SessionPolicy;
use firmware_core::{JiggleAction, JigglerEngine};

/// Mirrors `engine_task` in the board crates.
struct Device {
    session: SessionPolicy,
    engine: JigglerEngine,
    was_jiggling: bool,
}

impl Device {
    fn new(boot_ms: u32) -> Self {
        Self {
            session: SessionPolicy::new(boot_ms),
            engine: JigglerEngine::new(JiggleConfig::default()),
            was_jiggling: false,
        }
    }

    /// One loop iteration: drain commands, then decide and maybe emit.
    fn step(&mut self, now_ms: u32, commands: &[Command]) -> Vec<JiggleAction> {
        self.session.tick(now_ms);
        for command in commands {
            self.session.on_host_contact(now_ms);
            match command {
                Command::StartTest { duration_secs } => {
                    self.session.on_test(now_ms, *duration_secs);
                    self.engine.on_jiggle_start(now_ms);
                }
                Command::SetConfig(cfg) => self.engine.set_config(*cfg),
                Command::Pause => self.session.on_pause(now_ms),
                Command::Resume => self.session.on_resume(now_ms),
                _ => {}
            }
        }

        let should_jiggle = self.session.should_jiggle(now_ms);
        if should_jiggle && !self.was_jiggling {
            self.engine.on_jiggle_start(now_ms);
        }
        self.was_jiggling = should_jiggle;

        let mut emitted = Vec::new();
        if should_jiggle {
            let testing = self.session.is_testing(now_ms);
            if let Some(action) = self.engine.update(now_ms, testing) {
                emitted.push(action);
            }
        }
        emitted
    }
}

/// The GUI sends `SetConfig` then `StartTest` on one click.
fn gui_test_click(engine: &JiggleConfig) -> [Command; 2] {
    [
        Command::SetConfig(*engine),
        Command::StartTest { duration_secs: 10 },
    ]
}

#[test]
fn test_jiggle_stops_after_the_window_while_the_gui_heartbeats() {
    let mut device = Device::new(0);
    let mut movement_windows: Vec<u32> = Vec::new();
    let mut last_move_at: Option<u32> = None;

    // 200 ms loop, as on the board (20 ms ticker, but 200 keeps the test quick).
    let start = 2_000u32;
    let mut now = start;
    while now < start + 30_000 {
        let mut commands: Vec<Command> = Vec::new();
        if now == start {
            commands.extend(gui_test_click(device.engine.config()));
        }
        // GUI heartbeat every 1500 ms.
        if (now - start).is_multiple_of(1_500) {
            commands.push(Command::GetStatus);
        }

        if !device.step(now, &commands).is_empty() {
            last_move_at = Some(now);
            movement_windows.push(now);
        }
        now += 200;
    }

    let last = last_move_at.expect("the test should have produced movement");
    assert!(
        last <= start + 10_500,
        "movement continued until {last}, long past the 10 s window that started at {start}"
    );
}
