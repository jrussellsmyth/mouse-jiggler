//! Persisted configuration: the shared codec plus the flash page.
//!
//! Compiled only on target; see `main.rs`'s `#[cfg(target_arch = "arm")] mod
//! config_store;`.

use embassy_nrf::nvmc::Nvmc;
use embedded_storage::nor_flash::{NorFlash, ReadNorFlash};
use firmware_core::codec;

/// Start of the `CONFIG` region reserved in `memory.x`, inside the
/// bootloader's `DFU_APP_DATA_RESERVED` range so settings survive a UF2
/// reflash. Unlike `embassy_rp::flash`, `Nvmc`'s offsets are absolute XIP
/// addresses, so this matches `memory.x` directly.
pub const CONFIG_PAGE: u32 = 0xF3000;

const _: () = assert!(
    CONFIG_PAGE.is_multiple_of(4096),
    "the config page must start on a 4 KB sector"
);

/// Flash erased or unwritten starts at `0xFF`; a record that is all `0xFF`
/// has no magic and is rejected by the codec, so no special case is needed.
pub fn load(flash: &mut Nvmc<'_>) -> Option<common::JiggleConfig> {
    let mut record = [0u8; firmware_core::CONFIG_RECORD_LEN];
    flash.read(CONFIG_PAGE, &mut record).ok()?;
    codec::decode_config(&record)
}

pub fn save(flash: &mut Nvmc<'_>, cfg: &common::JiggleConfig) -> bool {
    let record = codec::encode_config(cfg);
    flash.erase(CONFIG_PAGE, CONFIG_PAGE + 4096).is_ok()
        && flash.write(CONFIG_PAGE, &record).is_ok()
}
