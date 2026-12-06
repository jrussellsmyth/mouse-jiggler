//! This board's USB identity.
//!
//! Kept as constants in one file, and tested on the host, so a change to the
//! descriptors is a visible diff rather than a literal buried in `main`.
//! The pairing with the nice!nano build (`0x16c0`/`0x27e3`) is deliberate: the
//! GUI accepts both, and matching on VID alone would be ambiguous.

/// V-USB hobbyist vendor ID, already used by this project.
pub const VID: u16 = 0x16c0;
/// V-USB's assigned "CDC-ACM class devices" slot.
pub const PID: u16 = 0x27dd;
pub const MANUFACTURER: &str = "Waveshare";
pub const PRODUCT: &str = "RP2040 Mouse Jiggler";
pub const SERIAL: &str = "WAVE-RP2040-001";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_stable() {
        // These values must not drift: the desktop GUI and any host-side
        // udev rule match on them.
        assert_eq!((VID, PID), (0x16c0, 0x27dd));
        assert_eq!(PRODUCT, "RP2040 Mouse Jiggler");
        assert_eq!(SERIAL, "WAVE-RP2040-001");
    }

    #[test]
    fn product_name_contains_the_gui_match_substring() {
        // The GUI matches a "Mouse Jiggler" substring so one rule covers both
        // boards; keep the RP2040 name compatible with it.
        assert!(PRODUCT.contains("Mouse Jiggler"));
    }
}
