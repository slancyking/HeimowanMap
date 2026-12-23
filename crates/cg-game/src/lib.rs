//! Host integration: discovers supported windows and owns a compiled adapter.

pub mod client;
pub mod game_reader;
pub mod session;
pub mod windows;

/// Compatibility re-exports for presentation and persistence crates. The
/// implementations live in the shared adapter contract crate.
pub mod entities {
    pub use cg_adapter_api::entities::*;
}

pub mod identity {
    pub use cg_adapter_api::identity::*;
}

pub mod map_locator {
    pub use cg_adapter_api::locator::*;
}

pub mod readonly_process {
    pub use cg_adapter_api::process::*;
}
