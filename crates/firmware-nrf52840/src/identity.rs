//! This board's USB identity.
//!
//! Kept as constants in one file, and tested on the host, so a change to the
//! descriptors is a visible diff rather than a literal buried in `main`.
//! The pairing with the RP2040 build (`0x16c0`/`0x27dd`) is deliberate: the
//! GUI accepts both, and matching on VID alone would be ambiguous.

/// V-USB hobbyist vendor ID, already used by this project.
pub const VID: u16 = 0x16c0;
/// This board's assigned PID, distinct from the RP2040 build's `0x27dd`.
pub const PID: u16 = 0x27e3;
pub const MANUFACTURER: &str = "nice!nano";
pub const PRODUCT: &str = "Mouse Jiggler";
pub const SERIAL: &str = "NANO-JIGGLE-001";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_is_stable() {
        // These values must not drift: the desktop GUI and any host-side
        // udev rule match on them.
        assert_eq!((VID, PID), (0x16c0, 0x27e3));
        assert_eq!(MANUFACTURER, "nice!nano");
        assert_eq!(PRODUCT, "Mouse Jiggler");
        assert_eq!(SERIAL, "NANO-JIGGLE-001");
    }

    #[test]
    fn product_name_contains_the_gui_match_substring() {
        // The GUI matches a "Mouse Jiggler" substring so one rule covers both
        // boards; keep the nRF name compatible with it.
        assert!(PRODUCT.contains("Mouse Jiggler"));
    }
}
