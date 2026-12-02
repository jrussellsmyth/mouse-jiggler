#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]
#![cfg_attr(target_arch = "arm", allow(unused_imports))]

#[cfg(not(target_arch = "arm"))]
fn main() {
    let mut engine = firmware_core::JigglerEngine::new(common::JiggleConfig::default());
    engine.on_jiggle_start(0);
    let _ = engine.update(1000, false);
    let _ = engine.config();
    let _ = engine.total_jiggles();
    engine.set_config(common::JiggleConfig::default());
}

#[cfg(target_arch = "arm")]
use embassy_executor::Spawner;
#[cfg(target_arch = "arm")]
use panic_halt as _;

#[cfg(target_arch = "arm")]
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // Wave 2 implements the RP2040 USB wiring here.
    let _peripherals = embassy_rp::init(Default::default());
}
