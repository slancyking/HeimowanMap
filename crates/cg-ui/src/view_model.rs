use cg_core::chinese::{ui_text, ChineseScript};
use cg_core::Cell;
use cg_guide::{AnnotationKind, CoordinatePrecision, GatheringSkill, MarkerOrigin};
use cg_map::{MapPixels, MarkerKind, TeleportGroup, TerrainMap};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ConnectionStatus {
    #[default]
    Stopped,
    WaitingForLogin,
    Online,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct WindowChoice {
    pub process_id: u32,
    pub display: String,
    pub native_title: String,
}

#[derive(Clone, Debug)]
pub struct NamedPoint {
    pub cell: Cell,
    pub name: String,
    pub key: String,
}

#[derive(Clone, Debug)]
pub struct StairPoint {
    pub cell: Cell,
    pub kind: MarkerKind,
}

#[derive(Clone, Debug)]
pub struct RouteView {
    pub path: Vec<Cell>,
    pub target: Cell,
    pub uses_unknown: bool,
    pub approximate: bool,
}

#[derive(Clone, Debug)]
pub struct GatheringPointView {
    pub key: String,
    pub item_id: String,
    pub name: String,
    pub level: u8,
    pub cell: Cell,
    pub precision: CoordinatePrecision,
    pub origin: MarkerOrigin,
    pub note: String,
    pub color: [u8; 3],
    pub icon_key: Option<String>,
    pub icon_path: Option<PathBuf>,
}

#[derive(Clone)]
pub struct MapScene {
    pub revision: u64,
    pub key: String,
    pub pixels: Arc<MapPixels>,
    pub terrain: Arc<TerrainMap>,
    pub stairs: Vec<StairPoint>,
    pub teleports: Vec<TeleportGroup>,
    pub npcs: Vec<NamedPoint>,
    pub clues: Vec<NamedPoint>,
    pub gathering: Vec<GatheringPointView>,
}

#[derive(Clone, Debug)]
pub struct GatheringLocationView {
    pub id: String,
    pub map_id: String,
    pub map_name: String,
    pub place: String,
    pub east: Option<i32>,
    pub south: Option<i32>,
    pub precision: CoordinatePrecision,
    pub note: String,
    pub source: String,
    pub origin: MarkerOrigin,
    pub is_current_map: bool,
    pub can_navigate: bool,
}

#[derive(Clone, Debug)]
pub struct GatheringItemView {
    pub id: String,
    pub name: String,
    pub level: u8,
    pub color: [u8; 3],
    pub icon_key: Option<String>,
    pub icon_path: Option<PathBuf>,
    pub special: bool,
    pub locations: Vec<GatheringLocationView>,
}

#[derive(Clone, Default)]
pub struct GatheringView {
    pub open: bool,
    pub skill: GatheringSkill,
    pub selected_item: Option<String>,
    pub items: Vec<GatheringItemView>,
    pub message: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LibraryMapView {
    pub id: String,
    pub name: String,
    pub category: String,
    pub region: String,
    pub relative_path: String,
    pub available: bool,
    pub gathering_count: usize,
    pub gathering_pins: usize,
    pub gathering_ranges: usize,
    pub annotation_matches: Vec<String>,
}

#[derive(Clone)]
pub struct OfflineMapView {
    pub id: String,
    pub map_key: String,
    pub name: String,
    pub category: String,
    pub scene: Arc<MapScene>,
    pub annotations: Vec<AnnotationView>,
}

#[derive(Clone, Debug)]
pub struct AnnotationView {
    pub id: String,
    pub kind: AnnotationKind,
    pub cell: Cell,
    pub name: String,
    pub note: String,
}

#[derive(Clone, Copy, Debug)]
pub struct AnnotationVisibility {
    pub npc: bool,
    pub gathering: bool,
    pub level_one_monster: bool,
    pub special_event: bool,
}

impl Default for AnnotationVisibility {
    fn default() -> Self {
        Self {
            npc: true,
            gathering: true,
            level_one_monster: true,
            special_event: true,
        }
    }
}

impl AnnotationVisibility {
    pub fn is_visible(self, kind: AnnotationKind) -> bool {
        match kind {
            AnnotationKind::Npc => self.npc,
            AnnotationKind::Gathering => self.gathering,
            AnnotationKind::LevelOneMonster => self.level_one_monster,
            AnnotationKind::SpecialEvent => self.special_event,
        }
    }
}

#[derive(Clone, Default)]
pub struct MapLibraryView {
    pub open: bool,
    pub query: String,
    pub results: Vec<LibraryMapView>,
    pub selected: Option<OfflineMapView>,
    pub message: Option<String>,
    pub gathering_filter: Option<GatheringSkill>,
    pub package_status: Option<String>,
}

#[derive(Clone, Default)]
pub struct ViewModel {
    pub version: String,
    pub windows: Vec<WindowChoice>,
    pub selected_process_id: Option<u32>,
    pub detection_running: bool,
    pub connection: ConnectionStatus,
    pub connection_detail: String,
    pub identity_display: String,
    pub map_name: String,
    pub map_path: Option<String>,
    pub player: Option<Cell>,
    pub scene: Option<Arc<MapScene>>,
    pub route: Option<RouteView>,
    pub selected_key: Option<String>,
    pub selected_cell: Option<Cell>,
    pub npc_visible: bool,
    pub chinese_script: ChineseScript,
    pub follow_player: bool,
    pub stair_guidance: bool,
    pub dark_mode: bool,
    pub top_most: bool,
    pub zoom: f32,
    pub cg_dir: Option<String>,
    pub status_error: Option<String>,
    pub gathering_visible: bool,
    pub gathering: GatheringView,
    pub library: MapLibraryView,
    pub annotation_visibility: AnnotationVisibility,
    pub map_annotations: Vec<AnnotationView>,
    pub live_annotations: Vec<AnnotationView>,
    pub update_status: String,
    pub update_progress: Option<f32>,
    pub update_progress_text: Option<String>,
    pub update_busy: bool,
    pub update_can_install: bool,
}

impl ViewModel {
    pub fn status_text(&self) -> String {
        let text = match &self.connection {
            ConnectionStatus::Stopped => "尚未开始检测",
            ConnectionStatus::WaitingForLogin => "等待登入",
            ConnectionStatus::Online => "已连接",
            ConnectionStatus::Error(_) => "连接异常",
        };
        ui_text(text, self.chinese_script)
    }
}

#[derive(Clone, Debug)]
pub enum UiAction {
    RefreshWindows,
    SelectWindow(u32),
    Start(u32),
    Stop,
    SetNpcVisible(bool),
    SetChineseScript(ChineseScript),
    SetFollow(bool),
    SetStairGuidance(bool),
    SetGatheringVisible(bool),
    SetDarkMode(bool),
    SetTopMost(bool),
    SetZoom(f32),
    Navigate(Cell),
    CancelNavigation,
    SelectItem {
        key: String,
        cell: Cell,
    },
    NavigateMarker {
        key: String,
        cell: Cell,
    },
    SetGameDirectory(String),
    SaveZoom {
        key: String,
        zoom: f32,
    },
    OpenLibrary,
    CloseLibrary,
    SearchLibrary(String),
    OpenLibraryMap(String),
    SetLibraryGatheringFilter(Option<GatheringSkill>),
    ExportMapPackage(String),
    ImportMapPackage(String),
    AddAnnotation {
        map_key: String,
        kind: AnnotationKind,
        cell: Cell,
        name: String,
        note: String,
    },
    UpdateAnnotation {
        id: String,
        kind: AnnotationKind,
        name: String,
        note: String,
    },
    DeleteAnnotation(String),
    SetAnnotationVisible(AnnotationKind, bool),
    CheckForUpdates,
    InstallUpdate,
    SetGatheringOpen(bool),
    SetGatheringSkill(GatheringSkill),
    SelectGatheringItem(Option<String>),
    NavigateGathering {
        location_id: String,
    },
}

pub fn direction_arrow(player: Cell, target: Cell) -> &'static str {
    const ARROWS: [&str; 8] = ["↘", "→", "↗", "↑", "↖", "←", "↙", "↓"];
    let delta_east = (target.east - player.east) as f32;
    let delta_south = (target.south - player.south) as f32;
    let degrees = delta_east.atan2(delta_south).to_degrees();
    let sector = (degrees / 45.0).round() as i32;
    ARROWS[(sector.rem_euclid(8)) as usize]
}
