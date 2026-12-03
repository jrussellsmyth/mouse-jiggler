//! The persisted configuration record, shared by every board.
//!
//! The on-flash layout is frozen: existing devices keep their saved settings
//! across the move to Embassy, so this must reproduce the original encoding
//! byte for byte. Nine little-endian `u32` words:
//!
//! ```text
//! w0 = CONFIG_MAGIC   w1 = enabled        w2 = mode (1|2|3)
//! w3 = period_ms      w4 = scale_px       w5 = return_to_home
//! w6 = rth_period_secs w7 = click_home    w8 = xor(w0..=w7)
//! ```
//!
//! The remaining bytes are `0xFF`, matching erased flash.

use common::{JiggleConfig, JiggleMode};

use crate::{CONFIG_MAGIC, CONFIG_RECORD_LEN};

/// Bytes the header plus checksum occupy; the rest of the record is padding.
const USED_LEN: usize = 9 * 4;

fn mode_word(mode: JiggleMode) -> u32 {
    match mode {
        JiggleMode::Random => 1,
        JiggleMode::GentleNudge => 2,
        JiggleMode::Circle => 3,
    }
}

fn mode_from_word(word: u32) -> Option<JiggleMode> {
    match word {
        1 => Some(JiggleMode::Random),
        2 => Some(JiggleMode::GentleNudge),
        3 => Some(JiggleMode::Circle),
        _ => None,
    }
}

fn word(bytes: &[u8], index: usize) -> u32 {
    let start = index * 4;
    u32::from_le_bytes([
        bytes[start],
        bytes[start + 1],
        bytes[start + 2],
        bytes[start + 3],
    ])
}

/// Serialise `cfg` into the fixed-size record this project has always stored.
pub fn encode_config(cfg: &JiggleConfig) -> [u8; CONFIG_RECORD_LEN] {
    let words = [
        CONFIG_MAGIC,
        u32::from(cfg.enabled),
        mode_word(cfg.mode),
        cfg.period_ms,
        u32::from(cfg.scale_px),
        u32::from(cfg.return_to_home),
        cfg.rth_period_secs,
        u32::from(cfg.click_home),
    ];
    let checksum = words.iter().fold(0u32, |acc, w| acc ^ w);

    let mut out = [0xFFu8; CONFIG_RECORD_LEN];
    for (index, w) in words.iter().chain(core::iter::once(&checksum)).enumerate() {
        let start = index * 4;
        out[start..start + 4].copy_from_slice(&w.to_le_bytes());
    }
    out
}

/// Parse a record. `None` for a bad magic, a bad checksum, an unknown mode, or
/// a buffer too short to hold the record.
pub fn decode_config(bytes: &[u8]) -> Option<JiggleConfig> {
    if bytes.len() < USED_LEN {
        return None;
    }
    if word(bytes, 0) != CONFIG_MAGIC {
        return None;
    }

    let body = (0..=7).fold(0u32, |acc, index| acc ^ word(bytes, index));
    if body != word(bytes, 8) {
        return None;
    }

    let mut cfg = JiggleConfig {
        enabled: word(bytes, 1) != 0,
        mode: mode_from_word(word(bytes, 2))?,
        period_ms: word(bytes, 3),
        scale_px: word(bytes, 4).clamp(1, 400) as u16,
        return_to_home: word(bytes, 5) != 0,
        rth_period_secs: word(bytes, 6),
        click_home: word(bytes, 7) != 0,
    };
    cfg.sanitize();
    Some(cfg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> JiggleConfig {
        JiggleConfig {
            enabled: true,
            mode: JiggleMode::Circle,
            period_ms: 250,
            scale_px: 200,
            return_to_home: true,
            rth_period_secs: 45,
            click_home: true,
        }
    }

    #[test]
    fn round_trips_every_field() {
        let cfg = sample();
        assert_eq!(decode_config(&encode_config(&cfg)), Some(cfg));
    }

    #[test]
    fn encodes_the_frozen_layout() {
        let bytes = encode_config(&sample());
        assert_eq!(
            u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
            CONFIG_MAGIC
        );
        // w2 = mode 3 (Circle), w3 = 250 ms, w4 = 200 px
        assert_eq!(word(&bytes, 2), 3);
        assert_eq!(word(&bytes, 3), 250);
        assert_eq!(word(&bytes, 4), 200);
        assert_eq!(bytes[USED_LEN..], [0xFF; CONFIG_RECORD_LEN - USED_LEN]);
    }

    #[test]
    fn rejects_a_bad_magic() {
        let mut bytes = encode_config(&sample());
        bytes[0] ^= 0xFF;
        assert_eq!(decode_config(&bytes), None);
    }

    #[test]
    fn rejects_a_bad_checksum() {
        let mut bytes = encode_config(&sample());
        bytes[12] ^= 0x01; // flip a bit in period_ms, leaving the checksum stale
        assert_eq!(decode_config(&bytes), None);
    }

    #[test]
    fn rejects_an_unknown_mode() {
        let mut bytes = encode_config(&sample());
        bytes[8..12].copy_from_slice(&9u32.to_le_bytes());
        let checksum = (0..=7).fold(0u32, |acc, index| acc ^ word(&bytes, index));
        bytes[32..36].copy_from_slice(&checksum.to_le_bytes());
        assert_eq!(decode_config(&bytes), None);
    }

    #[test]
    fn rejects_a_short_buffer() {
        assert_eq!(decode_config(&[0u8; 8]), None);
        assert_eq!(decode_config(&[]), None);
    }

    #[test]
    fn clamps_out_of_range_scale() {
        let mut cfg = sample();
        cfg.scale_px = 400;
        let mut bytes = encode_config(&cfg);
        bytes[16..20].copy_from_slice(&9000u32.to_le_bytes());
        let checksum = (0..=7).fold(0u32, |acc, index| acc ^ word(&bytes, index));
        bytes[32..36].copy_from_slice(&checksum.to_le_bytes());
        assert_eq!(decode_config(&bytes).map(|c| c.scale_px), Some(400));
    }
}
