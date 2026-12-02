//! Minimal ELF reader: the loadable segments, and where the image ends.

use anyhow::{Context, Result};
use object::{Object, ObjectSegment};

/// A loaded region of the image, as the ELF's program headers describe it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedSegment {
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
