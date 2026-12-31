//! Host-owned read-only session. Concrete decoding and memory layouts remain
//! inside the statically linked adapter selected at compilation time.

use crate::client::adapter_for_client;
pub use cg_adapter_api::GameSnapshot;
use cg_adapter_api::{AdapterInfo, ClientCapabilities, GameSession, ProcessError};
use cg_core::{Cell, ClientKind};

pub struct GameReader {
    session: Box<dyn GameSession>,
}

impl GameReader {
    pub fn open(process_id: u32, client: ClientKind) -> Result<Self, ProcessError> {
        let adapter = adapter_for_client(client).ok_or(ProcessError::UnsupportedClient)?;
        Ok(Self {
            session: adapter.open(process_id)?,
        })
    }

    pub fn read(&self, include_npcs: bool) -> GameSnapshot {
        self.session.read(include_npcs)
    }

    pub fn read_with_items(&self, include_npcs: bool, include_items: bool) -> GameSnapshot {
        self.session.read_with_items(include_npcs, include_items)
    }

    pub fn read_player_if_active(&self) -> Option<Cell> {
        self.session.read_player_if_active()
    }

    pub fn read_player_on_map(&self, expected: &str) -> Option<Cell> {
        self.session.read_player_on_map(expected)
    }

    pub fn client(&self) -> ClientKind {
        self.info().client
    }

    pub fn info(&self) -> AdapterInfo {
        self.session.info()
    }

    pub fn capabilities(&self) -> ClientCapabilities {
        self.info().capabilities
    }

    pub fn layout_debug(&self) -> String {
        self.session.layout_debug()
    }
}
