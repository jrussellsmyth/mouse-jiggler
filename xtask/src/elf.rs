//! Minimal ELF reader: the loadable segments, and where the image ends.

use anyhow::{Context, Result};
use object::{Object, ObjectSegment};

/// A loaded region of the image, as the ELF's program headers describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSegment {
    pub address: u64,
    pub bytes: Vec<u8>,
}

/// A contiguous run of image bytes at a load address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub address: u64,
    pub bytes: Vec<u8>,
}

/// The parts of an ELF this project needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub segments: Vec<LoadedSegment>,
}

/// First address of SRAM on nRF52 and RP2040.
///
/// Flash and RAM are *not* adjacent on either chip: nRF52 flash is addressed
/// from `0x0000_0000` (the app lives at `0x26000`), while RP2040 flash is
/// XIP-mapped at `0x1000_0000`. So there is no single "flash starts here"
/// value; everything below SRAM is flash.
const RAM_START: u64 = 0x2000_0000;

impl Image {
    /// Segments that live in flash.
    ///
    /// `.data`'s *load* address is in flash but its *virtual* address is in
    /// RAM, and `.bss` occupies RAM only; neither belongs in a flash-size
    /// check, so filtering on the address keeps the check about the thing it
    /// claims to measure.
    pub fn flash_segments(&self) -> impl Iterator<Item = &LoadedSegment> {
        self.segments.iter().filter(|s| s.address < RAM_START)
    }

    /// The flash content as one contiguous, 256-byte-aligned image.
    ///
    /// The ELF may describe several flash segments, and they need not be
    /// 256-aligned individually: `.data`'s *load* address (its VMA is in RAM)
    /// starts wherever `.rodata` ended. UF2 requires every block address to be
    /// a multiple of 256 — Adafruit's `is_uf2_block()` checks `addr & 0xff`
    /// and rejects the whole file otherwise — so the segments must be merged
    /// into one run starting at an aligned address, with gaps filled by
    /// erased-flash `0xFF`.
    pub fn flash_image(&self) -> Option<Segment> {
        let segments: Vec<&LoadedSegment> = self.flash_segments().collect();
        let start = segments.iter().map(|s| s.address).min()?;
        let end = segments
            .iter()
            .map(|s| s.address + s.bytes.len() as u64)
            .max()?;
        let aligned_start = start & !0xFF;
        let len = (end - aligned_start) as usize;

        let mut bytes = vec![0xFFu8; len];
        for segment in segments {
            let offset = (segment.address - aligned_start) as usize;
            bytes[offset..offset + segment.bytes.len()].copy_from_slice(&segment.bytes);
        }
        Some(Segment {
            address: aligned_start,
            bytes,
        })
    }

    /// Highest address the image occupies in flash.
    ///
    /// This is what the nRF app-region ceiling is checked against.
    pub fn end_address(&self) -> u64 {
        self.flash_segments()
            .map(|s| s.address + s.bytes.len() as u64)
            .max()
            .unwrap_or(0)
    }
}

pub fn read(bytes: &[u8]) -> Result<Image> {
    let file = object::File::parse(bytes).context("not a parseable ELF")?;
    let mut segments = Vec::new();
    for segment in file.segments() {
        // Only segments with a file-backed payload are loadable.
        let (address, data) = (segment.address(), segment.data()?);
        if data.is_empty() {
            continue;
        }
        segments.push(LoadedSegment {
            address,
            bytes: data.to_vec(),
        });
    }
    Ok(Image { segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_image_merges_unaligned_segments_into_one_aligned_run() {
        // Mirrors the real nRF ELF: .text, then .rodata, then .data's LMA at an
        // address that is not a multiple of 256.
        let image = Image {
            segments: vec![
                LoadedSegment {
                    address: 0x26000,
                    bytes: vec![0x11; 0x100],
                },
                LoadedSegment {
                    address: 0x26100,
                    bytes: vec![0x22; 0x34c],
                },
                LoadedSegment {
                    address: 0x2644c,
                    bytes: vec![0x33; 0x20],
                },
                LoadedSegment {
                    address: 0x20000000,
                    bytes: vec![0x44; 0x18],
                },
            ],
        };
        let merged = image.flash_image().expect("flash segments exist");
        assert_eq!(merged.address % 256, 0, "UF2 blocks must be 256-aligned");
        assert_eq!(merged.address, 0x26000);
        assert_eq!(merged.bytes.len(), 0x46c);
        let offset = (0x2644c - 0x26000) as usize;
        assert_eq!(merged.bytes[offset], 0x33);
        assert_eq!(merged.bytes[offset + 0x1f], 0x33);
    }

    #[test]
    fn flash_image_is_none_without_flash_segments() {
        let image = Image {
            segments: vec![LoadedSegment {
                address: 0x20000000,
                bytes: vec![0; 4],
            }],
        };
        assert!(image.flash_image().is_none());
    }

    #[test]
    fn flash_image_aligns_down_to_a_block_boundary() {
        // A segment that does not start on a 256 boundary must be padded at the
        // front, not shifted, or the bytes move to the wrong address.
        let image = Image {
            segments: vec![LoadedSegment {
                address: 0x26010,
                bytes: vec![0xAA; 0x10],
            }],
        };
        let merged = image.flash_image().unwrap();
        assert_eq!(merged.address, 0x26000);
        assert_eq!(merged.bytes[0x10], 0xAA, "data stays at its own address");
        assert_eq!(merged.bytes[0x0], 0xFF, "front padding is erased flash");
    }
}
