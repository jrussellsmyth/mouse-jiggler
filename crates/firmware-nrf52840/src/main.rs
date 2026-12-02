#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]

#[cfg(not(target_arch = "arm"))]
fn main() {
    let mut engine = firmware_core::JigglerEngine::new(common::JiggleConfig::default());
    engine.on_jiggle_start(0);
    let _ = engine.update(1000, false);
}

#[cfg(target_arch = "arm")]
use embassy_executor::Spawner;
#[cfg(target_arch = "arm")]
use panic_halt as _;

#[cfg(target_arch = "arm")]
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // Wave 3 implements the nice!nano USB wiring here.
    let _peripherals = embassy_nrf::init(Default::default());
}
