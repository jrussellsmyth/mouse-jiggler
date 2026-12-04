use xtask::elf::{Image, LoadedSegment};
use xtask::uf2::{self, Segment, NRF52840_FAMILY_ID};

#[test]
fn family_id_is_the_adafruit_nrf52840_application_id() {
    assert_eq!(NRF52840_FAMILY_ID, 0xADA5_2840);
}

#[test]
fn emitted_blocks_are_accepted_sized() {
    // 300 bytes from the app origin: two blocks, the second short.
    let blocks = uf2::emit(
        &[Segment {
            address: 0x26000,
            bytes: vec![0x5A; 300],
        }],
        NRF52840_FAMILY_ID,
    );
    assert_eq!(blocks.len(), 2 * uf2::BLOCK_LEN);
}

#[test]
fn image_inside_the_limit_passes() {
    let image = Image {
        segments: vec![LoadedSegment {
            address: 0x26000,
            bytes: vec![0; 0x1000],
        }],
    };
    assert!(xtask::check_fits(&image, xtask::NRF_APP_END).is_ok());
}

#[test]
fn image_past_the_limit_fails_and_names_the_numbers() {
    let image = Image {
        segments: vec![LoadedSegment {
            address: 0x26000,
            bytes: vec![0; (xtask::NRF_APP_END - 0x26000 + 16) as usize],
        }],
    };
    let err = xtask::check_fits(&image, xtask::NRF_APP_END).unwrap_err();
    assert!(err.contains("0xea010"), "unexpected message: {err}");
    assert!(err.contains("16 bytes"), "unexpected message: {err}");
}

#[test]
fn flash_segments_exclude_ram_on_a_low_addressed_chip() {
    // nRF52 flash is addressed from 0, so the app lives at 0x26000 — well
    // below RAM. A filter keyed on 0x1000_0000 silently dropped every segment.
    let image = Image {
        segments: vec![
            LoadedSegment {
                address: 0x26000,
                bytes: vec![0; 0x100],
            },
            LoadedSegment {
                address: 0x20000000,
                bytes: vec![0; 0x18],
            },
        ],
    };
    assert_eq!(image.flash_segments().count(), 1);
    assert_eq!(image.end_address(), 0x26100);
}

#[test]
fn flash_segments_include_xip_mapped_flash_on_rp2040() {
    let image = Image {
        segments: vec![
            LoadedSegment {
                address: 0x1000_0100,
                bytes: vec![0; 0x100],
            },
            LoadedSegment {
                address: 0x2000_0000,
                bytes: vec![0; 0x100],
            },
        ],
    };
    assert_eq!(image.flash_segments().count(), 1);
}
