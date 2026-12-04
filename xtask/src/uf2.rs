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

/// Total number of 512-byte blocks the grade FAT exposes for `CURRENT.UF2`.
///
/// `USER_FLASH_END - USER_FLASH_START` is `0xEA000 - 0x26000 = 0xC4000` bytes,
/// or 3136 blocks of 256 payload bytes (`ghostfat.c`: `UF2_SECTORS`, and
/// `read_block` always reports `numBlocks = UF2_SECTORS`).
///
/// **A UF2 shorter than this cannot be copied to the drive.** The ghost FAT's
/// directory entry advertises this fixed size, so a smaller file forces the
/// host to truncate on close, which the generated FAT cannot do; macOS then
/// fails the copy with ioErr -36 and nothing is flashed. Verified on hardware:
/// a known-good vendor UF2 works at full size and fails when truncated to 28
/// blocks, with no other byte changed.
pub const NRF52840_GHOST_BLOCKS: u32 = 3136;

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
/// **Every block declares a payload of exactly `PAYLOAD_LEN`.** Adafruit's
/// bootloader rejects the whole file unless every block matches
/// `payloadSize == UF2_FIRMWARE_BYTES_PER_SECTOR` (256) — see its
/// `is_uf2_block()` — and it does so silently: the drive simply never ejects
/// and nothing is written. A short final block must therefore be padded to a
/// full 256 bytes and still declare 256.
///
/// Emitting the real chunk length here was a real bug: the resulting UF2 has
/// payload sizes of 256/76/32 and is rejected wholesale.
pub fn emit(segments: &[Segment], family_id: u32) -> Vec<u8> {
    emit_sized(segments, family_id, None)
}

/// `emit`, padded to `total_blocks` when given.
///
/// A drag-and-drop UF2 for the Adafruit bootloader must use
/// `Some(NRF52840_GHOST_BLOCKS)`; see that constant for why.
pub fn emit_sized(segments: &[Segment], family_id: u32, total_blocks: Option<u32>) -> Vec<u8> {
    let mut blocks: Vec<(u32, [u8; PAYLOAD_LEN])> = Vec::new();
    for segment in segments {
        for (index, chunk) in segment.bytes.chunks(PAYLOAD_LEN).enumerate() {
            let mut payload = [0xFFu8; PAYLOAD_LEN];
            payload[..chunk.len()].copy_from_slice(chunk);
            blocks.push((segment.address + (index * PAYLOAD_LEN) as u32, payload));
        }
    }

    if let Some(total) = total_blocks {
        pad_to_ghost_size(&mut blocks, total);
    }

    let total = blocks.len() as u32;
    let mut out = Vec::with_capacity(blocks.len() * BLOCK_LEN);
    for (number, (address, payload)) in blocks.iter().enumerate() {
        let mut block = [0u8; BLOCK_LEN];
        write_word(&mut block, 0, MAGIC_START0);
        write_word(&mut block, 4, MAGIC_START1);
        write_word(&mut block, 8, FLAG_FAMILY_ID_PRESENT);
        write_word(&mut block, 12, *address);
        write_word(&mut block, 16, PAYLOAD_LEN as u32);
        write_word(&mut block, 20, number as u32);
        write_word(&mut block, 24, total);
        write_word(&mut block, 28, family_id);
        block[DATA_OFFSET..DATA_OFFSET + PAYLOAD_LEN].copy_from_slice(payload);
        write_word(&mut block, MAGIC_END_OFFSET, MAGIC_END);
        out.extend_from_slice(&block);
    }
    out
}

/// Pad `blocks` out to `total` by appending erased-flash blocks whose
/// addresses continue upward past the end of the image.
///
/// For nRF52840, callers must verify `start_address + total * PAYLOAD_LEN <= 0xEA000`
/// (the ghost volume size `3136 * 256 = 0xC4000` assumes `start_address == 0x26000`),
/// so padding fills the rest of the application region up to `USER_FLASH_END`
/// (`0xEA000`) without spilling into `DFU_APP_DATA_RESERVED` (`0xEA000..0xF4000`).
pub fn pad_to_ghost_size(blocks: &mut Vec<(u32, [u8; PAYLOAD_LEN])>, total: u32) {
    let Some(&(last_address, _)) = blocks.last() else {
        return;
    };
    let mut next = last_address + PAYLOAD_LEN as u32;
    while (blocks.len() as u32) < total {
        blocks.push((next, [0xFFu8; PAYLOAD_LEN]));
        next = next.wrapping_add(PAYLOAD_LEN as u32);
    }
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
        assert_eq!(
            read(second, 16),
            256,
            "the bootloader requires exactly 256 on every block, so a short \
             final payload is padded, not declared short"
        );
        assert_eq!(read(second, 20), 1);
        assert_eq!(read(second, 24), 2);
    }

    #[test]
    fn payload_is_copied_at_offset_32_and_padded_with_erased_flash() {
        let segments = [Segment {
            address: 0,
            bytes: vec![1, 2, 3],
        }];
        let out = emit(&segments, NRF52840_FAMILY_ID);
        assert_eq!(&out[DATA_OFFSET..DATA_OFFSET + 3], &[1, 2, 3]);
        assert_eq!(
            out[DATA_OFFSET + 3],
            0xFF,
            "padding is erased-flash 0xFF, not zero: a 0x00 would program the \
             byte to zero even though the segment does not occupy it"
        );
    }

    /// The rule that matters, taken from Adafruit's `is_uf2_block()`.
    #[test]
    fn every_block_declares_exactly_256_payload_bytes() {
        // Sizes chosen to produce a short final block under the old code.
        for len in [1usize, 255, 256, 257, 300, 1000, 4096] {
            let out = emit(
                &[Segment {
                    address: 0x26000,
                    bytes: vec![0x5A; len],
                }],
                NRF52840_FAMILY_ID,
            );
            let blocks = out.len() / BLOCK_LEN;
            assert_eq!(blocks, len.div_ceil(PAYLOAD_LEN));
            for index in 0..blocks {
                let block = &out[index * BLOCK_LEN..];
                assert_eq!(
                    read(block, 16),
                    PAYLOAD_LEN as u32,
                    "block {index} of a {len}-byte segment declares {} payload bytes; \
                     the bootloader rejects the whole file unless every block is 256",
                    read(block, 16)
                );
            }
        }
    }

    /// The rule that cost the most to find, and the one a test should have
    /// had first: a UF2 smaller than the ghost volume cannot be copied to the
    /// drive at all, because the host must truncate on close.
    #[test]
    fn a_ghost_sized_uf2_is_always_full_length() {
        let segments = [Segment {
            address: 0x26000,
            bytes: vec![0xAA; 0x1000],
        }];
        let full = emit_sized(&segments, NRF52840_FAMILY_ID, Some(NRF52840_GHOST_BLOCKS));
        assert_eq!(full.len() / BLOCK_LEN, NRF52840_GHOST_BLOCKS as usize);

        // Every block still satisfies the bootloader predicate, padding
        // included, and block numbers stay contiguous.
        for index in 0..NRF52840_GHOST_BLOCKS as usize {
            let block = &full[index * BLOCK_LEN..];
            assert_eq!(read(block, 0), MAGIC_START0);
            assert_eq!(read(block, 508), MAGIC_END);
            assert_eq!(read(block, 16), PAYLOAD_LEN as u32);
            assert_eq!(read(block, 20), index as u32);
            assert_eq!(read(block, 24), NRF52840_GHOST_BLOCKS);
            assert_eq!(read(block, 28), NRF52840_FAMILY_ID);
            assert_eq!(read(block, 12) % 256, 0, "block {index} must be aligned");
        }
    }

    #[test]
    fn padding_continues_the_address_range_and_is_erased_flash() {
        let segments = [Segment {
            address: 0x26000,
            bytes: vec![0x11; PAYLOAD_LEN * 2],
        }];
        let full = emit_sized(&segments, NRF52840_FAMILY_ID, Some(8));
        let addresses: Vec<u32> = (0..8).map(|i| read(&full[i * BLOCK_LEN..], 12)).collect();
        assert_eq!(
            addresses,
            vec![0x26000, 0x26100, 0x26200, 0x26300, 0x26400, 0x26500, 0x26600, 0x26700]
        );
        // Padding payload is 0xFF so it programmes nothing meaningful.
        let pad = &full[3 * BLOCK_LEN + DATA_OFFSET..3 * BLOCK_LEN + DATA_OFFSET + PAYLOAD_LEN];
        assert!(pad.iter().all(|&b| b == 0xFF));
    }

    #[test]
    fn padding_never_truncates_a_larger_image() {
        // More blocks than the ghost size must be left alone, not cut.
        let segments = [Segment {
            address: 0x26000,
            bytes: vec![0u8; PAYLOAD_LEN * 10],
        }];
        let sized = emit_sized(&segments, NRF52840_FAMILY_ID, Some(4));
        assert_eq!(sized.len() / BLOCK_LEN, 10);
    }

    #[test]
    fn empty_input_emits_nothing() {
        assert!(emit(&[], NRF52840_FAMILY_ID).is_empty());
    }
}
