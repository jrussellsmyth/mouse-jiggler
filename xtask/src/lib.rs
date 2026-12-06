//! Host-side build orchestration and UF2 generation.

pub mod elf;
pub mod uf2;

/// The nRF52840 application region ceiling: `DFU_APP_DATA_RESERVED` starts
/// here, so nothing the application links may reach it.
pub const NRF_APP_END: u64 = 0xEA000;

/// Check an image against an exclusive upper bound.
///
/// Returns `Err` with both numbers so a failure says what was measured, not
/// just that something was wrong.
pub fn check_fits(image: &elf::Image, limit: u64) -> Result<(), String> {
    let end = image.end_address();
    if end > limit {
        Err(format!(
            "image ends at {end:#x}, past the {limit:#x} limit by {} bytes",
            end - limit
        ))
    } else {
        Ok(())
    }
}
