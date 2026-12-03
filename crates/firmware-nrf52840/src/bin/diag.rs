//! Hardware diagnostic, deliberately dependency-free.
//!
//! Two questions the host cannot answer: does the application run at all, and
//! if so, does `embassy_nrf::init` return?
//!
//! `stage1` touches no HAL, no executor and no runtime — only the nRF GPIO
//! registers — and blinks a pattern you can count. If it blinks, the
//! bootloader did jump to our image, so any later failure is in the HAL path.
//! If it does not blink, the problem is upstream of every line of our code.
//!
//! Pattern, repeating every 3 seconds: one long 800 ms flash, then two quick
//! 120 ms blips. That is unmistakably not the bootloader's 100 ms or 300 ms
//! blinking.
#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]
// This binary exists to test one hypothesis about the boot handoff, and the
// only way to touch GPIO without any HAL is a raw register write. Every unsafe
// use is a documented nRF52840 GPIO register write.
#![allow(unsafe_code)]

#[cfg(not(target_arch = "arm"))]
fn main() {
    println!("stage1 is an on-target binary; build for thumbv7em-none-eabihf");
}

#[cfg(target_arch = "arm")]
use panic_halt as _;
// `embassy-nrf` supplies the interrupt vector table via its `rt` feature, the
// same way the real firmware gets it. Linking the bare `nrf52840-pac` instead
// generates a *second* full vector table and the two collide at link time —
// that broke the real firmware build while this diagnostic was being added.
#[cfg(target_arch = "arm")]
use embassy_nrf as _;

#[cfg(target_arch = "arm")]
mod gpio {
    /// nRF52840 P0 register block.
    const P0_BASE: usize = 0x5000_0000;
    const OUTSET: usize = P0_BASE + 0x508;
    const OUTCLR: usize = P0_BASE + 0x50C;
    const DIRSET: usize = P0_BASE + 0x514;
    /// `PIN_CNF[n]`; n = 15 for the nice!nano blue LED.
    const PIN_CNF_15: usize = P0_BASE + 0x700 + 4 * 15;

    fn write_reg(address: usize, value: u32) {
        // SAFETY: these are the documented nRF52840 GPIO registers; writing a
        // configured pin's OUT/DIR bits cannot violate memory safety.
        unsafe {
            core::ptr::write_volatile(address as *mut u32, value);
        }
    }

    pub fn init() {
        // Direction: output (bit 0), input disconnected, pull disabled,
        // standard drive: 0b0000_0011 = DIR=output, INPUT=disconnect.
        write_reg(PIN_CNF_15, 0b11);
        write_reg(DIRSET, 1 << 15);
        write_reg(OUTCLR, 1 << 15);
    }

    pub fn high() {
        write_reg(OUTSET, 1 << 15);
    }

    pub fn low() {
        write_reg(OUTCLR, 1 << 15);
    }

    /// Busy wait. The whole point is not to depend on a timer driver.
    pub fn delay_ms(ms: u32) {
        for _ in 0..ms {
            for _ in 0..8_000 {
                core::hint::spin_loop();
            }
        }
    }
}

#[cfg(target_arch = "arm")]
#[cortex_m_rt::entry]
fn main() -> ! {
    gpio::init();
    loop {
        gpio::high();
        gpio::delay_ms(800);
        gpio::low();
        gpio::delay_ms(600);

        for _ in 0..2 {
            gpio::high();
            gpio::delay_ms(120);
            gpio::low();
            gpio::delay_ms(180);
        }
        gpio::delay_ms(600);
    }
}
