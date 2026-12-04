//! Persisted configuration: the shared codec plus the flash page.

use embassy_rp::flash::ERASE_SIZE;
use embassy_rp::flash::{Blocking, Flash};
use embassy_rp::peripherals::FLASH;
use firmware_core::codec;

/// Last 4 KB sector of the board's 2 MB flash, as the original firmware used.
///
/// `embassy_rp::flash` takes an offset from the start of flash, not a XIP
/// address, so this is `0x1F_0000` rather than `0x101F_0000`.
pub const CONFIG_PAGE: u32 = 0x001F_0000;

const _: () = assert!(
    (2048 * 1024) - CONFIG_PAGE >= ERASE_SIZE as u32,
    "the config page must fit inside flash"
);

/// Flash erased or unwritten starts at `0xFF`; a record that is all `0xFF`
/// has no magic and is rejected by the codec, so no special case is needed.
pub fn load(
    flash: &mut Flash<'_, FLASH, Blocking, { 2 * 1024 * 1024 }>,
) -> Option<common::JiggleConfig> {
    let mut record = [0u8; firmware_core::CONFIG_RECORD_LEN];
    flash.blocking_read(CONFIG_PAGE, &mut record).ok()?;
    codec::decode_config(&record)
}

pub fn save(
    flash: &mut Flash<'_, FLASH, Blocking, { 2 * 1024 * 1024 }>,
    cfg: &common::JiggleConfig,
) -> bool {
    let record = codec::encode_config(cfg);
    flash
        .blocking_erase(CONFIG_PAGE, CONFIG_PAGE + ERASE_SIZE as u32)
        .is_ok()
        && flash.blocking_write(CONFIG_PAGE, &record).is_ok()
}

#[cfg(test)]
mod tests {
    use super::CONFIG_PAGE;

    #[test]
    fn config_page_is_sector_aligned_and_in_range() {
        assert_eq!(CONFIG_PAGE % 4096, 0, "must start on a 4 KB sector");
        assert!(CONFIG_PAGE + 4096 <= 2048 * 1024, "must fit in 2 MB flash");
    }
}
