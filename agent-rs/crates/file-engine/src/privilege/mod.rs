//! Permission modes and elevated execution channels.
//!
//! - [`PermissionMode`] detection from `PATH` (Root `su` / Shizuku `rish`).
//! - [`RootChannel`]: persistent `su` interactive shell with marker-based
//!   request/response correlation and automatic crash restart.
//! - [`RishChannel`]: one-shot Shizuku `rish -c` execution.
//! - [`FsBackend`]: common filesystem abstraction implemented by [`LocalBackend`]
//!   and [`RootBackend`], so the upper layer can switch backends per path.

pub mod backend;
pub mod mode;
pub mod protocol;
pub mod rish;
pub mod root;

pub use backend::{FsBackend, LocalBackend};
pub use mode::{detect_local, which, PermissionDetection, PermissionMode};
pub use protocol::{b64_decode, b64_decode_str, b64_encode_str, shell_quote};
pub use rish::RishChannel;
pub use root::{ChannelResponse, RootBackend, RootChannel};
