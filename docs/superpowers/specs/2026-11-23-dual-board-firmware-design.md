# Dual-board firmware: RP2040-Zero + nice!nano

Status: approved for implementation
Date: 2026-11-23

## Problem

The firmware targets only the Waveshare RP2040-Zero. The user's boards are now
nice!nano clones (nRF52840, Pro Micro form factor, Adafruit-derived UF2
bootloader with SoftDevice S140).

The protocol, the motion engines and the whole USB stack are already
board-agnostic. The blocker is that board selection is keyed on
`target_arch = "arm"`, and both targets are ARM:

| Board | Target triple |
| --- | --- |
| RP2040-Zero | `thumbv6m-none-eabi` |
| nice!nano | `thumbv7em-none-eabihf` |

So every line of `crates/firmware/src/main.rs` behind that gate is
RP2040-specific but unconditionally selected for any ARM build: `rp2040-hal`
imports, the `.boot2` section, the XIP ROM flash calls, and the RP2040 USB bus.

## Goals

- The firmware builds and runs on both boards from one workspace.
- Shared behaviour (motion engines, protocol, persisted config format) exists
  exactly once and is covered by host tests.
- The RP2040 build keeps behaving exactly as it does today.
- The desktop GUI works with both boards without per-board selection by the
  user.

## Non-goals

- No change to the wire protocol, the motion algorithms, or the persisted
  config format. Both must be byte-compatible across boards.
- No BLE, no SoftDevice use by the application, no wireless anything.
- No support for other nRF52840 boards in this change. The layout is
  nice!nano-specific; generalising is a later, separate decision.

## Target structure

```
crates/
  common/                  unchanged: protocol, commands, framing
  firmware-core/           NEW: jiggler engine + flash record codec
  firmware-rp2040/         renamed from crates/firmware, behaviour unchanged
  firmware-nrf52840/       NEW
  desktop-gui/             port-matching relaxation only
xtask/                     NEW: UF2 writer + build orchestration
```

`firmware-core` is added to `default-members`. This is a free correctness win:
the workspace's `default-members` are currently `common` and `desktop-gui`, so
`cargo test` runs 6 tests and silently skips all 3 motion-engine tests in
`crates/firmware`.

## Design

### `firmware-core`

Hardware-free, `no_std`, in `default-members`. It must also build and test on
the host, so the crate is `#![cfg_attr(not(test), no_std)]` — `no_std` in
embedded builds, `std` available for `#[cfg(test)]` so the suite runs under
plain `cargo test`.

- `jiggler.rs` moves here verbatim. It already takes time as a parameter and
  has no hardware dependency.
- New flash record codec, extracted from the RP2040 `main.rs`:
  - `encode_config(&JiggleConfig) -> [u8; 256]`
  - `decode_config(&[u8]) -> Option<JiggleConfig>`

  The existing format is preserved exactly: 9 little-endian `u32` words, magic
  `0x4A49_4749` (`'JIGI'`), and a trailing XOR checksum over words 0..=6
  verified against word 8. Each board crate supplies only "write these bytes to
  this page" and "read these bytes from this page"; the encoding is shared and
  tested once.

  This extraction is what makes the format testable at all. Today the
  serialisation is interleaved with XIP ROM calls and cannot run on the host.

#### Bug fix: boot grace period

`main.rs` currently tests `now_ms < BOOT_GRACE_PERIOD_MS`, an absolute-time
comparison against zero. It is correct only because the RP2040 happens to boot
fast enough that the 64-bit microsecond counter is still near zero when the
loop starts.

On the nRF52840 the HAL timer is hardcoded to 1 MHz and 32 bits, so it wraps
every ~71.6 minutes; an absolute comparison becomes user-visible there. Change
the check to elapsed-since-boot:

```rust
now_ms.wrapping_sub(boot_ms) < BOOT_GRACE_PERIOD_MS
```

Two lines, and it makes the existing board correct as well. This lives in
`firmware-core` so both boards inherit it, and gets a regression test.

### `firmware-rp2040`

`crates/firmware` renamed. Changes limited to:

- Imports from `firmware_core` instead of the local module.
- Flash persistence calls the shared codec, then does the existing XIP
  write-and-verify sequence unchanged.
- Grace-period logic now reads from `firmware-core`.

Everything else — clocks, boot2, USB bus, flash timing constraints — is
untouched.

### `firmware-nrf52840`

Layout, verified from the `adafruit/Adafruit_nRF52_Bootloader` sources:

| Item | Value | Source |
| --- | --- | --- |
| App flash origin | `0x26000` | `dfu_types.h` `CODE_REGION_1_START` |
| App flash ceiling | `0xEA000` | `DFU_APP_DATA_RESERVED = 10*4096` |
| RAM | `0x20000000`, `0x40000` | bootloader `CF2` config `RAM_BYTES=0x40000` |
| UF2 family | `0xADA52840` | `uf2cfg.h` |
| SoftDevice S140 6.1.1 | `0x1000`–`0x26000` | `CMakeLists.txt` |

`memory.x`:

```
MEMORY
{
  FLASH  (rx) : ORIGIN = 0x26000,    LENGTH = 0xEA000 - 0x26000
  CONFIG (r)  : ORIGIN = 0xF3000,    LENGTH = 0x1000
  RAM    (rwx): ORIGIN = 0x20000000, LENGTH = 0x40000
}
```

The config page lives at `0xF3000`, the last 4 KB page of the bootloader's
`DFU_APP_DATA_RESERVED` window (`0xEA000`–`0xF4000`, 40 KB). That window exists
precisely so application data survives an application update: a UF2 or DFU app
image spans `0x26000` upward and never touches it. Placing config inside the
app image instead would erase the saved settings on every firmware update.

`CONFIG` is declared so the linker cannot place code or data over the page the
firmware writes at runtime.

Dependencies: `nrf52840-hal` 0.19, `usb-device` 0.3, `usbd-hid` 0.10,
`usbd-serial` 0.2, `cortex-m-rt`, `panic-halt`, and `cortex-m` with
`critical-section-single-core`.

The `critical-section` backend is required, not optional: `nrf-usbd` calls
`critical_section::with(...)` throughout, and on the RP2040 it is supplied by
`rp2040-hal`'s `critical-section-impl` feature. `critical-section-single-core`
is a real feature of `cortex-m` 0.7.7.

Differences from the RP2040 main loop, all mechanical:

1. `Clocks::new(CLOCK).enable_ext_hfosc()` before constructing `Usbd`. USB does
   not enumerate without the 32 MHz crystal running.
2. `.max_packet_size_0(64)` on the device builder, as the nRF HAL example
   requires.
3. Distinct USB strings and serial number, so the GUI can tell the boards
   apart and the product-name match is unambiguous.
4. 64-bit uptime accumulator fed from `wrapping_sub` deltas off the 1 MHz
   timer. The RP2040 code divides a 64-bit microsecond counter; that cannot be
   carried across a 32-bit wrap. The accumulator itself belongs in
   `firmware-core` so it is host-testable; the board crate supplies only the
   raw timer read.
5. Persistence via `nvmc::Nvmc` over the reserved page, using the shared codec.
   `NorFlash` handles erase and word-write; no `unsafe`, no run-from-SRAM, no
   ROM function pointers. Roughly 30 lines replace 90.

Identical and shared: the composite HID + CDC device construction pattern, the
command dispatch `match`, the host-connected / paused / testing state machine,
and every motion behaviour.

#### Open question, resolved at hardware test

The bootloader calls `sd_softdevice_vector_table_base_set(app_addr)` before
jumping, so a bare-metal application at `0x26000` should not need to set VTOR
itself. If USB fails to enumerate, the MBR's failure fallback stores a forward
address in the first word of SRAM, and the fix is reserving 4 bytes at the
bottom of RAM. This is recorded as the first thing to check rather than
pre-emptively reserving, since known-working projects place RAM at
`0x20000000`.

### `xtask`

Two commands.

`build-all` — builds both firmware crates for their targets and asserts the
nRF image fits below the app region ceiling, so an overflowing build fails
locally instead of producing a UF2 the bootloader rejects.

`flash-nrf` — converts the linked ELF to a UF2 in-process.

Writing the conversion ourselves is driven by the tooling that exists, not by
preference:

- `elf2uf2-rs` hardcodes `RP2040_FAMILY_ID = 0xe48bff56` into every block
  header in both 2.1.1 and 2.2.0. It produces a file the nice!nano rejects.
- `uf2conv.py` does not accept ELF at all, so that route needs `llvm-objcopy`
  or cargo-binutils that this project does not currently require.

Emitting 256-byte blocks with the correct family ID is ~120 lines and removes
a dependency rather than adding one. It works for both boards.

### GUI

In `crates/desktop-gui/src/serial_client.rs`:

- Product-name match relaxes from `"RP2040 Mouse Jiggler"` to
  `"Mouse Jiggler"`, and the hardcoded serial-number match becomes per-board.
  The existing `is_jiggler` flag and sort priority then cover both boards
  untouched.
- No transport change. macOS enumerates both as `/dev/cu.usbmodem…`, the
  CDC-ACM read/write path is identical, and `write_data_terminal_ready(true)`
  is a no-op on the nRF build.

## Verification

Ordered so that everything provable without hardware happens first, and the
board bring-up is a single pass at the end.

### Automated (no hardware)

- `cargo test` includes the 3 motion-engine tests that are currently skipped.
- Flash codec: round-trip, XOR-checksum rejection, corrupt-magic rejection,
  and short-buffer rejection.
- Grace-period regression test: a boot older than the grace window is not
  paused, and the check is wrap-safe.
- Uptime accumulator test: no discontinuity across a 32-bit timer wrap.

  The uptime accumulator and the grace-period check are board-agnostic, so
  both must live in `firmware-core` to be testable on the host. This is a
  deliberate constraint on the split: neither may stay in a board crate.
- `cargo xtask build-all` links both targets and enforces the nRF size ceiling.

### Manual (needs a nice!nano)

1. Drag the produced UF2 onto the `NICENANO` volume; board reboots into the
   application.
2. Host enumerates a HID mouse plus a CDC-ACM serial port.
3. Desktop GUI auto-connects and completes the status handshake.
4. Save-to-flash survives a power cycle.
5. The 15-second boot grace period behaves as documented.
6. Jiggling resumes when the GUI disconnects.

## Risks

| Risk | Mitigation |
| --- | --- |
| USB does not enumerate on nRF | Check VTOR / MBR forward address first (above); `max_packet_size_0(64)` is already specified |
| nRF image overflows the app region | `xtask build-all` asserts the size |
| Persisted config page collides with `.bss` | Page reserved in the linker script and asserted by the build |
| RP2040 regresses during extraction | Behaviour-preserving move; existing flash sequence untouched; size and engine tests act as the gate |
