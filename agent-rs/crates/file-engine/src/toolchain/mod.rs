//! APK / development toolchain: external CLI runner, environment detection,
//! pure-Rust APK inspection, JADX/Apktool pipelines and installed-app model.

pub mod apk_info;
pub mod apktool;
pub mod axml;
pub mod installed;
pub mod jadx;
pub mod runner;

pub use apk_info::{apk_info_via_aapt2, parse_apk, ApkInfo, SignInfo};
pub use apktool::{clone_package, parse_build_error, ApktoolPipeline, ErrorLocation};
pub use installed::{copy_apk_splits, InstalledAppInfo};
pub use jadx::{build_jadx_command, parse_jadx_progress, work_dir, JadxOpts, JadxProgress};
pub use runner::{install_hint, InstallHint, RunOutcome, ToolKind, ToolStatus, ToolchainRunner};
