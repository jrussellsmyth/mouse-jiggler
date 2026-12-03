//! Hardware diagnostic: does the application run, and does the 32 MHz crystal
//! start?
//!
//! The nice!nano's blue LED is P0.15. The blink pattern tells the lead which
//! half of the startup path works, without needing a debugger:
//!
//! * fast blink (100 ms) forever — `embassy_nrf::init` returned, but the
//!   crystal never signalled `hfclkstarted`, so USB cannot work.
//! * slow blink (600 ms on / 600 ms off) — crystal started; the rest of the
//!   startup path is the problem.
//! * no blink at all — the application never ran (the bootloader did not jump
//!   to it, or it crashed before `init`).
#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]

#[cfg(not(target_arch = "arm"))]
fn main() {
    println!("diag is an on-target binary; build it for thumbv7em-none-eabihf");
}

#[cfg(target_arch = "arm")]
use embassy_executor::Spawner;
#[cfg(target_arch = "arm")]
use embassy_nrf::config::{Config as NrfConfig, HfclkSource};
#[cfg(target_arch = "arm")]
use embassy_nrf::gpio::{Level, Output, OutputDrive};
#[cfg(target_arch = "arm")]
use panic_halt as _;

#[cfg(target_arch = "arm")]
#[embassy_executor::main]
async fn arm_main(_spawner: Spawner) {
    let mut config = NrfConfig::default();
    config.hfclk_source = HfclkSource::ExternalXtal;

    // `init` waits for `events_hfclkstarted`; if the crystal is absent that
    // wait never returns, which is exactly the "no blink" case we want to
    // distinguish from a working start.
    let peripherals = embassy_nrf::init(config);

    let mut led = Output::new(peripherals.P0_15, Level::Low, OutputDrive::Standard);

    loop {
        led.set_high();
        embassy_time::Timer::after_millis(600).await;
        led.set_low();
        embassy_time::Timer::after_millis(600).await;
    }
}
