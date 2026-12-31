use cg_core::chinese::{ui_text, ChineseScript};
use cg_core::{Cell, ClientKind};
use cg_guide::{
    AnnotationKind, AnnotationSchemeOrigin, CoordinatePrecision, GatheringSkill, MarkerOrigin,
    RouteDirection, RouteStyle,
};
use cg_map::{MapPixels, MarkerKind, TeleportGroup, TerrainMap};
use cg_settings::UpdateSource;
use cg_tasks::{TaskDraft, TaskGuide};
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
    pub client: ClientKind,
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
    pub place: String,
    pub note: String,
    pub color: [u8; 3],
    pub icon_key: Option<String>,
    pub icon_path: Option<PathBuf>,
}

/// One gathering row listed for an offline/library map.  Range rows have no
/// single cell: they remain visible with their location text and notes, but
/// are never painted or highlighted as point markers.
#[derive(Clone, Debug)]
pub struct GatheringRecordView {
    pub key: String,
    pub item_id: String,
    pub name: String,
    pub level: u8,
    pub cell: Option<Cell>,
    pub precision: CoordinatePrecision,
    pub origin: MarkerOrigin,
    pub place: String,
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
    pub ground_items: Vec<NamedPoint>,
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
    pub level_label: String,
    pub aliases: Vec<String>,
    pub color: [u8; 3],
    pub icon_key: Option<String>,
    pub icon_path: Option<PathBuf>,
    pub special: bool,
    pub locations: Vec<GatheringLocationView>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatheringSourceView {
    pub title: String,
    pub url: String,
    pub attribution: String,
}

#[derive(Clone, Default)]
pub struct GatheringView {
    pub open: bool,
    pub skill: GatheringSkill,
    pub available_skills: Vec<GatheringSkill>,
    pub selected_item: Option<String>,
    pub items: Vec<GatheringItemView>,
    pub sources: Vec<GatheringSourceView>,
    pub message: Option<String>,
}

/// UI labels are defined once for each domain skill. Which subset is actually
/// shown comes from `GatheringView::available_skills`, which is derived from
/// the loaded client pack rather than from a hard-coded four-skill list.
pub fn gathering_skill_label(skill: GatheringSkill) -> &'static str {
    match skill {
        GatheringSkill::Mining => "挖掘",
        GatheringSkill::Hunting => "狩猎",
        GatheringSkill::Logging => "伐木",
        GatheringSkill::Cutting => "剪取",
    }
}

pub fn gathering_filter_options(
    available: &[GatheringSkill],
) -> Vec<(Option<GatheringSkill>, &'static str)> {
    let mut options = vec![(None, "全部")];
    options.extend(
        available
            .iter()
            .copied()
            .map(|skill| (Some(skill), gathering_skill_label(skill))),
    );
    options
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GatheringVisibility {
    pub mining: bool,
    pub hunting: bool,
    pub logging: bool,
    pub cutting: bool,
}

impl Default for GatheringVisibility {
    fn default() -> Self {
        Self {
            mining: true,
            hunting: true,
            logging: true,
            cutting: true,
        }
    }
}

impl GatheringVisibility {
    pub fn is_visible(self, skill: GatheringSkill) -> bool {
        match skill {
            GatheringSkill::Mining => self.mining,
            GatheringSkill::Hunting => self.hunting,
            GatheringSkill::Logging => self.logging,
            GatheringSkill::Cutting => self.cutting,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatheringAreaView {
    pub item_id: String,
    pub name: String,
    pub level_label: String,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LibrarySearchTarget {
    GatheringRecord(String),
    Annotation(String),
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
    pub search_target: Option<LibrarySearchTarget>,
}

/// A cross-map destination grouped from the bundled BlueCG gate graph.
/// `target_id == None` preserves the archive's one ambiguous-target row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapExitView {
    pub target_id: Option<i32>,
    pub target_catalog_id: Option<String>,
    pub target_name: String,
    pub cells: Vec<Cell>,
    pub caution: bool,
}

#[derive(Clone)]
pub struct OfflineMapView {
    pub id: String,
    pub map_key: String,
    pub name: String,
    pub category: String,
    pub scene: Arc<MapScene>,
    /// Every selected gathering row for this map, including range-only entries
    /// that cannot appear in `scene.gathering` because they have no cell.
    pub gathering_records: Vec<GatheringRecordView>,
    /// Active overlays drawn on the map.
    pub annotations: Vec<AnnotationView>,
    pub routes: Vec<MapRouteView>,
    /// Every scheme, including hidden ones, so a hidden layer remains editable.
    pub all_annotations: Vec<AnnotationView>,
    /// `None` means the bundled BlueCG graph is unavailable for this build or
    /// profile. `Some(empty)` means the map simply has no static cross-map row.
    pub static_exits: Option<Vec<MapExitView>>,
}

#[derive(Clone, Debug)]
pub struct AnnotationView {
    pub id: String,
    pub scheme_id: String,
    pub scheme_name: String,
    pub scheme_color: [u8; 3],
    pub kind: AnnotationKind,
    pub cell: Cell,
    pub name: String,
    pub note: String,
}

#[derive(Clone, Debug)]
pub struct MapRouteView {
    pub id: String,
    pub scheme_id: String,
    pub scheme_name: String,
    pub name: String,
    pub note: String,
    pub waypoints: Vec<Cell>,
    pub direction: RouteDirection,
    pub style: RouteStyle,
    pub visible: bool,
    pub accent: [u8; 3],
    pub editing: bool,
}

#[derive(Clone, Debug)]
pub struct AnnotationSchemeView {
    pub id: String,
    pub name: String,
    pub origin: AnnotationSchemeOrigin,
    /// Top-level package switch. Disabling it unloads every map in the scheme.
    pub active: bool,
    pub total_count: usize,
    pub total_routes: usize,
    /// Number of maps owned by this scheme.
    pub map_count: usize,
    /// Markers this scheme projects onto the map currently open in the library.
    pub current_map_count: usize,
    pub current_map_routes: usize,
    pub maps: Vec<AnnotationSchemeMapView>,
    pub color: [u8; 3],
}

#[derive(Clone, Debug)]
pub struct AnnotationSchemeMapView {
    pub map_key: String,
    pub map_id: Option<String>,
    pub name: String,
    pub marker_count: usize,
    pub route_count: usize,
    /// Child visibility retained while the parent scheme is unloaded.
    pub active: bool,
    pub is_current_map: bool,
}

#[derive(Clone, Debug)]
pub struct MarkerExportPlaintext {
    pub scheme_id: String,
    pub all_text: String,
    pub current_text: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct TaskView {
    pub open: bool,
    pub items: Vec<TaskListItemView>,
    pub expanded: Option<TaskDetailView>,
    pub editor: Option<TaskEditorView>,
    pub import_conflict: Option<TaskImportConflictView>,
    pub message: Option<String>,
    pub loading_issues: Vec<String>,
    pub pending_notice: Option<String>,
    pub library_dir: String,
    pub wiki_loading: bool,
    pub map_choices: Arc<Vec<TaskMapChoiceView>>,
}

#[derive(Clone, Debug)]
pub struct TaskMapChoiceView {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct TaskListItemView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub pinned: bool,
    pub completed: usize,
    pub total: usize,
}

#[derive(Clone, Debug)]
pub struct TaskDetailView {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub source_url: Option<String>,
    pub share_text: String,
    pub steps: Vec<TaskStepView>,
}

#[derive(Clone, Debug)]
pub struct TaskStepView {
    pub id: String,
    pub number: usize,
    pub title: String,
    pub instruction: String,
    pub optional: bool,
    pub state: TaskStepState,
    pub current: bool,
    pub targets: Vec<TaskTargetView>,
    pub branches: Vec<TaskBranchView>,
}

#[derive(Clone, Debug)]
pub struct TaskBranchView {
    pub id: String,
    pub label: String,
    pub instruction: String,
    pub targets: Vec<TaskTargetView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskStepState {
    Pending,
    Done,
    Skipped,
}

#[derive(Clone, Debug)]
pub struct TaskTargetView {
    pub id: String,
    pub label: String,
    pub map_name: String,
    pub coordinate: Option<(i32, i32)>,
    pub note: String,
    pub map_id: Option<String>,
    pub is_current_map: bool,
    /// Exact coordinate is on the current map and inside its loaded dimensions.
    pub can_navigate: bool,
    pub pending_on_this_map: bool,
    pub key: String,
}

#[derive(Clone, Debug)]
pub struct TaskEditorView {
    pub base_id: Option<String>,
    pub draft: TaskDraft,
    pub heading: String,
}

#[derive(Clone, Debug)]
pub struct TaskImportConflictView {
    pub incoming: TaskGuide,
    pub existing_title: String,
    pub same_content: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct AnnotationVisibility {
    pub npc: bool,
    pub gathering: bool,
    pub level_one_monster: bool,
    pub special_event: bool,
    pub location: bool,
}

impl Default for AnnotationVisibility {
    fn default() -> Self {
        Self {
            npc: true,
            gathering: true,
            level_one_monster: true,
            special_event: true,
            location: true,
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
            AnnotationKind::Location => self.location,
        }
    }
}

#[derive(Clone, Default)]
pub struct MapLibraryView {
    pub open: bool,
    pub server_content_available: bool,
    pub reveal_request: u64,
    pub query: String,
    pub results: Arc<Vec<LibraryMapView>>,
    pub selected: Option<OfflineMapView>,
    pub message: Option<String>,
    pub gathering_filter: Option<GatheringSkill>,
    pub package_status: Option<String>,
    pub annotation_schemes: Vec<AnnotationSchemeView>,
    pub selected_annotation_scheme: String,
    pub marker_export_plaintext: Option<MarkerExportPlaintext>,
    pub last_saved_route_id: Option<String>,
    pub route_save_revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum NpcFinderViewState {
    #[default]
    Hidden,
    Searching {
        target_name: String,
        paused: bool,
    },
    Found {
        target_name: String,
        matched_name: String,
        cell: Cell,
        matching_count: usize,
        in_sight: bool,
        map_available: bool,
        map_paused: bool,
        navigating: bool,
        remaining_steps: Option<usize>,
        direction: Option<&'static str>,
    },
    Acknowledged {
        target_name: String,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NpcFinderView {
    pub state: NpcFinderViewState,
    pub exact: bool,
    pub continuous: bool,
    pub sound_enabled: bool,
    pub available_names: Vec<String>,
}

impl NpcFinderView {
    pub fn target_name(&self) -> Option<&str> {
        match &self.state {
            NpcFinderViewState::Hidden => None,
            NpcFinderViewState::Searching { target_name, .. }
            | NpcFinderViewState::Found { target_name, .. }
            | NpcFinderViewState::Acknowledged { target_name } => Some(target_name),
        }
    }

    pub fn overlays_map(&self) -> bool {
        matches!(
            self.state,
            NpcFinderViewState::Searching { .. } | NpcFinderViewState::Found { .. }
        )
    }

    pub fn found_target(&self) -> Option<(Cell, bool, bool)> {
        match self.state {
            NpcFinderViewState::Found {
                cell,
                map_available,
                navigating,
                ..
            } => Some((cell, map_available, navigating)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ShareConfig {
    pub fallback_line: String,
}

#[derive(Clone, Default)]
pub struct ShareView {
    pub server: String,
    pub line: String,
    pub enabled: bool,
    pub connected: bool,
    pub status: String,
    pub stairs: Arc<std::collections::HashSet<Cell>>,
}

#[derive(Clone, Default)]
pub struct TrailView {
    pub recording: bool,
    pub hidden: bool,
    pub steps: usize,
    pub map_count: usize,
    pub segments: Arc<Vec<[Cell; 2]>>,
}

#[derive(Clone, Default)]
pub struct ViewModel {
    pub sharing: ShareView,
    pub version: String,
    pub product_name: String,
    pub windows: Vec<WindowChoice>,
    pub selected_process_id: Option<u32>,
    pub detection_running: bool,
    pub connection: ConnectionStatus,
    pub connection_detail: String,
    pub active_client: ClientKind,
    pub npc_supported: bool,
    pub ground_items_supported: bool,
    pub support_author_available: bool,
    pub elevation_available: bool,
    pub identity_display: String,
    pub map_name: String,
    pub map_path: Option<String>,
    pub player: Option<Cell>,
    pub scene: Option<Arc<MapScene>>,
    pub route: Option<RouteView>,
    pub selected_key: Option<String>,
    pub selected_cell: Option<Cell>,
    pub npc_visible: bool,
    pub ground_items_visible: bool,
    pub npc_finder: NpcFinderView,
    pub chinese_script: ChineseScript,
    pub follow_player: bool,
    pub stair_guidance: bool,
    pub sight_visible: bool,
    pub trail: TrailView,
    pub dark_mode: bool,
    pub top_most: bool,
    pub zoom: f32,
    pub cg_dir: Option<String>,
    pub status_error: Option<String>,
    pub gathering_visible: bool,
    pub gathering_visibility: GatheringVisibility,
    pub gathering_areas: Vec<GatheringAreaView>,
    pub gathering: GatheringView,
    pub library: MapLibraryView,
    pub tasks: TaskView,
    pub task_annotations: Vec<AnnotationView>,
    pub annotation_visibility: AnnotationVisibility,
    pub map_annotations: Vec<AnnotationView>,
    pub live_annotations: Vec<AnnotationView>,
    pub live_routes: Vec<MapRouteView>,
    pub update_status: String,
    pub update_progress: Option<f32>,
    pub update_progress_text: Option<String>,
    pub update_busy: bool,
    pub update_can_install: bool,
    pub startup_update: Option<String>,
    pub update_source: UpdateSource,
    pub update_route_text: String,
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
    SetSharing(Option<ShareConfig>),
    RefreshWindows,
    SelectWindow(u32),
    Start(u32),
    RelaunchElevated,
    Stop,
    SetNpcVisible(bool),
    SetGroundItemsVisible(bool),
    StartNpcFinder {
        name: String,
        exact: bool,
        continuous: bool,
    },
    DismissNpcFinder,
    StopNpcFinder,
    NavigateNpcFinder,
    SetNpcFinderSound(bool),
    SetChineseScript(ChineseScript),
    SetFollow(bool),
    SetStairGuidance(bool),
    SetSightVisible(bool),
    SetTrailRecording(bool),
    SetTrailVisible(bool),
    ClearCurrentTrail,
    SetGatheringVisible(bool),
    SetGatheringSkillVisible(GatheringSkill, bool),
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
    NavigateTaskCoordinate {
        guide_id: String,
        step_id: String,
        target_id: String,
        cell: Cell,
    },
    SetGameDirectory {
        client: ClientKind,
        directory: String,
    },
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
    ImportMarkerScheme(String),
    ImportMarkerSchemeText(String),
    ExportMarkerScheme {
        path: String,
        scheme_id: String,
        current_map_only: bool,
        package_name: String,
    },
    SelectAnnotationScheme(String),
    CreateAnnotationScheme {
        name: String,
    },
    RenameAnnotationScheme {
        id: String,
        name: String,
    },
    DeleteAnnotationScheme(String),
    SetAnnotationSchemeActive {
        scheme_id: String,
        active: bool,
    },
    SetAnnotationMapActive {
        scheme_id: String,
        map_key: String,
        active: bool,
    },
    SaveMapRoute {
        id: Option<String>,
        scheme_id: String,
        map_key: String,
        name: String,
        note: String,
        waypoints: Vec<Cell>,
        direction: RouteDirection,
        style: RouteStyle,
    },
    SetMapRouteVisible {
        id: String,
        visible: bool,
    },
    DeleteMapRoute(String),
    SetTasksOpen(bool),
    OpenTaskLibraryFolder,
    NewTask,
    EditTask(String),
    DeleteTask(String),
    CancelTaskEditor,
    SaveTaskDraft(TaskDraft),
    ImportTaskText(String),
    ImportWikiUrl(String),
    ResolveTaskImport {
        update_existing: bool,
    },
    PinTask(String),
    ExpandTask(String),
    CompleteTaskStep {
        guide_id: String,
        step_id: String,
    },
    SkipTaskStep {
        guide_id: String,
        step_id: String,
    },
    UndoTaskStep {
        guide_id: String,
        step_id: String,
    },
    RestartTask(String),
    SelectTaskStep {
        guide_id: String,
        step_id: String,
    },
    OpenTaskTargetMap {
        guide_id: String,
        step_id: String,
        target_id: String,
    },
    ConfirmPendingTaskTarget,
    AddAnnotation {
        scheme_id: String,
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
    SetUpdateSource(UpdateSource),
    DismissUpdatePrompt,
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

/// Returns the final file component for a runtime map path, supporting both
/// Windows and forward-slash forms even when rendered on another platform.
pub fn map_file_name(map_path: &str) -> Option<&str> {
    map_path
        .rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
}

/// Converts `map\0\1170.dat` (or a catalog id ending in the same file name)
/// into the short map number used by players.
pub fn map_file_stem_id(map_path: &str) -> Option<&str> {
    let name = map_file_name(map_path)?;
    let extension = name.get(name.len().saturating_sub(4)..)?;
    if extension.eq_ignore_ascii_case(".dat") && name.len() > 4 {
        Some(&name[..name.len() - 4])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gathering_filter_options_follow_the_profile_skill_subset() {
        assert_eq!(
            gathering_filter_options(&[
                GatheringSkill::Mining,
                GatheringSkill::Hunting,
                GatheringSkill::Logging,
                GatheringSkill::Cutting,
            ]),
            vec![
                (None, "全部"),
                (Some(GatheringSkill::Mining), "挖掘"),
                (Some(GatheringSkill::Hunting), "狩猎"),
                (Some(GatheringSkill::Logging), "伐木"),
                (Some(GatheringSkill::Cutting), "剪取"),
            ]
        );
        assert_eq!(
            gathering_filter_options(&[GatheringSkill::Mining, GatheringSkill::Logging]),
            vec![
                (None, "全部"),
                (Some(GatheringSkill::Mining), "挖掘"),
                (Some(GatheringSkill::Logging), "伐木"),
            ]
        );
    }

    #[test]
    fn npc_finder_view_distinguishes_hidden_and_visible_states() {
        let hidden = NpcFinderView::default();
        assert_eq!(hidden.target_name(), None);
        assert!(!hidden.continuous);
        assert!(!hidden.overlays_map());

        let searching = NpcFinderView {
            exact: false,
            continuous: true,
            state: NpcFinderViewState::Searching {
                target_name: "仓库管理员".into(),
                paused: false,
            },
            sound_enabled: true,
            available_names: vec!["仓库管理员".into()],
        };
        assert_eq!(searching.target_name(), Some("仓库管理员"));
        assert!(searching.overlays_map());

        let paused = NpcFinderView {
            exact: true,
            continuous: false,
            state: NpcFinderViewState::Found {
                target_name: "仓库管理员".into(),
                matched_name: "倉庫管理員".into(),
                cell: Cell::new(3, 4),
                matching_count: 1,
                in_sight: true,
                map_available: true,
                map_paused: true,
                navigating: false,
                remaining_steps: None,
                direction: None,
            },
            sound_enabled: true,
            available_names: Vec::new(),
        };
        assert!(matches!(
            paused.found_target(),
            Some((Cell { east: 3, south: 4 }, true, false))
        ));
    }
}
