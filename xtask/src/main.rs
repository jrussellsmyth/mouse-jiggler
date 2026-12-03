use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

use xtask::uf2::{self, Segment, NRF52840_FAMILY_ID};

const RP_TARGET: &str = "thumbv6m-none-eabi";
const NRF_TARGET: &str = "thumbv7em-none-eabihf";

fn main() -> Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("build-all") => build_all(),
        Some("flash-nrf") => flash_nrf(),
        _ => {
            eprintln!("usage: cargo xtask <build-all|flash-nrf>");
            std::process::exit(2);
        }
    }
}

/// Where cargo put the build artifacts.
///
/// `CARGO_MANIFEST_DIR` is `<workspace>/xtask`, so its parent is the workspace
/// root; the fallback needs no error path because that layout is a Cargo
/// invariant for a workspace member.
fn target_dir() -> Result<PathBuf> {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return Ok(PathBuf::from(dir));
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .context("xtask is not a workspace member")?;
    Ok(root.join("target"))
}

fn build(package: &str, target: &str) -> Result<PathBuf> {
    build_bin(package, target, None)
}

/// Build one binary, or every binary of the package when `bin` is `None`.
///
/// `None` matters: `cargo build -p X` with an explicit `--bin` skips the
/// package's other binaries, and a broken second binary once went unnoticed
/// for that reason.
fn build_bin(package: &str, target: &str, bin: Option<&str>) -> Result<PathBuf> {
    let mut args = vec![
        "build",
        "--release",
        "--locked",
        "-p",
        package,
        "--target",
        target,
    ];
    if let Some(bin) = bin {
        args.extend(["--bin", bin]);
    }
    let status = Command::new(env!("CARGO"))
        .args(&args)
        .status()
        .with_context(|| format!("running cargo build for {package}"))?;
    if !status.success() {
        bail!("building {package} for {target} failed");
    }
    let elf = target_dir()?
        .join(target)
        .join("release")
        .join(bin.unwrap_or(package));
    if !elf.exists() {
        bail!("expected an ELF at {}", elf.display());
    }
    Ok(elf)
}

fn check_nrf_fits(elf: &Path) -> Result<()> {
    let bytes = std::fs::read(elf).with_context(|| format!("reading {}", elf.display()))?;
    let image = xtask::elf::read(&bytes)?;
    xtask::check_fits(&image, xtask::NRF_APP_END).map_err(|e| {
        anyhow::anyhow!(
            "nRF image does not fit the app region: {e}. The bootloader's \
             DFU_APP_DATA_RESERVED starts at {:#x}.",
            xtask::NRF_APP_END
        )
    })
}

fn build_all() -> Result<()> {
    let rp = build("firmware-rp2040", RP_TARGET)?;
    let nrf = build("firmware-nrf52840", NRF_TARGET)?;
    // The diagnostic is a second binary in the same package. `cargo build -p`
    // without `--bin` builds both; naming the real bin alone concealed a
    // link failure in the other one.
    let _diag = build_bin("firmware-nrf52840", NRF_TARGET, Some("diag"))?;
    check_nrf_fits(&nrf)?;
    println!("rp2040: {}", rp.display());
    println!(
        "nrf52840: {} (fits under {:#x})",
        nrf.display(),
        xtask::NRF_APP_END
    );
    Ok(())
}

fn flash_nrf() -> Result<()> {
    let elf = target_dir()?
        .join(NRF_TARGET)
        .join("release")
        .join("firmware-nrf52840");
    let bytes = std::fs::read(&elf).with_context(|| {
        format!(
            "reading {} (run `cargo xtask build-all` first)",
            elf.display()
        )
    })?;
    let image = xtask::elf::read(&bytes)?;
    xtask::check_fits(&image, xtask::NRF_APP_END)
        .map_err(|e| anyhow::anyhow!("refusing to convert an oversized image: {e}"))?;

    // One contiguous, 256-aligned flash image. Separate segments are merged
    // because sometimes they are not individually aligned (.data's load
    // address follows .rodata), and Adafruit's bootloader rejects the whole
    // file if any block address is not a multiple of 256.
    let merged = image
        .flash_image()
        .context("the image has no flash segments; refusing to write an empty UF2")?;
    let segments = [Segment {
        address: merged.address as u32,
        bytes: merged.bytes,
    }];
    // Padded to the ghost volume's fixed size: a shorter file cannot be
    // copied to the bootloader's drive at all (see NRF52840_GHOST_BLOCKS).
    let uf2_bytes = uf2::emit_sized(
        &segments,
        NRF52840_FAMILY_ID,
        Some(uf2::NRF52840_GHOST_BLOCKS),
    );

    let out = elf.with_extension("uf2");
    std::fs::write(&out, &uf2_bytes).with_context(|| format!("writing {}", out.display()))?;
    println!(
        "wrote {} ({} bytes, family {:#x}); copy it to the NICENANO volume",
        out.display(),
        uf2_bytes.len(),
        NRF52840_FAMILY_ID
    );
    Ok(())
}
