#![cfg_attr(not(test), no_std)]

pub mod codec;
pub mod framing;
pub mod jiggler;
pub mod session;

pub use jiggler::{JiggleAction, JigglerEngine};

pub const CONFIG_MAGIC: u32 = 0x4A49_4749;
pub const CONFIG_RECORD_LEN: usize = 256;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_constants_are_the_frozen_format() {
        // Changing either of these silently invalidates settings already
        // stored on a device, so they are pinned by a test.
        assert_eq!(CONFIG_MAGIC, 0x4A49_4749);
        assert_eq!(CONFIG_RECORD_LEN, 256);
    }

    #[test]
    fn the_engine_is_reachable_from_the_crate_root() {
        let engine = JigglerEngine::new(common::JiggleConfig::default());
        assert_eq!(engine.total_jiggles(), 0);
        let _: Option<JiggleAction> = None;
    }
}
