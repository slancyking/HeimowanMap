//! BlueCG client adapter.

pub mod memory_layout;
pub mod npc;
pub mod profile_bluecg;
pub mod reader;
pub mod resources;

pub use reader::{BlueCgAdapter, BlueCgSession, BLUECG_ADAPTER, BLUECG_ADAPTER_INFO};
