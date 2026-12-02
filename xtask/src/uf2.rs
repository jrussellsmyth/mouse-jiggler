//! UF2 block emission.
//!
//! Layout from `microsoft/uf2`'s `uf2format.h`; the family ID is Adafruit's
//! nRF52840 application family, which their bootloader checks before writing.

pub const BLOCK_LEN: usize = 512;
pub const PAYLOAD_LEN: usize = 256;

pub const MAGIC_START0: u32 = 0x0A32_4655;
pub const MAGIC_START1: u32 = 0x9E5D_5157;
pub const MAGIC_END: u32 = 0x0AB1_6F30;
pub const FLAG_FAMILY_ID_PRESENT: u32 = 0x0000_2000;

/// `0xADA52840` — the nRF52840 application family ID Adafruit's bootloader
/// accepts (`uf2cfg.h`).
pub const NRF52840_FAMILY_ID: u32 = 0xADA5_2840;

const DATA_OFFSET: usize = 32;
const MAGIC_END_OFFSET: usize = 508;

fn write_word(block: &mut [u8; BLOCK_LEN], offset: usize, value: u32) {
    block[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

/// One contiguous region of the image to emit, given its load address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub address: u32,
    pub bytes: Vec<u8>,
}

/// Emit UF2 blocks for `segments`, using `family_id` in every block header.
///
/// Payloads are `PAYLOAD_LEN` bytes and each block's `targetAddr` is the
/// absolute load address, so a segment starting at a 256-byte boundary maps
/// one block per flash page.
pub fn emit(segments: &[Segment], family_id: u32) -> Vec<u8> {
    // (address, payload length, payload) — the length must be the real chunk
    // size, or a bootloader reads padding as data.
    let mut blocks: Vec<(u32, u32, [u8; PAYLOAD_LEN])> = Vec::new();
    for segment in segments {
        for (index, chunk) in segment.bytes.chunks(PAYLOAD_LEN).enumerate() {
            let mut payload = [0u8; PAYLOAD_LEN];
            payload[..chunk.len()].copy_from_slice(chunk);
            blocks.push((
                segment.address + (index * PAYLOAD_LEN) as u32,
                chunk.len() as u32,
                payload,
            ));
        }
    }

    let total = blocks.len() as u32;
    let mut out = Vec::with_capacity(blocks.len() * BLOCK_LEN);
    for (number, (address, payload_len, payload)) in blocks.iter().enumerate() {
        let mut block = [0u8; BLOCK_LEN];
        write_word(&mut block, 0, MAGIC_START0);
        write_word(&mut block, 4, MAGIC_START1);
        write_word(&mut block, 8, FLAG_FAMILY_ID_PRESENT);
        write_word(&mut block, 12, *address);
        write_word(&mut block, 16, *payload_len);
        write_word(&mut block, 20, number as u32);
        write_word(&mut block, 24, total);
        write_word(&mut block, 28, family_id);
        block[DATA_OFFSET..DATA_OFFSET + PAYLOAD_LEN].copy_from_slice(payload);
        write_word(&mut block, MAGIC_END_OFFSET, MAGIC_END);
        out.extend_from_slice(&block);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(block: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes([
            block[offset],
            block[offset + 1],
            block[offset + 2],
            block[offset + 3],
        ])
    }

    #[test]
    fn header_matches_the_uf2format_table() {
        let segments = [Segment {
            address: 0x26000,
            bytes: vec![0xAB; 300],
        }];
        let out = emit(&segments, NRF52840_FAMILY_ID);
        assert_eq!(out.len(), 2 * BLOCK_LEN);

        let first = &out[..BLOCK_LEN];
        assert_eq!(read(first, 0), 0x0A32_4655);
        assert_eq!(read(first, 4), 0x9E5D_5157);
        assert_eq!(read(first, 8), FLAG_FAMILY_ID_PRESENT);
        assert_eq!(read(first, 12), 0x26000, "absolute load address");
        assert_eq!(read(first, 16), 256);
        assert_eq!(read(first, 20), 0);
        assert_eq!(read(first, 24), 2, "numBlocks");
        assert_eq!(read(first, 28), NRF52840_FAMILY_ID);
        assert_eq!(read(first, 508), MAGIC_END);

        let second = &out[BLOCK_LEN..];
        assert_eq!(read(second, 12), 0x26100);
        assert_eq!(read(second, 16), 44, "short final payload");
        assert_eq!(read(second, 20), 1);
        assert_eq!(read(second, 24), 2);
    }

    #[test]
    fn payload_is_copied_at_offset_32() {
        let segments = [Segment {
            address: 0,
            bytes: vec![1, 2, 3],
        }];
        let out = emit(&segments, NRF52840_FAMILY_ID);
        assert_eq!(&out[DATA_OFFSET..DATA_OFFSET + 3], &[1, 2, 3]);
        assert_eq!(out[DATA_OFFSET + 3], 0, "zero padded");
    }

    #[test]
    fn empty_input_emits_nothing() {
        assert!(emit(&[], NRF52840_FAMILY_ID).is_empty());
    }
}
