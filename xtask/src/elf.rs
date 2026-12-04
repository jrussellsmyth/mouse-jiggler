//! Minimal ELF reader: the loadable segments, and where the image ends.

use anyhow::{anyhow, Context, Result};
use object::elf::{FileHeader32, PT_LOAD};
use object::read::elf::{FileHeader, ProgramHeader};
use object::LittleEndian;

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
    /// Addresses are load addresses (see [`read`]), so `.data`'s initial
    /// values appear here at their flash address and are programmed and
    /// size-checked; RAM-only content never has a flash address.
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

/// Read the `PT_LOAD` segments of a 32-bit little-endian ELF (both targets).
///
/// **Each segment is placed at its physical (load) address, `p_paddr`.** For
/// `.data` the virtual address is in RAM while the initial values live in
/// flash at `p_paddr` (`__sidata`), where the reset handler copies them from.
/// `object`'s generic `ObjectSegment::address()` returns `p_vaddr`, and using
/// it once silently dropped `.data` from the nRF UF2: the startup copy then
/// filled Embassy's time driver with erased flash and the firmware hung on
/// its first timer.
pub fn read(bytes: &[u8]) -> Result<Image> {
    let header = FileHeader32::<LittleEndian>::parse(bytes)
        .context("not a parseable 32-bit little-endian ELF")?;
    let endian = header.endian().context("unsupported ELF byte order")?;
    let headers = header
        .program_headers(endian, bytes)
        .context("reading ELF program headers")?;
    let mut segments = Vec::new();
    for ph in headers {
        if ph.p_type(endian) != PT_LOAD {
            continue;
        }
        let data = ph
            .data(endian, bytes)
            .map_err(|()| anyhow!("PT_LOAD segment data lies outside the file"))?;
        // `.bss` and `.uninit` have no file-backed bytes to program.
        if data.is_empty() {
            continue;
        }
        segments.push(LoadedSegment {
            address: u64::from(ph.p_paddr(endian)),
            bytes: data.to_vec(),
        });
    }
    Ok(Image { segments })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal ELF32 LE executable with one `PT_LOAD` per `(vaddr, paddr,
    /// bytes)`, laid out back to back after the program header table.
    fn elf32(loads: &[(u32, u32, &[u8])]) -> Vec<u8> {
        const EHDR: usize = 52;
        const PHDR: usize = 32;
        let mut out = vec![0u8; EHDR + PHDR * loads.len()];
        out[..4].copy_from_slice(b"\x7fELF");
        out[4] = 1; // ELFCLASS32
        out[5] = 1; // ELFDATA2LSB
        out[6] = 1; // EV_CURRENT
        let put16 =
            |b: &mut Vec<u8>, at: usize, v: u16| b[at..at + 2].copy_from_slice(&v.to_le_bytes());
        let put32 =
            |b: &mut Vec<u8>, at: usize, v: u32| b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        put16(&mut out, 16, 2); // ET_EXEC
        put16(&mut out, 18, 40); // EM_ARM
        put32(&mut out, 20, 1);
        put32(&mut out, 28, EHDR as u32); // e_phoff
        put16(&mut out, 40, EHDR as u16); // e_ehsize
        put16(&mut out, 42, PHDR as u16); // e_phentsize
        put16(&mut out, 44, loads.len() as u16); // e_phnum
        put16(&mut out, 46, 40); // e_shentsize
        let mut offset = out.len();
        for (index, (vaddr, paddr, bytes)) in loads.iter().enumerate() {
            let ph = EHDR + index * PHDR;
            put32(&mut out, ph, PT_LOAD);
            put32(&mut out, ph + 4, offset as u32);
            put32(&mut out, ph + 8, *vaddr);
            put32(&mut out, ph + 12, *paddr);
            put32(&mut out, ph + 16, bytes.len() as u32);
            put32(&mut out, ph + 20, bytes.len() as u32);
            offset += bytes.len();
        }
        for (_, _, bytes) in loads {
            out.extend_from_slice(bytes);
        }
        out
    }

    /// The regression: `.data` has a RAM `p_vaddr` and a flash `p_paddr`.
    /// Placing it by `p_vaddr` dropped it from the UF2 and the nRF firmware
    /// hung on boot with its time driver initialised from erased flash.
    #[test]
    fn data_is_placed_at_its_flash_load_address_not_its_ram_address() {
        let text = [0x11u8; 0x100];
        let data = [0xD0u8, 0xD1, 0xD2, 0xD3];
        let bytes = elf32(&[(0x26000, 0x26000, &text), (0x2000_0000, 0x26100, &data)]);

        let image = read(&bytes).expect("valid ELF");
        assert_eq!(
            image.segments,
            vec![
                LoadedSegment {
                    address: 0x26000,
                    bytes: text.to_vec(),
                },
                LoadedSegment {
                    address: 0x26100,
                    bytes: data.to_vec(),
                },
            ]
        );
        let flash = image.flash_image().expect("flash content");
        assert_eq!(
            &flash.bytes[0x100..0x104],
            &data,
            ".data initialisers are programmed"
        );
        assert_eq!(
            image.end_address(),
            0x26104,
            ".data counts towards the size check"
        );
    }

    #[test]
    fn read_rejects_bytes_that_are_not_an_elf() {
        assert!(read(b"definitely not an ELF file, just text").is_err());
    }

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
