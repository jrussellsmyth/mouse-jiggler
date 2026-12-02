# Dual-board firmware: RP2040-Zero + nice!nano

Status: approved for implementation
Date: 2026-11-23

## Executive decision: use Embassy

The async HAL projects were evaluated by compiling real composite HID + CDC code
against both platforms, not by reading documentation. The result is decisive:

**One generic function compiles unchanged for both boards.**

```rust
pub fn wire<'d, D: Driver<'d>>(
    builder: &mut Builder<'d, D>,
    hid_state: &'d mut HidState<'d>,
    cdc_state: &'d mut CdcState<'d>,
    desc: &'d [u8],
) -> (HidWriter<'d, D, 8>, CdcAcmClass<'d, D>)
```

Both `embassy-rp::usb::Driver` and `embassy-nrf::usb::Driver` implement
`embassy_usb_driver::Driver`, so the entire composite-USB construction is
written once. Under the blocking HALs this is the single largest source of
per-board divergence in the codebase.

Verified by compilation, not inference:

| Check | Result |
| --- | --- |
| HID + CDC composite on `thumbv7em-none-eabihf` | compiles |
| Same code on `thumbv6m-none-eabi` | compiles |
| Dependency graph resolves | 124 packages, no conflicts |
| `embassy-usb` 0.6 → `usbd-hid` 0.10 | same version this project uses |

Only the `Driver` type is substituted at the composition point. Nothing else in
the USB stack differs.

### What Embassy changes about the design

1. **The timer-wrap defect disappears.** `embassy-time`'s `Instant` is a `u64`
   tick count, so there is no 71-minute wrap and no manual accumulator. The
   wrap-safety test becomes unnecessary; uptime is simply computed from
   `Instant`. Verified: advancing 3 hours against `MockDriver` returns exactly
   `10800` seconds. Do **not** pin `tick-hz-*` explicitly: `embassy-nrf`'s
   `time-driver-rtc1` already fixes 32768 Hz and a second declaration is a
   duplicate-`TICK_HZ` compile error.

2. **Both boards' flash APIs have the same shape.** `nrf::nvmc::Nvmc` and
   `rp::flash::Flash` both implement `embedded-storage` `NorFlash`: 4 KB erase
   on both, word write on nRF, byte write on RP. Elegantly, `embassy-rp`'s
   `blocking_erase` already performs the run-from-RAM dance internally, which
   is exactly the hand-written `write_flash_in_ram` in the current firmware —
   so that `unsafe` block is deleted rather than ported.

3. **`embassy-time` is host-testable.** With the `mock-driver` feature tests
   can advance time deterministically; no sleeping, no wall clock. This needs
   `critical-section` with the `std` feature in `dev-dependencies`, which was
   confirmed by running an actual test.

4. **The core engine stays `u32`-millisecond based.** See "Verification and
   timing" below — converting the engine to async would gain nothing and cost
   testability, so it remains synchronous and is driven by a ticker.

### USB identity

| Board | VID | PID | Product string | Serial |
| --- | --- | --- | --- | --- |
| RP2040-Zero | `0x16c0` | `0x27dd` | `RP2040 Mouse Jiggler` | `WAVE-RP2040-001` |
| nice!nano | `0x16c0` | `0x27e3` | `Mouse Jiggler` | `NANO-JIGGLE-001` |

`0x16c0` is the V-USB hobbyist VID already in use; `0x27dd` is V-USB's assigned
"CDC-ACM class devices" slot and the assigned range ends at `0x27e2`, so
`0x27e3` is the next unassigned PID and adds no new ID claim. The GUI matches
on VID **and** PID, so it must accept both pairs; product-name matching (a
`"Mouse Jiggler"` substring) covers the rest.

### Executor features are per-crate, not workspace-wide

Cargo unions features across a dependency graph, and this bit twice:

- `embassy-executor` must enable `executor-thread` (that is where the `main`
  macro lives) for both boards.
- `embassy-rp` must **not** enable its own `executor-thread`, because the HAL
  defines its own `__pender`; enabling both is a duplicate-symbol link error.
  The HAL's executor is then *not* used, so the plain
  `#[embassy_executor::main]` form applies on RP2040.

Declaring `executor-thread` in `[workspace.dependencies]` made every crate
inherit it. Put it on the dependency that needs it, per crate.

### Costs accepted

- **Dependency weight.** ~185 packages resolved, well beyond the current tree.
  Irrelevant to the linked image size (only used code links), relevant to
  compile time and supply-chain surface.
- **Learning surface.** `#[embassy::main]`, `embassy_sync` channels, and
  `static_cell`/`StaticCell` for the `'static` USB state buffers. The existing
  blocking code is simple straight-line logic; the async version is not.
- **Two time-driver features must never meet.** `embassy-rp/time-driver` and
  `embassy-nrf/time-driver-rtc1` both define the global tick rate; enabling
  both in one crate fails with a duplicate `TICK_HZ`. This is a non-issue when
  each board is its own crate (the chosen structure) but would be a trap under
  the single-crate-with-features alternative. It is a further argument for
  separate board crates.

### Alternatives rejected

| Approach | Why not |
| --- | --- |
| rtic + blocking HALs | Still needs per-board USB construction; no shared composition |
| Keep blocking HALs, duplicate board code | ~150 lines of USB glue duplicated, diverging |
| `embassy-stm32`/other targets now | Out of scope; the abstraction supports it later |

The abstraction does make other platforms cheaper later: any HAL implementing
`embassy_usb_driver::Driver` reuses the entire USB layer. That is a genuine
benefit, but it is not a reason to add a third board now.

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
- The RP2040 build keeps its externally visible behaviour: same USB
  descriptors, same wire protocol, same motion, same persisted format.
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
  firmware-core/           NEW: jiggler engine, flash codec, session policy
  firmware-rp2040/         renamed from crates/firmware, moved to Embassy
  firmware-nrf52840/       NEW, Embassy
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

- `jiggler.rs` moves here. It already takes time as a parameter and has no
  hardware dependency. The only change is that `update`'s time argument is
  documented as "milliseconds since boot, from `Instant`", since an `Instant`
  duration is now the caller's source rather than a raw timer read.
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

Under Embassy this is expressed with `Instant`, which cannot be compared to
zero by accident:

```rust
now.duration_since(boot).as_millis() < BOOT_GRACE_PERIOD_MS
```

Because `Instant` is a 64-bit tick count, the comparison is wrap-safe by
construction. This lives in `firmware-core` so both boards inherit it, and gets
a regression test using `MockDriver`.

### `firmware-rp2040`

`crates/firmware` renamed and moved onto Embassy. Changes:

- Imports from `firmware_core` instead of the local module.
- `embassy-rp` with `rp2040`, `time-driver`, `critical-section-impl`, and
  `boot2-w25q080` features. The boot2 stage is selected by a feature rather
  than the hand-written `#[link_section = ".boot2"]` static, but it is the same
  `W25Q080` bootloader the current code embeds.
- Flash persistence via `embassy_rp::flash::Flash` (blocking mode) over the
  existing `0x101F0000` config sector, using the shared codec. Verified by
  compilation that its erase/write/read signatures match the nRF path's shape.
  **`blocking_erase` performs the run-from-RAM sequence internally**, so the
  current hand-written `write_flash_in_ram`, the `Aligned256` buffers, and the
  `transmute` of the boot2 pointer are all deleted rather than ported.
- Grace-period logic now reads from `firmware-core` and uses `Instant`.
- `memory.x` keeps the current RP2040 layout; the `.boot2` section override is
  no longer needed because the boot2 feature emits it.

Everything else — clock tree, USB bus wiring, config sector address — is
unchanged in effect.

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

Runtime: `embassy-executor` with `platform-cortex-m` and `executor-thread`,
`embassy-time`, `embassy-nrf` (features `nrf52840`, `time-driver-rtc1`,
`gpiote`), `embassy-usb` (features `max-interface-count-4`,
`max-handler-count-4`), `cortex-m-rt`, `panic-halt`. The dependency graph and
the composite HID + CDC build for this target were both verified by
compilation.

**`embassy-nrf` does NOT supply a `critical-section` backend.** It calls
`critical_section::with` but leaves the implementation to the application: the
link fails on `_critical_section_1_0_acquire` until `cortex-m` is pulled in
with `critical-section-single-core`. (On RP2040, `embassy-rp`'s
`critical-section-impl` feature covers it.) Host tests likewise need
`critical-section` with `std` — confirmed by running a real test.

Board differences, all confined to wiring:

1. **The crystal must be started explicitly.** `embassy_nrf::init` defaults to
   `HfclkSource::Internal` ("hobby nrf52 boards … without external XTALs"), and
   USB needs the external 32 MHz crystal. Pass
   `Config { hfclk_source: HfclkSource::ExternalXtal, ..Default::default() }`
   to `embassy_nrf::init`, or start it by hand
   (`pac::CLOCK.tasks_hfclkstart()`). Without this, USB never enumerates.
   An earlier draft of this spec claimed Embassy handled it; that was wrong.
2. The nRF USB driver is generic over `VbusDetect`. nice!nano has no VBUS
   detect pin, so `SoftwareVbusDetect::new(true, true)` is used rather than the
   `HardwareVbusDetect` the DK examples show. This is the one nRF-specific
   decision the RP2040 path does not have.
3. Distinct USB strings and serial number, so the GUI can tell the boards
   apart and the product-name match is unambiguous.
4. No timer accumulator. `embassy-time`'s `Instant` is a `u64` tick count, so
   uptime is `Instant::now().duration_since(boot)` with no wrap handling.
5. Persistence via `embassy_nrf::nvmc::Nvmc` over the reserved page, using the
   shared codec. It implements `embedded-storage` `NorFlash`. Roughly 30 lines
   replace 90; the `unsafe` XIP sequence and the run-from-SRAM copy are both
   deleted rather than ported.

Identical and shared: the composite HID + CDC builder, the command dispatch
`match`, the host-connected / paused / testing state machine, and every motion
behaviour.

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

## Verification and timing

Ordered so that everything provable without hardware happens first, and the
board bring-up is a single pass at the end. Hardware is available for the final
section.

### The motion engine stays synchronous

`JigglerEngine::update(now_ms, force) -> Option<JiggleAction>` remains a pure
`u32`-millisecond function. Converting it to `async` would gain nothing — it
already has no I/O — and would cost host testability: the existing tests step
time by calling `update` with synthetic timestamps, which is faster and more
precise than driving an executor.

The async layer sits *above* it: a `Ticker` future produces ticks, the engine
computes an action, and the action is written to the HID endpoint. That
keeps the tested core unchanged and confines Embassy to the board crates.

One subtlety to handle explicitly: with a 50 ms minimum period and a 1 kHz
tick, the engine's `current_time_ms.wrapping_sub(last_move_ms) >= period`
comparison is fine, but `embassy-time` tick resolution must be configured so a
tick is never longer than the smallest period the engine can be asked to
honour. The current floor is 50 ms.

### Automated (no hardware)

- `cargo test` includes the 3 motion-engine tests that are currently skipped.
- Flash codec: round-trip, XOR-checksum rejection, corrupt-magic rejection,
  and short-buffer rejection. Covers both boards, since the codec is shared.
- Grace-period test driven by `MockDriver`: a boot older than the window is not
  paused, and a 3-hour advance does not wrap.
- `Instant` wrap-free uptime: asserted with `MockDriver` (verified working
  during the spike).
- `cargo xtask build-all` links both targets and enforces the nRF size ceiling.

Note on the host test harness: `embassy-time` with `mock-driver` needs
`critical-section` with the `std` feature in `dev-dependencies`. Confirmed by
running a real test; without it the link fails on
`__critical_section_1_0_acquire`.

### Manual on hardware (available)

Both boards are on hand, so this is a real gate rather than a checklist handed
over:

1. **RP2040 regression first.** Flash the rebuilt RP2040 firmware and confirm
   the existing behaviour is intact before touching the nRF path: USB
   enumerates, GUI connects, jiggle modes work, save-to-flash survives power
   cycle. This proves the Embassy port did not break the working board.
2. **nRF first boot.** Drag the UF2 onto `NICENANO`; the board reboots into the
   application rather than staying in the bootloader.
3. **nRF enumeration.** Host shows a HID mouse plus a CDC-ACM serial port.
   If not, check VTOR / MBR forward address (below) before anything else.
4. **GUI handshake** from the desktop app on the nRF board.
5. **nRF save-to-flash** survives a power cycle, and a subsequent UF2 flash of
   new firmware preserves the saved settings (this is what the
   `DFU_APP_DATA_RESERVED` placement buys).
6. **Grace period and disconnect-resume** on both boards.
7. Measure whether the async port changed jiggle cadence; the ticker interval
   is the only timing variable.

## Risks

| Risk | Mitigation |
| --- | --- |
| USB does not enumerate on nRF | Check VTOR / MBR forward address first (above); `SoftwareVbusDetect` is the likely second suspect |
| nRF image overflows the app region | `xtask build-all` asserts the size |
| Persisted config page collides with `.bss` | Page reserved in the linker script and asserted by the build |
| RP2040 regresses during the Embassy port | RP2040 hardware regression step runs before any nRF work; existing engine tests gate the core |
| Both time drivers enabled at once | Separate board crates make it impossible; recorded because it is a real failure the spike hit |
| Embassy version churn | Versions pinned; the composite HID + CDC spike is repeated as the first implementation step |
