# Mouse Jiggler & Egui Configuration Tool

A USB-HID Mouse Jiggler firmware for **Waveshare RP2040-Zero** and **nice!nano (nRF52840)** boards, with a cross-platform companion desktop GUI written in Rust using **egui**.

## Features

- **USB Composite Device**: Emulates a standard USB-HID mouse alongside a USB CDC-ACM virtual serial port for real-time control.
- **Configurable Motion Engines**:
  - **Random**: Pseudo-random cursor movements up to 400 px displacement, with an optional **Return to Home (RTH)** timer (in seconds) that tracks cumulative movement and returns the cursor to its exact starting coordinates, plus an optional **Click Home** left-click upon returning home.
  - **Gentle Nudge**: Alternating 2-pixel micro-steps with immediate return to origin.
  - **Circle**: Smooth 16-point circular trajectory with configurable **Diameter** (up to 400 px) and an optional **Click Home** left-click after each completed circular orbit.
- **Dynamic Interval & Scale**: Controllable movement interval (in milliseconds) and movement scale (Displacement / Diameter up to 400 pixels).
- **Cross-Platform GUI Controller**: Built with `egui` and `eframe` for macOS, Windows, and Linux. Automatically enumerates serial ports, shows device uptime & jiggle telemetry, and syncs settings.

---

## Download

Prebuilt firmware and installers are attached to each [GitHub release](https://github.com/jrussellsmyth/mouse-jiggler/releases):

- `mouse-jiggler-rp2040-<version>.uf2` for the Waveshare RP2040-Zero and `mouse-jiggler-nrf52840-<version>.uf2` for the nice!nano. See [Flashing](#3-flashing).
- **Config app:** `.dmg` (macOS, Apple silicon and Intel), setup `.exe` (Windows), `.deb` and `.AppImage` (Linux).

The installers are not code-signed yet. On macOS try to open the app once, then choose **Open Anyway** under System Settings > Privacy & Security; on Windows choose "More info", then "Run anyway" in SmartScreen. Check downloads against `SHA256SUMS`.

## Workspace Structure

- `crates/common`: `no_std`-compatible shared protocol, commands, and serial framing.
- `crates/firmware-core`: `no_std` shared jiggler motion engines, session policy, config codec, and CDC framing.
- `crates/firmware-rp2040`: `#![no_std]` Embassy RP2040 firmware targeting `thumbv6m-none-eabi`.
- `crates/firmware-nrf52840`: `#![no_std]` Embassy nRF52840 (nice!nano) firmware targeting `thumbv7em-none-eabihf`.
- `crates/desktop-gui`: `std` desktop GUI application using `egui`/`eframe` and `serialport`.
- `xtask`: host-side build orchestration and Adafruit-compatible nRF52840 UF2 generation.

---

## Building and Flashing

### 1. Prerequisites

Install the Rust embedded targets (Cortex-M0+ for RP2040, Cortex-M4F for nRF52840):
```bash
rustup target add thumbv6m-none-eabi thumbv7em-none-eabihf
```

For RP2040 UF2 conversion, install `elf2uf2-rs`:
```bash
cargo install elf2uf2-rs --locked
```

### 2. Building Firmware

Build both firmware targets and verify the nRF52840 image fits below `DFU_APP_DATA_RESERVED` (`0xEA000`):
```bash
cargo xtask build-all
```

Or build each board individually:
```bash
cargo build --release --locked --package firmware-rp2040 --target thumbv6m-none-eabi
cargo build --release --locked --package firmware-nrf52840 --target thumbv7em-none-eabihf
```

Convert to `.uf2`:
```bash
# RP2040:
elf2uf2-rs target/thumbv6m-none-eabi/release/firmware-rp2040 target/thumbv6m-none-eabi/release/firmware-rp2040.uf2

# nRF52840 (nice!nano, Adafruit UF2 bootloader):
cargo xtask flash-nrf
```

### 3. Flashing

#### RP2040-Zero
Put the board into bootloader mode by holding down the **BOOT** button while pressing/releasing **RESET** (or while plugging it into USB). The volume `RPI-RP2` will appear.

**Method A: Drag-and-drop or command line copy (Recommended on macOS)**
```bash
# macOS:
cp target/thumbv6m-none-eabi/release/firmware-rp2040.uf2 /Volumes/RPI-RP2/

# Linux:
cp target/thumbv6m-none-eabi/release/firmware-rp2040.uf2 /media/$USER/RPI-RP2/

# Windows (Command Prompt / PowerShell, assuming D: drive):
copy target\thumbv6m-none-eabi\release\firmware-rp2040.uf2 D:\
```
*Note: As soon as the `.uf2` file finishes copying, the board automatically reboots and runs the firmware, detaching the `RPI-RP2` drive.*

**Method B: Direct deploy via elf2uf2-rs**
```bash
elf2uf2-rs -d target/thumbv6m-none-eabi/release/firmware-rp2040
```
*(Note: On macOS, `elf2uf2-rs -d` can occasionally hang waiting for the OS volume mount lock. If that happens, press `Ctrl+C` and use Method A).*

#### nice!nano (nRF52840)
Double-tap **RESET** to enter the Adafruit UF2 bootloader (`NICENANO` volume), then copy the generated UF2:
```bash
# macOS (`cp -X` avoids Finder/extended-attribute copy error -36):
cp -X target/thumbv7em-none-eabihf/release/firmware-nrf52840.uf2 /Volumes/NICENANO/
```

### 4. Running the Desktop GUI

Run the cross-platform GUI application:
```bash
cargo run --package desktop-gui --release
```

- **15-Second Boot Grace Period**: When plugged in (or whenever you tap the hardware **RESET** button), the board enters a **15-second grace period** where mouse movements are paused. This gives you plenty of calm, stationary mouse time to launch and interact with the app.
- **Instant Auto-Connect**: The desktop GUI automatically detects and connects to the RP2040 serial port (`usbmodem...`) on startup.
- **Safe Configuration Mode**: Once connected to the GUI, the RP2040 firmware detects the configuration session and **keeps mouse jiggling paused** so you can comfortably move your mouse and configure options without interference. If the app disconnects or closes, the jiggler resumes normal operation automatically.
- **10-Second Test Button**: Click **"Test Jiggle (10s Demo)"** to temporarily run your selected motion settings for 10 seconds to preview the behavior before saving.
- **Apply & Save**: Click **Apply Settings** to send updated period/scale/mode, or **Save To Flash** to store them permanently.

## Releasing

CI (`.github/workflows/ci.yml`) runs fmt, clippy, tests, both firmware builds and a GUI build on macOS, Windows and Linux for every pull request and push to `main`.

To publish a release:

1. Bump `version` under `[workspace.package]` in `Cargo.toml`, run `cargo update --workspace` to refresh `Cargo.lock`, and commit both files. Merge the change to `main`.
2. Tag the merge commit and push the tag:
   ```bash
   git tag v0.2.0
   git push origin v0.2.0
   ```

`.github/workflows/release.yml` verifies the tag matches `Cargo.toml`, runs the tests, builds both UF2s and the installers, and creates the release with `SHA256SUMS`. Tags with a suffix (`v0.2.0-rc1`) are marked as pre-releases.

To build an installer locally (needs `cargo install cargo-packager --version 0.11.8 --locked`):

```bash
cd crates/desktop-gui
cargo packager --release --formats dmg   # or nsis (Windows), deb,appimage (Linux)
```

Output goes to `dist/` (gitignored).
