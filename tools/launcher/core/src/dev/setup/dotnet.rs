//! .NET for iOS: a .NET SDK of its own, the iOS workload (Linux added to the Mono toolchain manifests' hosts), the
//! startup hook and native shim the workload's MSBuild tasks need on Linux, and an Xcode.app stand-in over the Darwin
//! SDK, in $XDG_DATA_HOME/omarchy-apple-dev/dotnet.
use super::super::{data_dir, fork_dir, stream};
use super::{tc_command, Say};
use anyhow::Result;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    data_dir("dotnet")
}

/// `x86sim dev setup dotnet`
pub fn install(say: Say) -> Result<i32> {
    let mut c = tc_command("bash");
    c.arg(fork_dir().join("dotnet/setup.sh"));
    stream(c, say)
}
