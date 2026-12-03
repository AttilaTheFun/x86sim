//! The no-Xcode mode (`x86sim dev setup --mode no-xcode`): build files without Xcode.xip, a sysroot of link stubs
//! cut from an iPhone's (or Apple's public iOS update's) shared cache plus open-source headers, and the Swift standard
//! library and overlays built from source, in $XDG_DATA_HOME/omarchy-apple-dev/sdk-free.
use super::super::status::Piece;
use super::super::{data_dir, fork_dir, stream};
use super::{tc_command, Say};
use anyhow::Result;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    data_dir("sdk-free")
}

pub fn piece() -> Piece {
    let sr = home().join("iPhoneOS.sdk");
    let swift = home().join("swift/res/iphoneos/Foundation.swiftmodule").is_dir();
    match (sr.join("usr/lib/libSystem.tbd").is_file(), swift) {
        (true, true) => Piece::new("sysroot", "No-Xcode sysroot", "ok", format!("{} with the Swift modules", sr.display()), ""),
        (true, false) => Piece::new("sysroot", "No-Xcode sysroot", "warn", "link stubs and headers; the Swift modules are not built yet", "x86sim dev setup toolchain --mode no-xcode"),
        _ => Piece::new("sysroot", "No-Xcode sysroot", "missing", "not built yet (from a connected iPhone, or Apple's public iOS update)", "x86sim dev setup toolchain --mode no-xcode"),
    }
}

fn script(rel: &str, args: &[&str], say: Say) -> Result<i32> {
    let mut c = tc_command("bash");
    c.arg(fork_dir().join("sdk-free").join(rel)).args(args);
    stream(c, say)
}

/// The sysroot (link stubs, headers, linker toolset, actool)
pub fn setup(args: &[&str], say: Say) -> Result<i32> {
    script("setup.sh", args, say)
}

pub fn build_stdlib(say: Say) -> Result<()> {
    anyhow::ensure!(script("swift/build-stdlib.sh", &[], say)? == 0, "building the Swift standard library failed");
    Ok(())
}

pub fn overlays(say: Say) -> Result<()> {
    anyhow::ensure!(script("swift/overlays.sh", &[], say)? == 0, "building the Swift overlays failed");
    Ok(())
}
