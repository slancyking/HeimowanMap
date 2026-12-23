//! Mainland nostalgic CrossGate 3.0.0 adapter.

pub mod profile;
pub mod reader;
pub mod resources;
pub mod units;

pub use reader::{
    MainlandClassicAdapter, MainlandClassicSession, MAINLAND_CLASSIC_3000_ADAPTER,
    MAINLAND_CLASSIC_3000_ADAPTER_INFO,
};
