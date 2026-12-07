# mouse-jiggler: agent instructions

USB mouse jiggler firmware for two boards (Waveshare RP2040-Zero, nice!nano nRF52840) plus an egui desktop GUI that configures it over a CDC serial port. Rust workspace, toolchain pinned in `rust-toolchain.toml`. Read only what the current task needs.

## Layout
- `crates/common`: `no_std` shared protocol (`JiggleConfig`, commands, telemetry). Used by firmware and GUI.
- `crates/firmware-core`: `no_std`, hardware-free engine (`jiggler`, `session`, `framing`, `codec`). Host-testable; all logic worth testing lives here.
- `crates/firmware-rp2040`, `crates/firmware-nrf52840`: Embassy board crates (USB composite HID + CDC, flash config store). Thin; only board wiring. nRF also has `src/bin/diag.rs`, a register-level hardware diagnostic (the only place `unsafe` is justified).
- `crates/desktop-gui`: `std` egui/eframe app (`serial_client.rs` talks to the device, `app.rs` is UI).
- `xtask`: host build orchestration and UF2 generation (`cargo xtask build-all`, `cargo xtask flash-nrf`).
- `docs/superpowers/specs/`: design spec (Embassy decision, dual-board design). `README.md`: build/flash instructions.
- `artifacts/` is gitignored output (UF2/hex/ELF); never commit it.

## Commands
```bash
cargo test --workspace                       # host tests (default-members exclude the firmware crates)
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo xtask build-all                        # builds both firmwares and emits UF2s
cargo build --release --locked -p firmware-rp2040 --target thumbv6m-none-eabi
cargo build --release --locked -p firmware-nrf52840 --target thumbv7em-none-eabihf
cargo run -p desktop-gui --release
(cd crates/desktop-gui && cargo packager --release --formats dmg)   # installer; needs cargo-packager
```
Firmware crates only build for their ARM target; plain `cargo build`/`cargo test` skips them (see `default-members`). Always build both boards after touching `common` or `firmware-core`.

## Project rules
- Lints are enforced workspace-wide: `unwrap`, `expect`, `panic`, `todo`, `dbg!` are denied outside tests; `unsafe_code` is `deny`. Don't add `#[allow]` to get around them.
- Keep logic in `firmware-core`/`common` with unit tests; board crates stay wiring-only. Time is injected (`u32` ms), no wall-clock reads in the engine.
- The flash config record format is frozen (`CONFIG_MAGIC`, `CONFIG_RECORD_LEN`); changing it invalidates settings stored on devices. The serial protocol must stay compatible between GUI and both firmwares.
- Boards enumerate with different USB identities (`identity.rs`); the GUI matches ports by descriptor and verifies with a handshake. Don't match by port name.
- nRF52840 uses the Adafruit UF2 bootloader with a SoftDevice/MBR: RAM starts after the MBR's reserved bytes and UF2s must be padded to the ghost-volume size (handled in `xtask`). Don't change `memory.x` or UF2 emission casually.
- No hardware is available to CI or to you: say clearly when a change is only compile/host-test verified versus tested on a real board.

## CI and releases
- `.github/workflows/ci.yml` runs on PRs and main; `.github/workflows/release.yml` runs on a `vX.Y.Z` tag (must equal `[workspace.package].version`) and publishes UF2s and installers. Pin third-party actions to commit SHAs. Installers are unsigned.
- The GUI binary is `mouse-jiggler-config`. Linux builds need the `x11`/`wayland` eframe features (set in `crates/desktop-gui/Cargo.toml`) and `libudev-dev`.

## Workflow
- Hard gate: new code has unit tests, new-code coverage at least 70% (GUI and firmware board crates are excluded in `.loops/config.json`), tests run with the race detector or equivalent. Never weaken or delete a test to get green.
- Remove code made unused by your change in the same change. Search the repo before adding a shared helper.
- Tickets go through `/loops:work <ticket>`; status `/loops:status`; report `/loops:report`. Repo rules here win over loops defaults (`loops run override ...` records the deviation).
- Use `offset`/`limit` for long files; whole-file Reads over 500 lines are denied by hooks.
