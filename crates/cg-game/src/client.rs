//! Compile-time adapter registry used by discovery and the host reader.

use cg_adapter_api::{capabilities_for, AdapterInfo, ClientAdapter, ResourceProfile};
use cg_core::ClientKind;

#[cfg(not(any(feature = "client-bluecg", feature = "client-classic-3000")))]
compile_error!("select at least one client feature for cg-game");

pub use cg_adapter_api::ClientCapabilities;

#[cfg(feature = "client-bluecg")]
static BLUECG_ADAPTER: cg_adapter_bluecg::BlueCgAdapter = cg_adapter_bluecg::BlueCgAdapter;

#[cfg(feature = "client-classic-3000")]
static MAINLAND_CLASSIC_ADAPTER: cg_adapter_mainland_classic::MainlandClassicAdapter =
    cg_adapter_mainland_classic::MainlandClassicAdapter;

/// Adapters linked into this artifact, in stable display order.
pub fn adapters() -> &'static [&'static dyn ClientAdapter] {
    #[cfg(all(feature = "client-bluecg", feature = "client-classic-3000"))]
    {
        static ADAPTERS: [&dyn ClientAdapter; 2] = [&BLUECG_ADAPTER, &MAINLAND_CLASSIC_ADAPTER];
        &ADAPTERS
    }
    #[cfg(all(feature = "client-bluecg", not(feature = "client-classic-3000")))]
    {
        static ADAPTERS: [&dyn ClientAdapter; 1] = [&BLUECG_ADAPTER];
        &ADAPTERS
    }
    #[cfg(all(not(feature = "client-bluecg"), feature = "client-classic-3000"))]
    {
        static ADAPTERS: [&dyn ClientAdapter; 1] = [&MAINLAND_CLASSIC_ADAPTER];
        &ADAPTERS
    }
}

pub fn adapter_for_client(client: ClientKind) -> Option<&'static dyn ClientAdapter> {
    adapters()
        .iter()
        .copied()
        .find(|adapter| adapter.info().client == client)
}

pub fn adapter_info(client: ClientKind) -> Option<AdapterInfo> {
    adapter_for_client(client).map(|adapter| adapter.info())
}

pub fn resource_profile(client: ClientKind) -> Option<ResourceProfile> {
    adapter_info(client).map(|info| info.resources)
}

pub fn capabilities(client: ClientKind) -> ClientCapabilities {
    adapter_info(client)
        .map(|info| info.capabilities)
        .unwrap_or_else(|| capabilities_for(client))
}

/// Maps a Win32 process basename by asking only the compiled adapters.
pub fn client_for_process_name(name: &str) -> Option<ClientKind> {
    adapters()
        .iter()
        .copied()
        .find(|adapter| adapter.matches_process_name(name))
        .map(|adapter| adapter.info().client)
}

pub fn available_clients() -> &'static [ClientKind] {
    #[cfg(all(feature = "client-bluecg", feature = "client-classic-3000"))]
    {
        &[ClientKind::BlueCg, ClientKind::MainlandClassic3000]
    }
    #[cfg(all(feature = "client-bluecg", not(feature = "client-classic-3000")))]
    {
        &[ClientKind::BlueCg]
    }
    #[cfg(all(not(feature = "client-bluecg"), feature = "client-classic-3000"))]
    {
        &[ClientKind::MainlandClassic3000]
    }
}

pub fn client_is_compiled(client: ClientKind) -> bool {
    available_clients().contains(&client)
}

pub fn build_profile_id() -> String {
    available_clients()
        .iter()
        .map(|client| client.id())
        .collect::<Vec<_>>()
        .join(",")
}
