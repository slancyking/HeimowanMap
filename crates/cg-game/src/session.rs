//! Login lifecycle tracking without depending on UI state.

use crate::identity::{format_display_name, Identity, MemoryIdentity};
use cg_core::Cell;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConnectionState {
    #[default]
    Stopped,
    WaitingForLogin,
    Online,
}

impl ConnectionState {
    pub fn from_title(title: &str) -> Self {
        let lower = title.to_ascii_lowercase();
        if lower.contains("map:") && lower.contains("name:") {
            Self::Online
        } else {
            Self::WaitingForLogin
        }
    }
}

pub struct PollInput<'a> {
    pub process_id: u32,
    pub title: &'a str,
    pub memory_identity: Option<&'a MemoryIdentity>,
    pub map_path: Option<&'a str>,
}

#[derive(Clone, Debug, Default)]
pub struct DetectionTracker {
    running: bool,
    selected_process_id: Option<u32>,
    connection: ConnectionState,
    identity: Identity,
    visible_map_path: Option<String>,
    last_map_path: Option<String>,
    target: Option<Cell>,
    selected_item: Option<String>,
}

impl DetectionTracker {
    pub fn start(&mut self, process_id: u32) {
        *self = Self {
            running: true,
            selected_process_id: Some(process_id),
            connection: ConnectionState::WaitingForLogin,
            ..Self::default()
        };
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn observe(&mut self, input: PollInput<'_>) {
        self.observe_with_memory_login(input, false);
    }

    /// 更新检测状态。
    ///
    /// 标准客户端在线时会在标题中提供 `Map:` 与 `Name:`；旧客户端在同一状态下
    /// 仍可能只显示 `Blue V.xxxx [线路]`。后者由调用方读取进程内存，并在确认
    /// 内存中的登录线路和角色名有效后把 `memory_login` 设为 true。
    pub fn observe_with_memory_login(&mut self, input: PollInput<'_>, memory_login: bool) {
        if !self.running || self.selected_process_id != Some(input.process_id) {
            return;
        }
        let title_online = ConnectionState::from_title(input.title) == ConnectionState::Online;
        if !title_online && !memory_login {
            self.connection = ConnectionState::WaitingForLogin;
            self.visible_map_path = None;
            return;
        }

        self.connection = ConnectionState::Online;
        self.identity = Identity::resolve(input.title, input.memory_identity);
        if let Some(map_path) = input.map_path.map(str::to_owned) {
            if self
                .last_map_path
                .as_ref()
                .is_some_and(|previous| previous != &map_path)
            {
                self.target = None;
                self.selected_item = None;
            }
            self.last_map_path = Some(map_path.clone());
            self.visible_map_path = Some(map_path);
        }
        // While the window is online, map id 0 is a transient battle/map-load
        // state. Keep the last valid scene visible until the next valid path.
    }

    pub fn set_target(&mut self, target: Option<Cell>) {
        if self.running {
            self.target = target;
        }
    }

    pub fn select_item(&mut self, key: Option<String>) {
        if self.running {
            self.selected_item = key;
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    pub fn selected_process_id(&self) -> Option<u32> {
        self.selected_process_id
    }

    pub fn connection(&self) -> ConnectionState {
        self.connection
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub fn display_name(&self) -> String {
        format_display_name(&self.identity.line_name, &self.identity.character_name)
    }

    pub fn visible_map_path(&self) -> Option<&str> {
        self.visible_map_path.as_deref()
    }

    pub fn last_map_path(&self) -> Option<&str> {
        self.last_map_path.as_deref()
    }

    pub fn target(&self) -> Option<Cell> {
        self.target
    }

    pub fn selected_item(&self) -> Option<&str> {
        self.selected_item.as_deref()
    }
}
