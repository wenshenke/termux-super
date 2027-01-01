//! External subprocess extension protocol and manager (design 6.2.3).

pub mod manager;
pub mod protocol;

pub use manager::{ExternalConfig, ExternalExtensionManager, ExternalStatus, ExternalStatusInfo};
pub use protocol::{EntrySpec, ExtensionManifest};
