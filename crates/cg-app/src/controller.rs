use crate::game_text::{display_text, display_ui_text};
use crate::local_maps::{gathering_points, migrate_legacy_data, GatheringNavError, GuideState};
use crate::map_package::shared_map_path;
use crate::map_source::{
    enrich_teleports_for_map, file_stamp, map_colors, merge_live_updates_into_imported,
    select_static_overlay_source, FileStamp, OverlayCache, OverlayCacheKey,
};
use crate::maze::MazeSample;
use crate::npc_finder::{FoundNpc, NpcFinder};
use crate::online::Online;
use crate::tasks::{ResolvedTaskMap, TaskState};
use crate::trail::WalkTrail;
use crate::update::{CheckOrigin, UpdateManager};
use cg_clues::chat_log::ChatLogReader;
use cg_clues::{find_farthest_excluding_arrival, ClueCache};
use cg_core::{Cell, ClientKind, CollisionMode};
use cg_game::client::{available_clients, capabilities as client_capabilities, resource_profile};
use cg_game::game_reader::{GameReader, GameSnapshot};
use cg_game::identity::{extract_line_name, format_display_name, Identity};
use cg_game::readonly_process::ProcessError;
use cg_game::session::{ConnectionState, DetectionTracker, PollInput};
use cg_game::windows::{bluecg_process_directory, list_game_windows_and_bluecg_pids, WindowInfo};
use cg_guide::{AnnotationKind, CoordinatePrecision, GatheringSkill, NavigationRejection};
use cg_map::{
    find_stairs, find_teleports, infer_collision_mode, CompositeMap, GraphicCatalog,
    GraphicCatalogCache, MapData, MapPixels, MarkerKind, TeleportGroup, TerrainMap,
};
use cg_route::{map_graph_id_from_key, RoutePlan, RoutePlanner, WorldMapGraph};
use cg_settings::{read_settings_without_writing, Settings, SettingsStore, WindowBounds};
use cg_ui::app::{DEFAULT_WINDOW_SIZE, MIN_WINDOW_SIZE, WINDOW_LAYOUT_VERSION};
use cg_ui::view_model::{
    AnnotationVisibility, ConnectionStatus, GatheringAreaView, GatheringVisibility, MapLibraryView,
    MapScene, NamedPoint, NpcFinderView, NpcFinderViewState, RouteView, StairPoint, UiAction,
    ViewModel, WindowChoice,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const ONLINE_TITLE_GRACE: Duration = Duration::from_millis(1500);
const FULL_POLL_INTERVAL: Duration = Duration::from_millis(500);
const PLAYER_POLL_INTERVAL: Duration = Duration::from_millis(50);
const ZOOM_SAVE_DELAY: Duration = Duration::from_millis(400);

#[derive(Debug, PartialEq, Eq)]
enum PollOutcome {
    Fresh,
    Transient,
    Unavailable,
}

fn clear_invalid_game_directories(settings: &mut Settings) -> bool {
    // Don't probe or remove saved paths for paused editions.
    let mut dirty = false;
    for &client in available_clients() {
        if settings
            .client_dir(client)
            .is_some_and(|dir| !client.matches_directory(dir))
        {
            settings.remove_client_dir(client);
            dirty = true;
        }
    }
    dirty
}

fn migrate_window_layout(settings: &mut Settings) -> bool {
    if settings.window_layout_version >= WINDOW_LAYOUT_VERSION {
        return false;
    }
    if let Some(bounds) = settings.window.as_mut() {
        bounds.width = bounds
            .width
            .clamp(MIN_WINDOW_SIZE[0] as u32, DEFAULT_WINDOW_SIZE[0] as u32);
        bounds.height = bounds
            .height
            .clamp(MIN_WINDOW_SIZE[1] as u32, DEFAULT_WINDOW_SIZE[1] as u32);
    }
    settings.window_layout_version = WINDOW_LAYOUT_VERSION;
    true
}

struct LoadedMap {
    key: String,
    client: ClientKind,
    pixels: Arc<MapPixels>,
    terrain: Arc<TerrainMap>,
    catalog: Option<Arc<GraphicCatalog>>,
    tile_fingerprint: u64,
    flags_fingerprint: u64,
    stairs: Vec<StairPoint>,
    teleports: Vec<TeleportGroup>,
    revision: u64,
    source_stamp: Option<FileStamp>,
    shared_stamp: Option<FileStamp>,
}

pub struct AppController {
    settings_store: SettingsStore,
    settings: Settings,
    windows: Vec<WindowInfo>,
    selected_process_id: Option<u32>,
    directory_process_id: Option<u32>,
    tracker: DetectionTracker,
    reader: Option<(u32, GameReader)>,
    catalog_cache: GraphicCatalogCache,
    loaded: Option<LoadedMap>,
    maze_sample: Option<MazeSample>,
    maze_wait: Option<crate::maze::SampleWait>,
    #[cfg(test)]
    map_file_reads: usize,
    online: Online,
    overlay_cache: OverlayCache,
    snapshot: GameSnapshot,
    trail: WalkTrail,
    npc_finder: NpcFinder,
    selected_npc: Option<FoundNpc>,
    route: Option<Arc<RoutePlan>>,
    route_key: Option<(Cell, Cell, u64)>,
    target_from_sharing: bool,
    selected_cell: Option<Cell>,
    current_zoom: f32,
    zoom_save_due: Option<Instant>,
    automatic_clue_disabled_maps: HashSet<String>,
    automatic_target: bool,
    arrival_map_path: Option<String>,
    arrival_cell: Option<Cell>,
    clue_reader: ChatLogReader,
    clue_initialized: bool,
    status_error: Option<String>,
    elevation_available: bool,
    last_connection_log: Option<ConnectionState>,
    last_memory_state: Option<(bool, bool)>,
    last_map_error_log: Option<String>,
    last_poll: Option<Instant>,
    last_player_poll: Option<Instant>,
    last_window_refresh: Option<Instant>,
    title_drop_started: Option<Instant>,
    scene_revision: u64,
    guide: GuideState,
    tasks: TaskState,
    task_map_choices_cache: RefCell<Option<(u64, Arc<Vec<cg_ui::view_model::TaskMapChoiceView>>)>>,
    update: UpdateManager,
}

impl AppController {
    fn selected_client(&self) -> Option<ClientKind> {
        let process_id = self.selected_process_id?;
        self.windows
            .iter()
            .find(|window| window.process_id == process_id)
            .map(|window| window.client)
    }

    fn active_client(&self) -> ClientKind {
        self.selected_client()
            .or_else(|| self.reader.as_ref().map(|(_, reader)| reader.client()))
            .unwrap_or_else(|| available_clients().first().copied().unwrap_or_default())
    }

    pub fn new() -> Self {
        log::info!(target: "heimowan_map::startup", "[控制器] 解析程序目录与设置路径");
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(Path::to_path_buf))
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let portable = exe_dir.join("settings.json");
        let app_data = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.clone());
        let fallback = portable.clone();
        let settings_store = SettingsStore::new(portable.clone(), fallback.clone());
        log::info!(
            target: "heimowan_map::startup",
            "[控制器] 设置={}，便携文件存在={}",
            portable.display(),
            settings_store.exists()
        );
        let mut dirty = false;
        let previous_fallbacks = [
            app_data.join("HeimowanMap").join("settings.json"),
            app_data.join("DamowanMap").join("settings.json"),
            app_data.join("WanwanMap").join("settings.json"),
        ];
        log::info!(target: "heimowan_map::startup", "[控制器] 读取设置：开始");
        let mut settings = if settings_store.exists() {
            settings_store.load()
        } else if let Some(previous) = previous_fallbacks.iter().find(|path| path.is_file()) {
            dirty = true;
            read_settings_without_writing(previous).unwrap_or_default()
        } else {
            Settings::default()
        };
        let detected_script = crate::system_locale::preferred_ui_script();
        if settings.apply_automatic_language(detected_script) {
            dirty = true;
        }
        log::info!(
            target: "heimowan_map::startup",
            "[界面] 语言偏好={:?}，系统识别={:?}，当前界面与游戏文字={:?}",
            settings.language_preference,
            detected_script,
            settings.game_text_script
        );
        if migrate_window_layout(&mut settings) {
            dirty = true;
            log::info!(
                target: "heimowan_map::startup",
                "[界面] 已应用紧凑主界面布局迁移 v{}",
                WINDOW_LAYOUT_VERSION
            );
        }
        if settings.migrate_client_directories() {
            dirty = true;
        }
        dirty |= clear_invalid_game_directories(&mut settings);
        log::info!(
            target: "heimowan_map::startup",
            "[控制器] 读取设置：完成，已配置游戏目录={}，线索数={}，内存地图缩放记录数={}",
            settings.client_dirs.len(),
            settings.clues.len(),
            settings.map_zooms.len()
        );
        let active_clues = ClueCache::from_records(settings.clues.clone()).records(unix_now());
        if active_clues != settings.clues {
            settings.clues = active_clues;
            dirty = true;
        }
        if dirty {
            log::info!(target: "heimowan_map::startup", "[控制器] 设置已迁移或修正，写回磁盘");
            if let Err(error) = settings_store.save(&settings) {
                log::warn!(target: "heimowan_map::startup", "[控制器] 写入便携设置失败：{error}");
            }
        }
        log::info!(target: "heimowan_map::startup", "[控制器] 枚举游戏窗口：开始");
        let (windows, bluecg_pids) = list_game_windows_and_bluecg_pids();
        log::info!(
            target: "heimowan_map::startup",
            "[控制器] 枚举游戏窗口：完成，共 {} 个",
            windows.len()
        );
        let autostart = requested_autostart_pid()
            .filter(|pid| windows.iter().any(|window| window.process_id == *pid));
        let selected_process_id =
            autostart.or_else(|| windows.first().map(|window| window.process_id));
        log::info!(target: "heimowan_map::startup", "[控制器] 载入指南与采集资料：开始");
        let legacy_data = app_data.join("HeimowanMap");
        if let Err(error) = migrate_legacy_data(&legacy_data, &exe_dir) {
            log::warn!(
                target: "heimowan_map::startup",
                "[控制器] 旧版地图与标记数据未能复制到程序目录：{error}"
            );
        }
        let guide = GuideState::load(exe_dir.clone());
        let tasks = TaskState::load_portable(&exe_dir, &legacy_data);
        log::info!(target: "heimowan_map::startup", "[控制器] 载入指南与采集资料：完成");
        let mut update = UpdateManager::new(
            env!("CARGO_PKG_VERSION"),
            available_clients().first().copied().unwrap_or_default(),
            exe_dir.clone(),
        );
        update.set_preference(settings.update_source);
        log::info!(target: "heimowan_map::startup", "[控制器] 初始化完成");
        let online = Online::from_settings(&settings);
        let mut controller = Self {
            settings_store,
            settings,
            windows,
            selected_process_id,
            directory_process_id: None,
            tracker: DetectionTracker::default(),
            reader: None,
            catalog_cache: GraphicCatalogCache::default(),
            loaded: None,
            maze_sample: None,
            maze_wait: None,
            #[cfg(test)]
            map_file_reads: 0,
            online,
            overlay_cache: OverlayCache::default(),
            snapshot: GameSnapshot::default(),
            trail: WalkTrail::default(),
            npc_finder: NpcFinder::default(),
            selected_npc: None,
            route: None,
            route_key: None,
            target_from_sharing: false,
            selected_cell: None,
            current_zoom: 1.0,
            zoom_save_due: None,
            automatic_clue_disabled_maps: HashSet::new(),
            automatic_target: false,
            arrival_map_path: None,
            arrival_cell: None,
            clue_reader: ChatLogReader::default(),
            clue_initialized: false,
            status_error: None,
            elevation_available: false,
            last_connection_log: None,
            last_memory_state: None,
            last_map_error_log: None,
            last_poll: None,
            last_player_poll: None,
            last_window_refresh: Some(Instant::now()),
            title_drop_started: None,
            scene_revision: 0,
            guide,
            tasks,
            task_map_choices_cache: RefCell::new(None),
            update,
        };
        controller.detect_bluecg_directory(&bluecg_pids, bluecg_process_directory);
        if let Some(process_id) = autostart {
            log::info!(
                target: "heimowan_map::startup",
                "[控制器] 接续管理员重启前的游戏窗口：pid={process_id}"
            );
            controller.apply(UiAction::Start(process_id));
        }
        controller
    }

    pub fn check_for_updates_at_startup(&mut self) {
        log::info!(target: "heimowan_map::startup", "[控制器] 启动后台更新检查");
        self.update.check_async(CheckOrigin::Startup);
    }

    pub fn poll_if_due(&mut self) {
        self.update.poll();
        self.guide.poll_package_export();
        self.guide.poll_package_import();
        self.poll_wiki_tasks();
        let now = Instant::now();
        self.save_zoom_if_due(now);
        if !self.tracker.is_running() {
            let refresh_due = self
                .last_window_refresh
                .is_none_or(|last| now.duration_since(last) >= Duration::from_secs(2));
            if refresh_due {
                self.refresh_windows();
                self.last_window_refresh = Some(now);
            }
            return;
        }
        let full_due = interval_due(self.last_poll, now, FULL_POLL_INTERVAL);
        if full_due {
            self.last_poll = Some(now);
            self.last_player_poll = Some(now);
            self.poll();
        } else if interval_due(self.last_player_poll, now, PLAYER_POLL_INTERVAL) {
            self.last_player_poll = Some(now);
            self.poll_player();
        }
        self.refresh_shared_layer();
    }

    fn refresh_shared_layer(&mut self) {
        if let Some(loaded) = &self.loaded {
            self.online.refresh(
                &loaded.pixels,
                &loaded.terrain,
                loaded.revision,
                self.settings.dark_mode,
                &mut self.scene_revision,
            );
        }
        // Resolve movement and any local or asynchronous layer change together.
        self.rebuild_route();
    }

    pub fn repaint_delay(&self) -> Duration {
        // Check for a freshly composed layer on the next frame. A slow network
        // alone never increases the idle repaint rate.
        if self.online.composing() {
            Duration::from_millis(16)
        } else if self.tracker.is_running()
            || self.update.is_installing()
            || self.guide.package_export_in_progress()
            || self.guide.package_import_in_progress()
            || self.tasks.wiki_loading()
        {
            Duration::from_millis(100)
        } else {
            Duration::from_secs(1)
        }
    }

    fn poll_wiki_tasks(&mut self) {
        let guide = &self.guide;
        self.tasks.poll_wiki(
            |name| {
                guide
                    .resolve_map_name(name)
                    .map(|(id, path, name)| ResolvedTaskMap { id, path, name })
            },
            unix_now(),
        );
    }

    pub fn exit_requested(&self) -> bool {
        self.update.exit_requested()
    }

    pub fn apply(&mut self, action: UiAction) {
        match action {
            UiAction::SetSharing(config) => {
                // A disconnect can remove the layer before the user switches sharing off.
                if self.target_from_sharing
                    && self
                        .tracker
                        .target()
                        .is_some_and(|cell| !self.online.locally_explored(cell))
                {
                    self.apply(UiAction::CancelNavigation);
                }
                self.target_from_sharing = false;
                self.maze_sample = None;
                self.online.configure(config);
                self.settings.sync_enabled = self.online.enabled();
                self.save_settings();
                self.rebuild_route();
                self.last_poll = None;
            }
            UiAction::RefreshWindows => {
                if !self.tracker.is_running() {
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[操作] 重新查找游戏窗口"
                    );
                    self.refresh_windows();
                }
            }
            UiAction::RelaunchElevated => {
                if self.elevation_available {
                    log::info!(target: "heimowan_map::runtime", "[操作] 请求以管理员身份重新启动");
                    if !relaunch_elevated(self.selected_process_id) {
                        self.status_error = Some(
                            "未能发起管理员权限请求；可以关闭本程序后右键选择“以管理员身份运行”"
                                .to_owned(),
                        );
                    }
                }
            }
            UiAction::SelectWindow(process_id) => {
                if !self.tracker.is_running() {
                    self.selected_process_id = Some(process_id);
                    self.last_window_refresh = None;
                    self.status_error = None;
                    self.elevation_available = false;
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[操作] 选择游戏窗口：pid={process_id}，标题={:?}",
                        self.window_title_for_log(process_id)
                    );
                }
            }
            UiAction::Start(process_id) => {
                self.flush_pending_zoom();
                self.title_drop_started = None;
                log::info!(
                    target: "heimowan_map::runtime",
                    "[操作] 点击开始检测：pid={process_id}，标题={:?}",
                    self.window_title_for_log(process_id)
                );
                self.selected_process_id = Some(process_id);
                self.trail = WalkTrail::default();
                self.npc_finder.reset_session();
                self.selected_npc = None;
                self.tracker.start(process_id);
                self.target_from_sharing = false;
                if self.online.enabled() {
                    self.online.pause("等待进入迷宫");
                }
                self.reader = None;
                self.snapshot = GameSnapshot::default();
                self.maze_sample = None;
                self.loaded = None;
                self.route = None;
                self.route_key = None;
                self.selected_cell = None;
                self.automatic_target = false;
                self.arrival_map_path = None;
                self.arrival_cell = None;
                self.status_error = None;
                self.elevation_available = false;
                self.last_connection_log = None;
                self.last_memory_state = None;
                self.last_map_error_log = None;
                self.last_poll = None;
                self.last_player_poll = None;
                self.last_window_refresh = None;
                self.clue_reader.reset();
                self.clue_initialized = false;
                self.poll();
                self.refresh_shared_layer();
            }
            UiAction::Stop => {
                self.flush_pending_zoom();
                self.title_drop_started = None;
                log::info!(
                    target: "heimowan_map::runtime",
                    "[操作] 点击停止检测：原 pid={:?}",
                    self.selected_process_id
                );
                self.tracker.stop();
                self.trail = WalkTrail::default();
                self.target_from_sharing = false;
                // Stop the session, including the transient fallback line, without opting out.
                self.online = Online::from_settings(&self.settings);
                self.npc_finder.reset_session();
                self.selected_npc = None;
                self.reader = None;
                self.snapshot = GameSnapshot::default();
                self.maze_sample = None;
                self.route = None;
                self.route_key = None;
                self.selected_cell = None;
                self.automatic_target = false;
                self.arrival_map_path = None;
                self.arrival_cell = None;
                self.status_error = None;
                self.elevation_available = false;
                self.last_connection_log = None;
                self.last_memory_state = None;
                self.last_map_error_log = None;
                self.last_player_poll = None;
                self.refresh_windows();
                self.last_window_refresh = Some(Instant::now());
            }
            UiAction::SetNpcVisible(visible) => {
                self.settings.npc_visible = visible;
                self.save_settings();
                self.last_poll = None;
            }
            UiAction::SetGroundItemsVisible(visible) => {
                self.settings.ground_items_visible = visible;
                if !visible {
                    self.snapshot.ground_items.clear();
                    if self
                        .tracker
                        .selected_item()
                        .is_some_and(|key| key.starts_with("ground-item:"))
                    {
                        self.apply(UiAction::CancelNavigation);
                    }
                }
                self.save_settings();
                self.last_poll = None;
            }
            UiAction::StartNpcFinder {
                name,
                exact,
                continuous,
            } => {
                if client_capabilities(self.active_client()).dynamic_npcs {
                    if let Some(path) = self.tracker.visible_map_path().map(str::to_owned) {
                        if self.npc_finder.start(&name, &path, exact, continuous) {
                            log::info!(
                                target: "heimowan_map::runtime",
                                "[操作] 开始寻找 NPC：完整匹配={exact}，持续寻找={continuous}，map={path:?}"
                            );
                            self.last_poll = None;
                        }
                    }
                }
            }
            UiAction::DismissNpcFinder => self.npc_finder.dismiss(),
            UiAction::StopNpcFinder => {
                self.npc_finder.reset_session();
                if self.following_npc() {
                    self.apply(UiAction::CancelNavigation);
                }
            }
            UiAction::NavigateNpcFinder => {
                if let Some(cell) = self.npc_finder.found().map(|found| found.cell) {
                    if self
                        .tracker
                        .visible_map_path()
                        .is_some_and(|path| self.npc_finder.map_matches(path))
                    {
                        self.start_npc_finder_navigation(cell);
                    }
                }
            }
            UiAction::SetNpcFinderSound(enabled) => {
                self.settings.npc_finder_sound = enabled;
                self.save_settings();
            }
            UiAction::SetChineseScript(script) => {
                self.settings.set_game_text_script(script);
                self.save_settings();
            }
            UiAction::SetFollow(follow) => {
                self.settings.follow_player = follow;
                self.save_settings();
            }
            UiAction::SetStairGuidance(enabled) => {
                self.settings.stair_guidance = enabled;
                self.save_settings();
            }
            UiAction::SetSightVisible(visible) => {
                self.settings.sight_visible = visible;
                self.save_settings();
            }
            UiAction::SetTrailRecording(recording) => {
                self.trail.interrupt();
                self.trail.recording = recording;
                if recording {
                    self.trail.hidden = false;
                    self.record_trail_position();
                }
            }
            UiAction::SetTrailVisible(visible) => self.trail.hidden = !visible,
            UiAction::ClearCurrentTrail => {
                self.trail.clear_current();
                self.record_trail_position();
            }
            UiAction::SetGatheringVisible(visible) => {
                self.settings.gathering_visible = visible;
                self.save_settings();
            }
            UiAction::SetGatheringSkillVisible(skill, visible) => {
                match skill {
                    GatheringSkill::Mining => self.settings.gathering_mining_visible = visible,
                    GatheringSkill::Hunting => self.settings.gathering_hunting_visible = visible,
                    GatheringSkill::Logging => self.settings.gathering_logging_visible = visible,
                    GatheringSkill::Cutting => self.settings.gathering_cutting_visible = visible,
                }
                self.save_settings();
            }
            UiAction::SetAnnotationVisible(kind, visible) => {
                match kind {
                    AnnotationKind::Npc => self.settings.annotation_npc_visible = visible,
                    AnnotationKind::Gathering => {
                        self.settings.annotation_gathering_visible = visible
                    }
                    AnnotationKind::LevelOneMonster => {
                        self.settings.annotation_monster_visible = visible
                    }
                    AnnotationKind::SpecialEvent => {
                        self.settings.annotation_event_visible = visible
                    }
                    AnnotationKind::Location => self.settings.annotation_location_visible = visible,
                }
                self.save_settings();
            }
            UiAction::CheckForUpdates => {
                self.update.check_async(CheckOrigin::Manual);
            }
            UiAction::SetUpdateSource(source) => {
                self.settings.update_source = source;
                self.save_settings();
                self.update.set_preference(source);
                self.update.check_async(CheckOrigin::Manual);
            }
            UiAction::DismissUpdatePrompt => self.update.dismiss_prompt(),
            UiAction::InstallUpdate => {
                self.update.install_available();
            }
            UiAction::SetDarkMode(dark) => {
                self.settings.dark_mode = dark;
                self.save_settings();
                self.recolor_loaded_map();
                self.refresh_shared_layer();
                self.guide.recolor_offline(dark);
            }
            UiAction::SetTopMost(top_most) => {
                self.settings.top_most = top_most;
                self.save_settings();
            }
            UiAction::SetZoom(zoom) => self.set_zoom(zoom, Instant::now()),
            UiAction::SaveZoom { key, zoom } => {
                let key = if key.contains('|') {
                    key
                } else {
                    map_setting_key(self.active_client(), &key)
                };
                self.settings.map_zooms.insert(key, zoom);
                self.save_settings();
            }
            UiAction::Navigate(cell) => {
                self.selected_npc = None;
                self.tracker.select_item(None);
                self.automatic_target = false;
                self.selected_cell = Some(cell);
                self.set_route_target(Some(cell));
                self.rebuild_route();
            }
            UiAction::NavigateMarker { key, cell } => {
                if key.starts_with("task:") {
                    let current_map_id = self
                        .tracker
                        .visible_map_path()
                        .and_then(|path| self.guide.map_id_for_path(path));
                    let current_bounds = self.visible_task_map_bounds();
                    let valid = self
                        .tasks
                        .task_annotations_in_bounds(current_map_id, current_bounds)
                        .iter()
                        .any(|target| target.id == key && target.cell == cell);
                    if !valid {
                        return;
                    }
                }
                log::info!(
                    target: "heimowan_map::runtime",
                    "[操作] 单击地图标记导航：key={key}，cell=({}, {})",
                    cell.east,
                    cell.south
                );
                self.navigate_marker(key, cell);
            }
            UiAction::NavigateTaskCoordinate {
                guide_id,
                step_id,
                target_id,
                cell,
            } => {
                let current_map_id = self
                    .tracker
                    .visible_map_path()
                    .and_then(|path| self.guide.map_id_for_path(path));
                let bounds = self.visible_task_map_bounds();
                let valid_map = bounds.is_some_and(|(width, height)| {
                    cell.east >= 0 && cell.south >= 0 && cell.east < width && cell.south < height
                });
                let valid_target = self
                    .tasks
                    .target(&guide_id, &step_id, &target_id)
                    .is_some_and(|target| {
                        target.cell == Some(cell)
                            && (target.map.map_id.is_none()
                                || target.map.map_id.as_deref() == current_map_id)
                    });
                if valid_map && valid_target {
                    let key = format!("task:{guide_id}:{step_id}:{target_id}");
                    self.automatic_target = false;
                    self.tracker.select_item(Some(key));
                    self.selected_cell = Some(cell);
                    self.set_route_target(Some(cell));
                    self.rebuild_route();
                }
            }
            UiAction::SelectItem { key, cell } => {
                if self.selected_marker_key() == Some(key.as_str()) {
                    self.selected_npc = None;
                    self.tracker.select_item(None);
                    self.set_route_target(None);
                    self.selected_cell = None;
                    self.route = None;
                    self.route_key = None;
                } else {
                    self.navigate_marker(key, cell);
                }
            }
            UiAction::CancelNavigation => {
                self.selected_npc = None;
                if self.automatic_target {
                    if let Some(path) = self.tracker.visible_map_path() {
                        self.automatic_clue_disabled_maps
                            .insert(path.to_ascii_lowercase());
                    }
                }
                self.automatic_target = false;
                self.tracker.select_item(None);
                self.set_route_target(None);
                self.selected_cell = None;
                self.route = None;
                self.route_key = None;
            }
            UiAction::SetGameDirectory { client, directory } => {
                if !cg_game::client::client_is_compiled(client) {
                    return;
                }
                let path = PathBuf::from(directory);
                if client.matches_directory(&path) {
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[操作] 设置游戏目录：client={}，路径={}",
                        client.id(),
                        path.display()
                    );
                    if client == ClientKind::BlueCg {
                        self.directory_process_id =
                            self.selected_process_id.or(self.directory_process_id);
                    }
                    self.apply_game_directory(client, path);
                    self.status_error = None;
                } else {
                    log::warn!(
                        target: "heimowan_map::runtime",
                        "[操作] 游戏目录无效：client={}，路径={}",
                        client.id(),
                        path.display()
                    );
                    self.status_error = Some(format!(
                        "所选文件夹不是有效的 {} 根目录，需要包含 {} 和 map 文件夹",
                        client.display_name(),
                        client.directory_executable()
                    ));
                }
            }
            UiAction::OpenLibrary => {
                self.guide.open_library();
            }
            UiAction::CloseLibrary => {
                self.guide.close_library();
            }
            UiAction::SearchLibrary(query) => {
                self.guide.set_library_query(query);
            }
            UiAction::OpenLibraryMap(map_id) => {
                let game_dir = self
                    .settings
                    .client_dir(self.guide.library_profile())
                    .map(Path::to_path_buf);
                if let Err(error) = self.guide.open_library_map(
                    &map_id,
                    game_dir.as_deref(),
                    self.settings.dark_mode,
                ) {
                    self.guide.open_library_error(error);
                }
            }
            UiAction::SetLibraryGatheringFilter(filter) => {
                self.guide.set_library_gathering_filter(filter);
            }
            UiAction::ExportMapPackage(path) => {
                self.guide.export_package(
                    Path::new(&path),
                    self.settings.client_dir(self.guide.library_profile()),
                    unix_now(),
                );
            }
            UiAction::ImportMapPackage(path) => {
                self.guide.import_package(Path::new(&path), unix_now());
            }
            UiAction::ImportMarkerScheme(path) => {
                self.guide
                    .import_marker_scheme(Path::new(&path), unix_now());
            }
            UiAction::ImportMarkerSchemeText(text) => {
                self.guide.import_marker_scheme_text(&text, unix_now());
            }
            UiAction::ExportMarkerScheme {
                path,
                scheme_id,
                current_map_only,
                package_name,
            } => {
                self.guide.export_marker_scheme(
                    Path::new(&path),
                    &scheme_id,
                    current_map_only,
                    &package_name,
                );
            }
            UiAction::SelectAnnotationScheme(id) => {
                if let Err(error) = self.guide.select_annotation_scheme(&id) {
                    self.guide.set_package_status(error);
                }
            }
            UiAction::CreateAnnotationScheme { name } => {
                match self.guide.create_annotation_scheme(&name, unix_now()) {
                    Ok(_) => self
                        .guide
                        .set_package_status("已新建标记方案，可向其中添加标记"),
                    Err(error) => self
                        .guide
                        .set_package_status(format!("新建标记方案失败：{error}")),
                }
            }
            UiAction::RenameAnnotationScheme { id, name } => {
                match self.guide.rename_annotation_scheme(&id, &name) {
                    Ok(()) => self.guide.set_package_status("已重命名标记方案"),
                    Err(error) => self
                        .guide
                        .set_package_status(format!("重命名标记方案失败：{error}")),
                }
            }
            UiAction::DeleteAnnotationScheme(id) => {
                match self.guide.delete_annotation_scheme(&id) {
                    Ok(()) => self.guide.set_package_status("已删除标记方案"),
                    Err(error) => self
                        .guide
                        .set_package_status(format!("删除标记方案失败：{error}")),
                }
            }
            UiAction::SetAnnotationSchemeActive { scheme_id, active } => {
                if let Err(error) = self.guide.set_annotation_scheme_active(&scheme_id, active) {
                    self.guide.set_package_status(error);
                }
            }
            UiAction::SetAnnotationMapActive {
                scheme_id,
                map_key,
                active,
            } => {
                if let Err(error) = self
                    .guide
                    .set_annotation_map_active(&scheme_id, &map_key, active)
                {
                    self.guide.set_package_status(error);
                }
            }
            UiAction::SaveMapRoute {
                id,
                scheme_id,
                map_key,
                name,
                note,
                waypoints,
                direction,
                style,
            } => {
                match self.guide.save_annotation_route(
                    id.as_deref(),
                    &scheme_id,
                    &map_key,
                    &name,
                    &note,
                    waypoints,
                    direction,
                    style,
                    unix_now(),
                ) {
                    Ok(_) => self
                        .guide
                        .set_package_status("路线已保存并启用，主地图中也会显示"),
                    Err(error) => self
                        .guide
                        .set_package_status(format!("保存路线失败：{error}")),
                }
            }
            UiAction::SetMapRouteVisible { id, visible } => {
                if let Err(error) = self.guide.set_route_visible(&id, visible) {
                    self.guide.set_package_status(error);
                }
            }
            UiAction::DeleteMapRoute(id) => {
                if let Err(error) = self.guide.delete_route(&id) {
                    self.guide.set_package_status(error);
                } else {
                    self.guide.set_package_status("已删除路线");
                }
            }
            UiAction::AddAnnotation {
                scheme_id,
                map_key,
                kind,
                cell,
                name,
                note,
            } => {
                if let Err(error) = self.guide.add_annotation(
                    &scheme_id,
                    &map_key,
                    kind,
                    cell,
                    &name,
                    &note,
                    unix_now(),
                ) {
                    self.guide
                        .set_package_status(format!("添加标注失败：{error}"));
                } else {
                    self.guide.set_package_status("已保存标注");
                }
            }
            UiAction::UpdateAnnotation {
                id,
                kind,
                name,
                note,
            } => {
                if let Err(error) =
                    self.guide
                        .update_annotation(&id, kind, &name, &note, unix_now())
                {
                    self.guide
                        .set_package_status(format!("修改标注失败：{error}"));
                } else {
                    self.guide.set_package_status("已更新标注");
                }
            }
            UiAction::DeleteAnnotation(id) => {
                if let Err(error) = self.guide.delete_annotation(&id) {
                    self.guide
                        .set_package_status(format!("删除标注失败：{error}"));
                } else {
                    self.guide.set_package_status("已删除标注");
                }
            }
            UiAction::SetTasksOpen(open) => {
                self.tasks.set_open(open);
            }
            UiAction::OpenTaskLibraryFolder => match self.tasks.ensure_library_dir() {
                Ok(path) => {
                    if let Err(error) = std::process::Command::new("explorer.exe")
                        .arg(&path)
                        .spawn()
                    {
                        self.tasks
                            .note(format!("无法打开任务文件夹：{error}（{}）", path.display()));
                    }
                }
                Err(error) => self.tasks.note(format!("无法创建任务文件夹：{error}")),
            },
            UiAction::NewTask => {
                self.tasks.set_open(true);
                self.tasks.new_task();
            }
            UiAction::EditTask(id) => {
                self.tasks.edit_task(&id);
            }
            UiAction::DeleteTask(id) => {
                self.tasks.delete_task(&id, unix_now());
            }
            UiAction::CancelTaskEditor => {
                self.tasks.cancel_edit();
            }
            UiAction::SaveTaskDraft(draft) => {
                self.tasks.save_draft(draft, unix_now());
            }
            UiAction::ImportTaskText(text) => {
                self.tasks.set_open(true);
                self.tasks.import_text(&text);
            }
            UiAction::ImportWikiUrl(url) => {
                self.tasks.set_open(true);
                self.tasks.start_wiki_import(&url, unix_now());
            }
            UiAction::ResolveTaskImport { update_existing } => {
                self.tasks.resolve_import(update_existing, unix_now());
            }
            UiAction::PinTask(id) => {
                self.tasks.pin_task(&id);
                self.clear_selected_task_navigation(&id);
            }
            UiAction::ExpandTask(id) => {
                self.tasks.expand_task(&id);
            }
            UiAction::CompleteTaskStep { guide_id, step_id } => {
                self.tasks.complete(&guide_id, &step_id, unix_now());
                if self
                    .tracker
                    .selected_item()
                    .is_some_and(|key| key.starts_with(&format!("task:{guide_id}:{step_id}:")))
                {
                    self.clear_task_navigation();
                }
            }
            UiAction::SkipTaskStep { guide_id, step_id } => {
                self.tasks.skip(&guide_id, &step_id, unix_now());
                if self
                    .tracker
                    .selected_item()
                    .is_some_and(|key| key.starts_with(&format!("task:{guide_id}:{step_id}:")))
                {
                    self.clear_task_navigation();
                }
            }
            UiAction::UndoTaskStep { guide_id, step_id } => {
                self.tasks.undo(&guide_id, &step_id, unix_now());
            }
            UiAction::RestartTask(id) => {
                self.tasks.restart(&id, unix_now());
                self.clear_selected_task_navigation(&id);
            }
            UiAction::SelectTaskStep { guide_id, step_id } => {
                self.tasks.select_step(&guide_id, &step_id, unix_now());
                self.clear_selected_task_navigation(&guide_id);
            }
            UiAction::OpenTaskTargetMap {
                guide_id,
                step_id,
                target_id,
            } => {
                if let Some(target) = self.tasks.target(&guide_id, &step_id, &target_id) {
                    if let (Some(map_id), Some(cell)) = (target.map.map_id, target.cell) {
                        self.tasks
                            .set_pending(cg_tasks::progress::PendingTaskTarget {
                                guide_id,
                                step_id,
                                target_id,
                                map_id: map_id.clone(),
                                east: cell.east,
                                south: cell.south,
                            });
                        if let Err(error) = self.guide.open_library_map(
                            &map_id,
                            self.settings.client_dir(ClientKind::BlueCg),
                            self.settings.dark_mode,
                        ) {
                            self.guide
                                .set_package_status(format!("目标地图暂时无法离线打开：{error}"));
                        }
                    }
                }
            }
            UiAction::ConfirmPendingTaskTarget => {
                if let Some(pending) = self.tasks.take_pending() {
                    let current_map_id = self
                        .tracker
                        .visible_map_path()
                        .and_then(|path| self.guide.map_id_for_path(path));
                    if current_map_id == Some(pending.map_id.as_str()) {
                        let cell = Cell::new(pending.east, pending.south);
                        let in_bounds = self.loaded.as_ref().is_some_and(|loaded| {
                            cell.east >= 0
                                && cell.south >= 0
                                && cell.east < loaded.terrain.width()
                                && cell.south < loaded.terrain.height()
                        });
                        if !in_bounds {
                            self.tasks.note("待处理坐标超出当前地图范围，未开始寻路");
                            return;
                        }
                        let key = format!(
                            "task:{}:{}:{}",
                            pending.guide_id, pending.step_id, pending.target_id
                        );
                        self.automatic_target = false;
                        self.tracker.select_item(Some(key));
                        self.selected_cell = Some(cell);
                        self.set_route_target(Some(cell));
                        self.rebuild_route();
                    }
                }
            }
            UiAction::SetGatheringOpen(open) => {
                self.guide.set_gathering_open(open);
            }
            UiAction::SetGatheringSkill(skill) => {
                self.guide.set_gathering_skill(skill);
            }
            UiAction::SelectGatheringItem(item_id) => {
                self.guide.select_gathering_item(item_id);
            }
            UiAction::NavigateGathering { location_id } => {
                self.apply_gathering_navigation(&location_id);
            }
        }
    }

    fn selected_marker_key(&self) -> Option<&str> {
        self.tracker
            .selected_item()
            .map(|key| key.strip_prefix("npc-finder:marker:").unwrap_or(key))
    }

    fn navigate_marker(&mut self, key: String, cell: Cell) {
        // Preserve the clickable marker key for list selection and toggling.
        let key = if key.starts_with("npc:") && self.npc_finder.visible_cell() == Some(cell) {
            format!("npc-finder:marker:{key}")
        } else {
            key
        };
        self.selected_npc = self
            .tracker
            .visible_map_path()
            .filter(|_| key.starts_with("npc:"))
            .and_then(|path| FoundNpc::at_marker(&self.snapshot.npcs, cell, path));
        self.set_marker_target(key, cell);
    }

    fn set_route_target(&mut self, target: Option<Cell>) {
        // Named NPCs, personal markers and task coordinates have independent sources.
        self.target_from_sharing = target.is_some_and(|cell| {
            self.tracker
                .selected_item()
                .is_none_or(|key| key.starts_with("stair:"))
                && self
                    .online
                    .layer
                    .as_ref()
                    .is_some_and(|layer| layer.shared(cell))
        });
        self.tracker.set_target(target);
    }

    fn set_marker_target(&mut self, key: String, cell: Cell) {
        self.automatic_target = false;
        self.tracker.select_item(Some(key));
        self.selected_cell = Some(cell);
        self.set_route_target(Some(cell));
        self.rebuild_route();
    }

    fn start_npc_finder_navigation(&mut self, cell: Cell) {
        self.navigate_marker(format!("npc-finder:{}:{}", cell.east, cell.south), cell);
    }

    fn following_npc(&self) -> bool {
        self.tracker
            .selected_item()
            .is_some_and(|key| key.starts_with("npc-finder:"))
            && self.tracker.target().is_some()
    }

    fn should_read_npcs(&self) -> bool {
        self.settings.npc_visible
            || self.npc_finder.target_name().is_some()
            || self.selected_npc.is_some()
    }

    fn refresh_selected_npc(&mut self) {
        let Some(npc) = self.selected_npc.as_mut() else {
            return;
        };
        if !self
            .tracker
            .selected_item()
            .is_some_and(|key| key.starts_with("npc:"))
            || self.tracker.target() != Some(npc.cell)
            || !self
                .tracker
                .visible_map_path()
                .is_some_and(|path| npc.on_map(path))
        {
            self.selected_npc = None;
            return;
        }
        npc.refresh_marker(&self.snapshot.npcs);
        let cell = npc.cell;
        if self.tracker.target() != Some(cell) {
            self.set_marker_target(format!("npc:{}:{}", cell.east, cell.south), cell);
        }
    }

    fn advance_npc_finder(&mut self) {
        let Some(path) = self.tracker.visible_map_path() else {
            return;
        };
        self.npc_finder.map_available(Some(path));
        // Only a live scene can confirm that a unit has disappeared.
        if !self.snapshot.npc_list_valid || self.snapshot.player.is_none() {
            return;
        }
        self.refresh_selected_npc();
        if self.npc_finder.target_name().is_none() {
            return;
        }
        let following = self.following_npc();
        let previous = self.npc_finder.visible_cell();
        let discovered = self
            .npc_finder
            .observe(&self.snapshot.npcs, self.snapshot.player);
        let Some(cell) = self.npc_finder.tracked_cell() else {
            if following {
                self.apply(UiAction::CancelNavigation);
            }
            return;
        };
        let current = self.npc_finder.visible_cell();
        let manual_route = !following && !self.automatic_target && self.tracker.target().is_some();
        let auto_navigate =
            discovered && !(self.npc_finder.preserves_manual_route() && manual_route);
        if discovered {
            log::info!(
                target: "heimowan_map::runtime",
                "[NPC 寻找] 已发现目标：cell=({}, {})，自动导航={auto_navigate}，匹配数量={}",
                cell.east,
                cell.south,
                self.npc_finder.found().map_or(0, |found| found.matching_count)
            );
        } else if previous.is_some() && current.is_none() {
            log::info!(target: "heimowan_map::runtime",
                "[NPC 寻找] 未识别到目标，保留最后坐标=({}, {})，跟随={following}",
                cell.east, cell.south);
        }
        if auto_navigate || (following && self.tracker.target() != Some(cell)) {
            self.start_npc_finder_navigation(cell);
        }
        if !discovered && previous != current && current.is_some() {
            log::info!(target: "heimowan_map::runtime",
                "[NPC 寻找] 位置更新：目标=({}, {})，跟随={following}，路线终点={:?}",
                cell.east, cell.south, self.route.as_ref().and_then(|route| route.path.last()));
        }
    }

    pub fn npc_finder_notification_serial(&self) -> u64 {
        self.npc_finder.notification_serial()
    }

    pub fn npc_finder_sound_enabled(&self) -> bool {
        self.settings.npc_finder_sound
    }

    fn visible_task_map_bounds(&self) -> Option<(i32, i32)> {
        let path = self.tracker.visible_map_path()?;
        let loaded = self.loaded.as_ref()?;
        (self.tracker.connection() == ConnectionState::Online
            && loaded.key.eq_ignore_ascii_case(path))
        .then(|| (loaded.terrain.width(), loaded.terrain.height()))
    }

    fn clear_task_navigation(&mut self) {
        self.automatic_target = false;
        self.tracker.select_item(None);
        self.set_route_target(None);
        self.selected_cell = None;
        self.route = None;
        self.route_key = None;
    }

    fn clear_selected_task_navigation(&mut self, guide_id: &str) {
        if self
            .tracker
            .selected_item()
            .is_some_and(|key| key.starts_with(&format!("task:{guide_id}:")))
        {
            self.clear_task_navigation();
        }
    }

    fn apply_gathering_navigation(&mut self, location_id: &str) {
        let current_map_id = self
            .tracker
            .visible_map_path()
            .and_then(|path| self.guide.map_id_for_path(path))
            .map(str::to_owned);
        match self
            .guide
            .gathering_navigation_target(location_id, current_map_id.as_deref())
        {
            Ok(cell) => self.start_local_gathering_navigation(location_id, cell),
            Err(error) => self.set_gathering_navigation_error(error),
        }
    }

    fn start_local_gathering_navigation(&mut self, location_id: &str, cell: Cell) {
        let in_bounds = self.loaded.as_ref().is_some_and(|loaded| {
            cell.east >= 0
                && cell.south >= 0
                && cell.east < loaded.terrain.width()
                && cell.south < loaded.terrain.height()
        });
        if !in_bounds {
            self.guide
                .set_gathering_message(Some("这条采集坐标超出当前地图范围，不能导航".to_owned()));
            return;
        }
        self.tracker.select_item(Some(location_id.to_owned()));
        self.automatic_target = false;
        self.selected_cell = Some(cell);
        self.set_route_target(Some(cell));
        self.rebuild_route();
        if self.route.is_none() {
            self.guide
                .set_gathering_message(Some("当前无法到达这个坐标，或角色位置尚未读取".to_owned()));
        } else {
            self.guide.set_gathering_message(None);
        }
    }

    fn set_gathering_navigation_error(&mut self, error: GatheringNavError) {
        let message = match error {
            GatheringNavError::NoCurrentMap => "请先开始检测并进入对应地图".to_owned(),
            GatheringNavError::Rejected { reason, location } => match reason {
                NavigationRejection::MissingLocation => "找不到这条采集坐标".to_owned(),
                NavigationRejection::DifferentMap => {
                    let place = location
                        .map(|(_, place, _)| place)
                        .filter(|place| !place.is_empty())
                        .unwrap_or_else(|| "另一张地图".to_owned());
                    format!("这个坐标位于另一张地图，需要先到达：{place}")
                }
                NavigationRejection::Imprecise => {
                    let detail = location
                        .and_then(|(_, _, precision)| {
                            (precision != CoordinatePrecision::Exact).then_some(match precision {
                                CoordinatePrecision::Nearby => "这是附近位置",
                                CoordinatePrecision::Area => "这是范围资料",
                                CoordinatePrecision::Exact => "",
                            })
                        })
                        .unwrap_or("资料精度不足");
                    format!("{detail}，只能查看，不能直接导航")
                }
                NavigationRejection::OutOfBounds => "这条采集坐标没有明确格子，不能导航".to_owned(),
            },
        };
        self.guide.set_gathering_message(Some(message));
    }

    pub fn top_most(&self) -> bool {
        self.settings.top_most
    }

    pub fn window_bounds(&self) -> Option<WindowBounds> {
        self.settings.window
    }

    pub fn set_window_bounds(&mut self, bounds: WindowBounds) {
        if bounds.width >= 320 && bounds.height >= 240 {
            self.settings.window = Some(bounds);
        }
    }

    pub fn flush_settings(&mut self) {
        self.save_settings();
    }

    fn set_zoom(&mut self, zoom: f32, now: Instant) {
        self.current_zoom = zoom.clamp(1.0, 16.0);
        if let Some(path) = self.tracker.visible_map_path() {
            let key = map_setting_key(self.active_client(), path);
            if self.settings.map_zooms.get(&key) != Some(&self.current_zoom) {
                self.settings.map_zooms.insert(key, self.current_zoom);
                self.zoom_save_due = Some(now + ZOOM_SAVE_DELAY);
            }
        }
    }

    fn save_zoom_if_due(&mut self, now: Instant) {
        if self.zoom_save_due.is_some_and(|due| now >= due) {
            self.save_settings();
        }
    }

    fn flush_pending_zoom(&mut self) {
        if self.zoom_save_due.is_some() {
            self.save_settings();
        }
    }

    pub fn window_title(&self) -> String {
        let product = self.ui_text(self.active_client().product_name());
        let title = format!("{product} v{}", env!("CARGO_PKG_VERSION"));
        match self.tracker.connection() {
            ConnectionState::Stopped => title,
            ConnectionState::Online => {
                let identity = self.game_text(&self.tracker.display_name());
                if identity.is_empty() {
                    format!("{title} · {}", self.ui_text("已连接"))
                } else {
                    format!("{title} · {identity}")
                }
            }
            ConnectionState::WaitingForLogin => {
                let dots = ".".repeat(
                    (SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|duration| duration.as_millis() / 500)
                        .unwrap_or(0)
                        % 3) as usize
                        + 1,
                );
                format!("{title} - {}{dots}", self.ui_text("离线中"))
            }
        }
    }

    fn npc_finder_view(&self) -> NpcFinderView {
        let mut available_names = Vec::new();
        for npc in &self.snapshot.npcs {
            let name = self.game_text(&npc.name);
            if !name.is_empty() && !available_names.contains(&name) {
                available_names.push(name);
            }
        }
        let state = if let Some(found) = self.npc_finder.found() {
            let visible_path = self.tracker.visible_map_path();
            let map_paused =
                self.tracker.connection() != ConnectionState::Online || visible_path.is_none();
            let map_available =
                !map_paused && visible_path.is_some_and(|path| self.npc_finder.map_matches(path));
            let navigating = map_available
                && self.following_npc()
                && self.tracker.target() == Some(found.cell)
                && self.route.is_some();
            NpcFinderViewState::Found {
                target_name: self.npc_finder.target_name().unwrap_or_default().to_owned(),
                matched_name: self.game_text(&found.name),
                cell: found.cell,
                matching_count: found.matching_count,
                in_sight: found.in_sight,
                map_available,
                map_paused,
                navigating,
                remaining_steps: navigating.then(|| {
                    self.route
                        .as_ref()
                        .map_or(0, |plan| plan.path.len().saturating_sub(1))
                }),
                direction: self
                    .snapshot
                    .player
                    .map(|player| cg_ui::view_model::direction_arrow(player, found.cell)),
            }
        } else if self.npc_finder.searching() {
            NpcFinderViewState::Searching {
                target_name: self.npc_finder.target_name().unwrap_or_default().to_owned(),
                paused: self.tracker.connection() != ConnectionState::Online
                    || self.tracker.visible_map_path().is_none(),
            }
        } else if let Some(target_name) = self.npc_finder.target_name() {
            NpcFinderViewState::Acknowledged {
                target_name: target_name.to_owned(),
            }
        } else {
            NpcFinderViewState::Hidden
        };
        NpcFinderView {
            state,
            exact: self.npc_finder.exact(),
            continuous: self.npc_finder.continuous(),
            sound_enabled: self.settings.npc_finder_sound,
            available_names,
        }
    }

    pub fn view_model(&self) -> ViewModel {
        let windows = self
            .windows
            .iter()
            .map(|window| {
                let display = if self.selected_process_id == Some(window.process_id)
                    && !self.tracker.display_name().is_empty()
                {
                    self.game_text(&self.tracker.display_name())
                } else {
                    let identity = Identity::resolve(&window.title, None);
                    let display =
                        format_display_name(&identity.line_name, &identity.character_name);
                    if display.is_empty() {
                        self.game_text(&window.title)
                    } else {
                        self.game_text(&display)
                    }
                };
                WindowChoice {
                    process_id: window.process_id,
                    display: format!("{} · {display}", window.client.short_name()),
                    native_title: self.game_text(&window.title),
                    client: window.client,
                }
            })
            .collect();

        let connection = match &self.status_error {
            Some(error) => ConnectionStatus::Error(self.ui_text(error)),
            None => match self.tracker.connection() {
                ConnectionState::Stopped => ConnectionStatus::Stopped,
                ConnectionState::WaitingForLogin => ConnectionStatus::WaitingForLogin,
                ConnectionState::Online => ConnectionStatus::Online,
            },
        };
        let visible_path = self.tracker.visible_map_path();
        let guide_profile = self.guide.library_profile();
        let profile_content_enabled = self.active_client() == guide_profile
            && self
                .loaded
                .as_ref()
                .is_none_or(|loaded| loaded.client == guide_profile);
        let bluecg_content_enabled = profile_content_enabled && guide_profile == ClientKind::BlueCg;
        let current_map_id = if profile_content_enabled {
            visible_path
                .and_then(|path| self.guide.map_id_for_path(path))
                .map(str::to_owned)
        } else {
            None
        };
        let gathering_visibility = GatheringVisibility {
            mining: self.settings.gathering_mining_visible,
            hunting: self.settings.gathering_hunting_visible,
            logging: self.settings.gathering_logging_visible,
            cutting: self.settings.gathering_cutting_visible,
        };
        let gathering_script = self.settings.game_text_script;
        let live_gathering = if self.settings.gathering_visible {
            current_map_id.as_deref().map_or_else(Vec::new, |map_id| {
                self.guide
                    .gathering()
                    .pack()
                    .available_skills()
                    .into_iter()
                    .filter(|skill| gathering_visibility.is_visible(*skill))
                    .flat_map(|skill| {
                        gathering_points(
                            self.guide.gathering(),
                            self.guide.data_dir(),
                            map_id,
                            Some(skill),
                            None,
                            gathering_script,
                        )
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        let gathering_areas = if self.settings.gathering_visible {
            current_map_id.as_deref().map_or_else(Vec::new, |map_id| {
                let library = self.guide.gathering();
                library
                    .pack()
                    .available_skills()
                    .into_iter()
                    .filter(|skill| gathering_visibility.is_visible(*skill))
                    .flat_map(|skill| library.pack().items_by_skill(skill))
                    .filter(|item| {
                        library
                            .locations_for_item(&item.id)
                            .into_iter()
                            .any(|location| {
                                location.precision == CoordinatePrecision::Area
                                    && location.map_id.eq_ignore_ascii_case(map_id)
                            })
                    })
                    .map(|item| GatheringAreaView {
                        item_id: item.id.clone(),
                        name: item.display_name(gathering_script),
                        level_label: if item.level_label.is_empty() {
                            item.level.to_string()
                        } else {
                            item.level_label.clone()
                        },
                        color: item.color,
                    })
                    .collect()
            })
        } else {
            Vec::new()
        };
        let visible_scene = visible_path.and_then(|path| {
            let loaded = self.loaded.as_ref()?;
            if !loaded.key.eq_ignore_ascii_case(path)
                || self.tracker.connection() != ConnectionState::Online
            {
                return None;
            }
            let now = unix_now();
            let clue_cache = ClueCache::from_records(self.settings.clues.clone());
            let clues = if bluecg_content_enabled {
                clue_cache
                    .for_source_map(path, now)
                    .into_iter()
                    .map(|clue| NamedPoint {
                        cell: Cell::new(clue.east, clue.south),
                        name: self.game_text(&clue.name),
                        key: clue_selection_key(&clue.name, clue.east, clue.south),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let npcs = if self.settings.npc_visible {
                self.snapshot
                    .npcs
                    .iter()
                    .map(|npc| NamedPoint {
                        cell: Cell::new(npc.east, npc.south),
                        name: self.game_text(&npc.name),
                        key: format!("npc:{}:{}", npc.east, npc.south),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let ground_items = if self.settings.ground_items_visible {
                self.snapshot
                    .ground_items
                    .iter()
                    .map(|item| NamedPoint {
                        cell: item.cell,
                        name: self.game_text(&item.name),
                        key: format!(
                            "ground-item:{}:{}:{}",
                            item.cell.east, item.cell.south, item.name
                        ),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let nearest_teleport_stone = self.snapshot.player.and_then(|player| {
                loaded
                    .stairs
                    .iter()
                    .filter(|point| point.kind == MarkerKind::TeleportStone)
                    .min_by_key(|point| {
                        let east = i64::from(point.cell.east) - i64::from(player.east);
                        let south = i64::from(point.cell.south) - i64::from(player.south);
                        (
                            east * east + south * south,
                            point.cell.south,
                            point.cell.east,
                        )
                    })
                    .map(|point| point.cell)
            });
            let mut stairs: Vec<StairPoint> = loaded
                .stairs
                .iter()
                .filter(|point| {
                    point.kind != MarkerKind::TeleportStone
                        || self.snapshot.player.is_none()
                        || Some(point.cell) == nearest_teleport_stone
                })
                .cloned()
                .collect();
            let layer = self.online.layer.as_ref();
            if let Some(layer) = layer {
                stairs.retain(|p| !layer.shared(p.cell));
                stairs.extend(layer.stairs.iter().cloned());
            }
            for portal in &self.snapshot.portals {
                let cell = Cell::new(portal.east, portal.south);
                if !stairs.iter().any(|point| point.cell == cell) {
                    stairs.push(StairPoint {
                        cell,
                        kind: MarkerKind::CaveEntrance,
                    });
                }
            }
            Some(Arc::new(MapScene {
                revision: layer.map_or(loaded.revision, |l| l.revision),
                key: loaded.key.clone(),
                pixels: Arc::clone(layer.map_or(&loaded.pixels, |l| &l.pixels)),
                terrain: Arc::clone(layer.map_or(&loaded.terrain, |l| &l.terrain)),
                stairs,
                teleports: loaded.teleports.clone(),
                npcs,
                ground_items,
                clues,
                gathering: if profile_content_enabled {
                    live_gathering.clone()
                } else {
                    Vec::new()
                },
            }))
        });
        let player = visible_scene.as_ref().and(self.snapshot.player);
        let route = self
            .route
            .as_deref()
            .filter(|_| visible_scene.is_some())
            .map(|plan| RouteView {
                path: plan.path.clone(),
                target: plan.path.last().copied().unwrap_or(Cell::new(0, 0)),
                uses_unknown: plan.uses_unknown,
                approximate: plan.approximate,
            });
        let gathering = self
            .guide
            .gathering_view(current_map_id.as_deref(), self.settings.game_text_script);
        let annotation_visibility = AnnotationVisibility {
            npc: self.settings.annotation_npc_visible,
            gathering: self.settings.annotation_gathering_visible,
            level_one_monster: self.settings.annotation_monster_visible,
            special_event: self.settings.annotation_event_visible,
            location: self.settings.annotation_location_visible,
        };
        let map_annotations = if bluecg_content_enabled && visible_scene.is_some() {
            visible_path
                .map(|path| self.guide.annotation_views(path))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut live_annotations: Vec<_> = map_annotations
            .iter()
            .filter(|annotation| annotation_visibility.is_visible(annotation.kind))
            .cloned()
            .collect();
        let live_routes = if bluecg_content_enabled && visible_scene.is_some() {
            visible_path
                .map(|path| self.guide.route_views(path))
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let task_bounds = visible_scene.as_ref().and(self.visible_task_map_bounds());
        let task_annotations = self
            .tasks
            .task_annotations_in_bounds(current_map_id.as_deref(), task_bounds);
        live_annotations.extend(task_annotations.iter().cloned());
        let mut tasks = self
            .tasks
            .view_with_bounds(current_map_id.as_deref(), task_bounds);
        if tasks.editor.is_some() {
            let revision = self.guide.catalog_revision();
            let needs_rebuild = self
                .task_map_choices_cache
                .borrow()
                .as_ref()
                .is_none_or(|(cached_revision, _)| *cached_revision != revision);
            if needs_rebuild {
                let choices = Arc::new(
                    self.guide
                        .known_map_choices()
                        .into_iter()
                        .map(|(id, name)| cg_ui::view_model::TaskMapChoiceView { id, name })
                        .collect(),
                );
                *self.task_map_choices_cache.borrow_mut() = Some((revision, choices));
            }
            tasks.map_choices = Arc::clone(
                &self
                    .task_map_choices_cache
                    .borrow()
                    .as_ref()
                    .expect("map choice cache was populated")
                    .1,
            );
        }
        let library_selected = if self.guide.library_open() {
            self.guide.offline_view(
                self.settings.gathering_visible,
                self.guide.library_gathering_filter(),
                self.settings.game_text_script,
            )
        } else {
            None
        };
        let annotation_schemes = self.guide.annotation_scheme_views(
            library_selected
                .as_ref()
                .map(|selected| selected.map_key.as_str()),
        );
        let library = MapLibraryView {
            open: self.guide.library_open(),
            server_content_available: !self.guide.gathering().pack().items().is_empty(),
            reveal_request: self.guide.library_reveal_request(),
            query: self.guide.library_query().to_owned(),
            results: if self.guide.library_open() {
                self.guide.library_results(
                    self.settings.client_dir(self.guide.library_profile()),
                    self.settings.game_text_script,
                )
            } else {
                Arc::new(Vec::new())
            },
            selected: library_selected,
            message: self
                .guide
                .library_message()
                .map(|message| self.ui_text(message)),
            gathering_filter: self.guide.library_gathering_filter(),
            package_status: self
                .guide
                .package_status()
                .map(|status| self.ui_text(status)),
            annotation_schemes,
            selected_annotation_scheme: self.guide.selected_annotation_scheme().to_owned(),
            marker_export_plaintext: self
                .guide
                .marker_export_plaintext(self.guide.selected_annotation_scheme()),
            last_saved_route_id: self.guide.last_saved_route_id().map(str::to_owned),
            route_save_revision: self.guide.route_save_revision(),
        };
        ViewModel {
            sharing: self.online.view(&self.sharing_line()),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            product_name: self.ui_text(self.active_client().product_name()),
            windows,
            selected_process_id: self.selected_process_id,
            detection_running: self.tracker.is_running(),
            connection,
            connection_detail: self
                .status_error
                .as_deref()
                .map(|error| self.ui_text(error))
                .unwrap_or_else(|| self.ui_text("只读检测运行中")),
            active_client: self.active_client(),
            npc_supported: client_capabilities(self.active_client()).dynamic_npcs,
            ground_items_supported: client_capabilities(self.active_client()).ground_items,
            support_author_available: client_capabilities(self.active_client()).author_support,
            elevation_available: self.elevation_available,
            identity_display: self.game_text(&self.tracker.display_name()),
            map_name: self.game_text(&self.snapshot.map_name),
            map_path: visible_path.map(str::to_owned),
            player,
            scene: visible_scene,
            route,
            selected_key: self.selected_marker_key().map(str::to_owned),
            selected_cell: self.selected_cell,
            npc_visible: self.settings.npc_visible,
            ground_items_visible: self.settings.ground_items_visible,
            npc_finder: self.npc_finder_view(),
            chinese_script: self.settings.game_text_script,
            follow_player: self.settings.follow_player,
            stair_guidance: self.settings.stair_guidance,
            sight_visible: self.settings.sight_visible,
            trail: self.trail.view(),
            gathering_visible: self.settings.gathering_visible,
            gathering_visibility,
            gathering_areas,
            dark_mode: self.settings.dark_mode,
            top_most: self.settings.top_most,
            zoom: self.current_zoom,
            cg_dir: self
                .settings
                .client_dir(self.active_client())
                .map(|path| path.display().to_string()),
            status_error: self
                .status_error
                .as_deref()
                .map(|error| self.ui_text(error)),
            gathering,
            library,
            tasks,
            task_annotations,
            annotation_visibility,
            map_annotations,
            live_annotations,
            live_routes,
            update_status: self.ui_text(&self.update.status_text()),
            update_progress: self.update.progress(),
            update_progress_text: self.update.progress_text(),
            update_busy: self.update.is_busy(),
            update_can_install: self.update.can_install(),
            startup_update: self.update.startup_prompt(),
            update_source: self.settings.update_source,
            update_route_text: self.ui_text(&self.update.route_summary()),
        }
    }

    fn sharing_line(&self) -> String {
        if self.tracker.connection() == ConnectionState::Online {
            return self.tracker.identity().line_name.clone();
        }
        // Preview the selected window before reading starts, without opening a process.
        self.windows
            .iter()
            .find(|w| Some(w.process_id) == self.selected_process_id)
            .map(|w| extract_line_name(&w.title, ""))
            .unwrap_or_default()
    }

    fn window_title_for_log(&self, process_id: u32) -> &str {
        self.windows
            .iter()
            .find(|window| window.process_id == process_id)
            .map(|window| window.title.as_str())
            .unwrap_or("<未找到对应窗口>")
    }

    fn note_connection(&mut self, detail: &str, title: Option<&str>) {
        let current = self.tracker.connection();
        if self.last_connection_log == Some(current) {
            return;
        }
        self.last_connection_log = Some(current);
        match current {
            ConnectionState::Stopped => {
                log::info!(target: "heimowan_map::runtime", "[连接] 已停止检测");
            }
            ConnectionState::WaitingForLogin => {
                log::info!(
                    target: "heimowan_map::runtime",
                    "[连接] 等待登录：{detail}；原始窗口标题={title:?}"
                );
            }
            ConnectionState::Online => {
                log::info!(
                    target: "heimowan_map::runtime",
                    "[连接] 已连接：{detail}；原始窗口标题={title:?}"
                );
            }
        }
    }

    fn note_map_error(&mut self, key: String, warning: bool, message: String) {
        if self.last_map_error_log.as_deref() == Some(key.as_str()) {
            return;
        }
        if warning {
            log::warn!(target: "heimowan_map::runtime", "{message}");
        } else {
            log::error!(target: "heimowan_map::runtime", "{message}");
        }
        self.last_map_error_log = Some(key);
    }

    fn poll(&mut self) {
        self.refresh_windows();
        self.poll_selected_window(Instant::now());
    }

    fn poll_selected_window(&mut self, now: Instant) {
        // A sample belongs to this read, never replay it as a second observation.
        self.maze_sample = None;
        let outcome = self.read_selected_window(now);
        if outcome == PollOutcome::Fresh {
            self.record_trail_position();
        } else if let Some(path) = self.tracker.visible_map_path() {
            // A map change can be known before the first valid player position.
            self.trail.observe(path, self.tracker.identity(), None);
        } else {
            self.trail.interrupt();
        }
        if outcome == PollOutcome::Unavailable && self.online.enabled() {
            self.online.pause("等待读取当前地图");
        }
    }

    fn read_selected_window(&mut self, now: Instant) -> PollOutcome {
        if !self.tracker.is_running() {
            return PollOutcome::Unavailable;
        }
        let Some(process_id) = self.selected_process_id else {
            return PollOutcome::Unavailable;
        };
        let active_client = self.active_client();
        let title = self
            .windows
            .iter()
            .find(|window| window.process_id == process_id)
            .map(|window| window.title.clone())
            .unwrap_or_default();
        let title_online = ConnectionState::from_title(&title) == ConnectionState::Online;
        let was_online = self.tracker.connection() == ConnectionState::Online;

        if title.is_empty() {
            if should_hold_title_drop(was_online, &mut self.title_drop_started, now) {
                return PollOutcome::Transient;
            }
            self.title_drop_started = None;
            self.status_error = None;
            self.tracker.observe(PollInput {
                process_id,
                title: &title,
                memory_identity: None,
                map_path: None,
            });
            self.note_connection("等待角色登录：所选游戏窗口已不在窗口列表中", Some(&title));
            self.route = None;
            self.route_key = None;
            return PollOutcome::Unavailable;
        }

        if self.reader.as_ref().map(|(pid, _)| *pid) != Some(process_id) {
            match GameReader::open(process_id, active_client) {
                Ok(reader) => {
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[游戏] 打开进程成功：pid={process_id}，客户端={}，能力={:?}，内存布局={:?}",
                        reader.client().id(),
                        reader.capabilities(),
                        reader.layout_debug()
                    );
                    self.reader = Some((process_id, reader));
                    self.elevation_available = false;
                }
                Err(error) => {
                    let access_denied = matches!(error, ProcessError::AccessDenied);
                    self.elevation_available = access_denied;
                    if self.last_memory_state != Some((false, false)) {
                        log::error!(
                            target: "heimowan_map::runtime",
                            "[游戏] 打开进程失败：pid={process_id}，错误={error}，系统错误={:?}",
                            std::io::Error::last_os_error()
                        );
                        self.last_memory_state = Some((false, false));
                    }
                    self.status_error = Some(if access_denied {
                        format!(
                            "无法打开{}游戏进程：权限不足，可点击“管理员重启”",
                            active_client.display_name()
                        )
                    } else {
                        format!("无法打开{}游戏进程：{error}", active_client.display_name())
                    });
                    return PollOutcome::Unavailable;
                }
            }
        }
        self.status_error = None;
        let Some((_, reader)) = self.reader.as_ref() else {
            return PollOutcome::Unavailable;
        };
        let mut snapshot =
            reader.read_with_items(self.should_read_npcs(), self.settings.ground_items_visible);
        let raw_map_path = snapshot.map_path.clone();
        let title_line_name = extract_line_name(&title, "");
        let memory_line_name = snapshot.memory_identity.line_name.trim();
        let memory_character_name = snapshot.memory_identity.character_name.trim();
        let login_line_ready = !memory_line_name.is_empty() || !title_line_name.trim().is_empty();
        let memory_login_ready = login_line_ready && !memory_character_name.is_empty();
        let memory_map_ready = snapshot.map_path.is_some() && snapshot.player.is_some();
        let memory_state = (memory_login_ready, memory_map_ready);
        if self.last_memory_state != Some(memory_state) {
            self.last_memory_state = Some(memory_state);
            match memory_state {
                (true, true) => log::info!(
                    target: "heimowan_map::runtime",
                    "[游戏] 内存登录状态完整：pid={process_id}，内存线路={memory_line_name:?}，标题线路={title_line_name:?}，角色名={memory_character_name:?}，地图路径={:?}，地图名={:?}，角色坐标={:?}",
                    snapshot.map_path,
                    snapshot.map_name,
                    snapshot.player
                ),
                (true, false) => log::info!(
                    target: "heimowan_map::runtime",
                    "[游戏] 内存登录身份已就绪，但地图路径或角色坐标暂未完整：pid={process_id}，内存线路={memory_line_name:?}，标题线路={title_line_name:?}，角色名={memory_character_name:?}，地图路径={:?}，地图名={:?}，角色坐标={:?}",
                    snapshot.map_path,
                    snapshot.map_name,
                    snapshot.player
                ),
                (false, true) => log::warn!(
                    target: "heimowan_map::runtime",
                    "[游戏] 已读到地图路径和角色坐标，但尚未取得完整登录身份（线路或角色名）；旧标题客户端暂不判定为在线。pid={process_id}，内存线路={memory_line_name:?}，标题线路={title_line_name:?}，角色名={memory_character_name:?}，地图路径={:?}，地图名={:?}，角色坐标={:?}",
                    snapshot.map_path,
                    snapshot.map_name,
                    snapshot.player
                ),
                (false, false) => log::warn!(
                    target: "heimowan_map::runtime",
                    "[游戏] 进程已打开，但未读到登录线路、角色名或完整地图状态；可能仍在登录/读图、客户端版本不同或内存布局不匹配。pid={process_id}，内存线路={memory_line_name:?}，标题线路={title_line_name:?}，角色名={memory_character_name:?}，地图路径={:?}，地图名={:?}，角色坐标={:?}",
                    snapshot.map_path,
                    snapshot.map_name,
                    snapshot.player
                ),
            }
        }

        // 旧客户端在线后仍只显示 “Blue V.xxxx [线路]”，不会在标题里提供
        // Map:/Name:。此时改用内存中的登录身份判断：角色名必须可读，线路名
        // 可来自内存或旧标题的 [线路]。地图路径与坐标独立加载，允许稍晚就绪。
        let login_missing = !title_online && !memory_login_ready;
        if login_missing || !memory_map_ready {
            // Only bridge gaps in the current session. A known change of identity,
            // world or floor must never inherit the previous connection.
            let identity = Identity::resolve(&title, Some(&snapshot.memory_identity));
            let same_scope =
                self.can_hold_read_gap(active_client, &identity, raw_map_path.as_deref());
            if should_hold_title_drop(was_online && same_scope, &mut self.title_drop_started, now) {
                return PollOutcome::Transient;
            }
        } else {
            self.title_drop_started = None;
        }
        if login_missing {
            self.title_drop_started = None;
            self.tracker.observe_with_memory_login(
                PollInput {
                    process_id,
                    title: &title,
                    memory_identity: Some(&snapshot.memory_identity),
                    map_path: snapshot.map_path.as_deref(),
                },
                false,
            );
            self.note_connection(
                "等待角色登录：标题为旧格式，且内存中尚未读到登录线路与角色名",
                Some(&title),
            );
            self.route = None;
            self.route_key = None;
            return PollOutcome::Unavailable;
        }

        if snapshot.map_path.is_none() && self.snapshot.map_path.is_some() {
            snapshot.map_path = self.snapshot.map_path.clone();
            snapshot.map_name = self.snapshot.map_name.clone();
            snapshot.player = self.snapshot.player;
            snapshot.portals = self.snapshot.portals.clone();
            snapshot.npcs = self.snapshot.npcs.clone();
            snapshot.ground_items = self.snapshot.ground_items.clone();
            snapshot.npc_list_valid = false;
            snapshot.collision_mode = self.snapshot.collision_mode;
        }
        self.tracker.observe_with_memory_login(
            PollInput {
                process_id,
                title: &title,
                memory_identity: Some(&snapshot.memory_identity),
                map_path: snapshot.map_path.as_deref(),
            },
            memory_login_ready,
        );
        let connection_detail = if raw_map_path.is_some() {
            format!(
                "已连接：pid={process_id}，判定依据={}，地图路径={raw_map_path:?}，地图名={:?}，角色坐标={:?}",
                if title_online {
                    "标准窗口标题"
                } else {
                    "旧客户端标题＋内存登录线路与角色名"
                },
                snapshot.map_name,
                snapshot.player
            )
        } else if self.snapshot.map_path.is_some() {
            "已连接，但本次未读到新的地图路径，暂时保留上一张地图".to_owned()
        } else {
            "已连接，但尚未读到有效地图路径，界面可能暂时没有地图".to_owned()
        };
        self.note_connection(&connection_detail, Some(&title));
        if let Some(target) = self.tracker.target() {
            self.selected_cell = Some(target);
        } else {
            self.selected_cell = None;
            self.automatic_target = false;
        }
        if self.tracker.connection() != ConnectionState::Online {
            self.route = None;
            self.route_key = None;
            return PollOutcome::Unavailable;
        }
        self.snapshot = snapshot;
        if let Some(path) = self.tracker.visible_map_path().map(str::to_owned) {
            if active_client == self.guide.library_profile() {
                self.guide.learn_runtime_map(
                    self.settings.client_dir(self.guide.library_profile()),
                    &path,
                    &self.snapshot.map_name,
                    unix_now(),
                );
            }
            self.record_map_arrival(&path, self.snapshot.player);
            let fresh = raw_map_path.is_some() && self.snapshot.player.is_some();
            self.refresh_live_map(&path, active_client, fresh);
            self.advance_npc_finder();
            if active_client == ClientKind::BlueCg {
                self.poll_chat_clues(&path);
            }
            if fresh {
                return PollOutcome::Fresh;
            }
        }
        PollOutcome::Unavailable
    }

    fn can_hold_read_gap(
        &self,
        client: ClientKind,
        identity: &Identity,
        path: Option<&str>,
    ) -> bool {
        let current = self.tracker.identity();
        self.loaded.as_ref().is_some_and(|loaded| {
            loaded.client == client && path.is_none_or(|p| loaded.key.eq_ignore_ascii_case(p))
        }) && (identity.character_name.is_empty()
            || identity.character_name == current.character_name)
            && (identity.line_name.is_empty() || identity.line_name == current.line_name)
    }

    fn refresh_live_map(&mut self, path: &str, client: ClientKind, fresh: bool) {
        self.maze_sample = None;
        if !fresh && self.snapshot.player.is_some() {
            // The poll retained an old path and position. Wait for a fresh
            // snapshot before consuming a map update for that position.
            return;
        }
        let line = self.sharing_line();
        if fresh && self.online.enabled() {
            self.online
                .set_character(&self.tracker.identity().character_name);
        }
        if !self.online.enabled() {
            self.maze_wait = None;
        }
        // Only a stable rejected read followed by pause can leave a wait.
        // An active worker's confirmation always performs an independent read.
        let reread = fresh
            && self.online.prepare(path, client, &line)
            && !self.maze_wait.is_some_and(|wait| {
                wait.unchanged(self.snapshot.player, self.snapshot.collision_mode)
            });
        let attempted = if self
            .loaded
            .as_ref()
            .is_none_or(|m| !m.key.eq_ignore_ascii_case(path) || m.client != client)
        {
            self.load_map(path);
            true
        } else if reread {
            // Confirmation must come from an independent read even when the stamp is unchanged.
            self.reload_map(path, true);
            true
        } else {
            self.refresh_loaded_map_if_changed(path)
        };
        if !fresh {
            self.maze_sample = None;
            return;
        }
        if self.online.enabled() {
            if let Some(sample) = self.maze_sample.take() {
                self.online.sample(&line, sample);
            } else if attempted && crate::maze::candidate_key(path).is_some() {
                self.online.pause("等待稳定的本机地图");
            }
        }
    }

    fn record_trail_position(&mut self) {
        let Some(path) = self.tracker.visible_map_path() else {
            self.trail.interrupt();
            return;
        };
        let position = self.snapshot.player.filter(|cell| {
            self.loaded.as_ref().is_some_and(|map| {
                map.key.eq_ignore_ascii_case(path) && map.terrain.contains(cell.east, cell.south)
            })
        });
        self.trail.observe(path, self.tracker.identity(), position);
    }

    fn poll_player(&mut self) {
        if self.tracker.connection() != ConnectionState::Online {
            return;
        }
        let Some((_, reader)) = self.reader.as_ref() else {
            return;
        };
        let position = if self.trail.recording {
            // Fast reads can run between a warp and the next full snapshot.
            self.tracker
                .visible_map_path()
                .and_then(|path| reader.read_player_on_map(path))
        } else {
            reader.read_player_if_active()
        };
        let Some(player) = position else {
            self.trail.interrupt();
            return;
        };
        self.snapshot.player = Some(player);
        if self.trail.recording {
            self.record_trail_position();
        }
    }

    fn refresh_windows(&mut self) {
        let previous = self.windows.clone();
        let (current, bluecg_pids) = list_game_windows_and_bluecg_pids();
        let membership_changed = previous.len() != current.len()
            || previous
                .iter()
                .zip(&current)
                .any(|(before, after)| before.process_id != after.process_id);
        if membership_changed {
            log::info!(
                target: "heimowan_map::runtime",
                "[窗口] 游戏窗口列表变化：{} → {}",
                summarize_windows(&previous),
                summarize_windows(&current)
            );
        }
        self.windows = current;
        self.last_window_refresh = Some(Instant::now());
        if !self.tracker.is_running() {
            if let Some(selected) = self.selected_process_id {
                if !self
                    .windows
                    .iter()
                    .any(|window| window.process_id == selected)
                {
                    self.selected_process_id = self.windows.first().map(|window| window.process_id);
                }
            } else {
                self.selected_process_id = self.windows.first().map(|window| window.process_id);
            }
        }
        self.detect_bluecg_directory(&bluecg_pids, bluecg_process_directory);
    }

    fn detect_bluecg_directory(&mut self, pids: &[u32], lookup: impl Fn(u32) -> Option<PathBuf>) {
        if self.active_client() != ClientKind::BlueCg {
            return;
        }
        // Never substitute a different installation for the selected game window.
        let candidates = match &self.selected_process_id {
            Some(pid) if pids.contains(pid) => std::slice::from_ref(pid),
            Some(_) => &[][..],
            None => pids,
        };
        if self
            .directory_process_id
            .is_some_and(|pid| candidates.contains(&pid))
        {
            return;
        }
        self.directory_process_id = None;
        let mut roots = candidates
            .iter()
            .filter_map(|&pid| lookup(pid).map(|root| (pid, root)));
        let Some((pid, root)) = roots.next() else {
            return;
        };
        // Before a window appears, only accept an unambiguous installation.
        if roots.any(|(_, other)| other != root) {
            return;
        }
        self.directory_process_id = Some(pid);
        if self.settings.client_dir(ClientKind::BlueCg) != Some(&root) {
            log::info!(target: "heimowan_map::runtime", "[游戏] 从 bluecg.exe 自动识别游戏目录：pid={pid}，路径={}", root.display());
            self.apply_game_directory(ClientKind::BlueCg, root);
        }
    }

    fn apply_game_directory(&mut self, client: ClientKind, path: PathBuf) {
        self.settings.set_client_dir(client, path);
        self.catalog_cache = GraphicCatalogCache::default();
        if self.tracker.is_running() && self.online.enabled() {
            self.online.pause("等待重新读取游戏目录");
        }
        self.maze_sample = None;
        self.loaded = None;
        self.arrival_map_path = None;
        self.arrival_cell = None;
        self.clue_reader.reset();
        self.clue_initialized = false;
        self.save_settings();
    }

    fn load_map(&mut self, relative_path: &str) {
        self.flush_pending_zoom();
        self.reload_map(relative_path, false);
    }

    fn refresh_loaded_map_if_changed(&mut self, relative_path: &str) -> bool {
        let Some(loaded) = self.loaded.as_ref() else {
            return false;
        };
        let client = loaded.client;
        let Some(game_dir) = self.settings.client_dir(client) else {
            return false;
        };
        // Keep `None` as a real cache value. A map that was present and then
        // disappears must fall back to the static base, and a missing map that
        // later appears must refresh as soon as its first stamp is visible.
        let stamp = file_stamp(&game_dir.join(relative_path));
        let shared_stamp = (client == ClientKind::BlueCg)
            .then(|| file_stamp(&shared_map_path(self.guide.data_dir(), relative_path)))
            .flatten();
        if !loaded.key.eq_ignore_ascii_case(relative_path)
            || (loaded.source_stamp == stamp && loaded.shared_stamp == shared_stamp)
        {
            return false;
        }
        self.reload_map(relative_path, true);
        true
    }

    fn reload_map(&mut self, relative_path: &str, preserve_navigation: bool) {
        self.maze_sample = None;
        self.maze_wait = None;
        let client = if preserve_navigation {
            self.loaded
                .as_ref()
                .map(|loaded| loaded.client)
                .unwrap_or_else(|| self.active_client())
        } else {
            self.active_client()
        };
        let static_map = if client == ClientKind::BlueCg {
            map_graph_id_from_key(relative_path).and_then(|id| self.guide.static_map(id))
        } else {
            None
        };
        let configured_game_dir = self.settings.client_dir(client).map(Path::to_path_buf);
        let Some(game_dir) = configured_game_dir.or_else(|| {
            static_map
                .as_ref()
                .map(|_| self.guide.data_dir().to_path_buf())
        }) else {
            let message = format!("尚未设置 {} 游戏目录", client.display_name());
            self.note_map_error(
                "game-directory-missing".to_owned(),
                false,
                format!("[地图] 无法载入 map={relative_path}：{message}"),
            );
            self.status_error = Some(message);
            self.loaded = None;
            return;
        };
        let full_path = game_dir.join(relative_path);
        if !preserve_navigation && self.last_map_error_log.is_none() {
            log::info!(
                target: "heimowan_map::runtime",
                "[地图] 开始载入：client={}，map={relative_path}，路径={}，地图名={:?}",
                client.id(),
                full_path.display(),
                self.snapshot.map_name
            );
        }
        let stamp_before = file_stamp(&full_path);
        let shared_path = shared_map_path(self.guide.data_dir(), relative_path);
        let shared_enabled = client == ClientKind::BlueCg;
        let shared_stamp_before = shared_enabled.then(|| file_stamp(&shared_path)).flatten();
        #[cfg(test)]
        {
            self.map_file_reads += 1;
        }
        let local_result = MapData::load(&full_path);
        let imported_result = shared_stamp_before.map(|_| MapData::load(&shared_path));
        let stamp_after = file_stamp(&full_path);
        let shared_stamp_after = shared_enabled.then(|| file_stamp(&shared_path)).flatten();
        if stamp_before != stamp_after || shared_stamp_before != shared_stamp_after {
            self.note_map_error(
                format!("updating|{relative_path}"),
                true,
                format!("[地图] 文件在读取时发生变化：map={relative_path}，稍后重试"),
            );
            if !preserve_navigation {
                self.status_error = Some("地图文件正在更新，请稍后".to_owned());
                self.loaded = None;
            }
            return;
        }
        let imported = match imported_result {
            Some(Ok(imported)) => Some(imported),
            Some(Err(error)) => {
                log::warn!(
                    target: "heimowan_map::runtime",
                    "[地图] 读取导入探索地图失败，将忽略该文件：map={relative_path}，路径={}，错误={error}",
                    shared_path.display()
                );
                None
            }
            None => None,
        };
        let local = match local_result {
            Ok(map) => Some(map),
            Err(error) => {
                if static_map.is_some() {
                    log::warn!(
                        target: "heimowan_map::runtime",
                        "[地图] 本机 MAP 不可用，回退完整静态底图：map={relative_path}，路径={}，错误={error}",
                        full_path.display()
                    );
                    None
                } else if preserve_navigation {
                    self.note_map_error(
                        format!("refresh|{relative_path}|{error}"),
                        true,
                        format!(
                            "[地图] 刷新时读取地图失败：map={relative_path}，错误={error}；暂时保留已载入地图"
                        ),
                    );
                    return;
                } else {
                    self.note_map_error(
                        format!("load|{relative_path}|{error}"),
                        false,
                        format!(
                            "[地图] 读取地图失败：map={relative_path}，路径={}，错误={error}",
                            full_path.display()
                        ),
                    );
                    self.status_error = Some(format!("无法读取地图文件：{error}"));
                    self.loaded = None;
                    return;
                }
            }
        };

        let (
            stairs,
            terrain,
            catalog,
            collision_mode,
            imported_baseline,
            tile_fingerprint,
            flags_fingerprint,
            static_applied,
        ) = if let Some(static_map) = static_map.as_ref() {
            let imported_baseline = imported.as_ref().is_some_and(|imported| {
                imported.width == static_map.width() && imported.height == static_map.height()
            });
            let candidate =
                select_static_overlay_source(static_map, local.as_ref(), imported.as_ref());
            if imported_baseline && candidate.is_none() {
                // `select_static_overlay_source` only returns None for a
                // matching imported map when its arrays are malformed.
                log::warn!(
                    target: "heimowan_map::runtime",
                    "[地图] 导入探索地图层长度无效，回退静态底图：map={relative_path}"
                );
            } else if imported.as_ref().is_some_and(|imported| {
                imported.width == static_map.width() && imported.height == static_map.height()
            }) && local.as_ref().is_some_and(|local| {
                local.width == static_map.width() && local.height == static_map.height()
            }) {
                log::info!(
                    target: "heimowan_map::runtime",
                    "[地图] 静态底图叠加导入探索与本机已探索格：map={relative_path}"
                );
            }
            // Cache rules for the same surface we fingerprint. Revealing a tile
            // that matches the static base changes only its exploration flag.
            let surface = static_map.select_surface(candidate.as_deref());
            let tile_fingerprint = tile_fingerprint(&surface);
            let flags_fingerprint = flags_fingerprint(&surface);
            if preserve_navigation {
                if let Some(loaded) = self.loaded.as_mut() {
                    if loaded.key.eq_ignore_ascii_case(relative_path)
                        && loaded.tile_fingerprint == tile_fingerprint
                        && loaded.flags_fingerprint == flags_fingerprint
                    {
                        loaded.source_stamp = stamp_after;
                        loaded.shared_stamp = shared_stamp_after;
                        self.status_error = None;
                        self.last_map_error_log = None;
                        return;
                    }
                }
            }
            let collision_mode = self.snapshot.collision_mode.unwrap_or_else(|| {
                candidate
                    .as_deref()
                    .map(infer_collision_mode)
                    .unwrap_or(CollisionMode::GraphicInfo)
            });
            let reusable_catalog = if preserve_navigation {
                self.loaded.as_ref().and_then(|loaded| {
                    if loaded.key.eq_ignore_ascii_case(relative_path)
                        && loaded.tile_fingerprint == tile_fingerprint
                    {
                        loaded.catalog.clone()
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let composite: Arc<CompositeMap>;
            let catalog: Option<Arc<GraphicCatalog>>;
            if let Some(candidate) = candidate.as_deref() {
                let cache_key = OverlayCacheKey::new(
                    &full_path,
                    stamp_after,
                    shared_stamp_after,
                    static_map,
                    collision_mode,
                );
                if let Some(cached) = self.overlay_cache.get(&cache_key) {
                    composite = cached.composite;
                    catalog = cached.catalog;
                } else {
                    let (native_terrain, used_catalog) =
                        if collision_mode == CollisionMode::GraphicInfo {
                            let loaded_catalog = reusable_catalog.unwrap_or_else(|| {
                                log::info!(
                                    target: "heimowan_map::runtime",
                                    "[地图] 载入 GraphicInfo 通行资料：开始，map={relative_path}"
                                );
                                let loaded =
                                    Arc::new(if let Some(resources) = resource_profile(client) {
                                        self.catalog_cache
                                            .load_for_map(&game_dir, &surface, &resources)
                                    } else {
                                        GraphicCatalog::new()
                                    });
                                log::info!(
                                    target: "heimowan_map::runtime",
                                    "[地图] 载入 GraphicInfo 通行资料：完成，map={relative_path}"
                                );
                                loaded
                            });
                            let native = TerrainMap::classify_with_mode(
                                candidate,
                                loaded_catalog.as_ref(),
                                collision_mode,
                            );
                            (native, Some(loaded_catalog))
                        } else {
                            (
                                TerrainMap::classify_with_mode(
                                    candidate,
                                    &GraphicCatalog::new(),
                                    collision_mode,
                                ),
                                None,
                            )
                        };
                    let built = Arc::new(
                        static_map
                            .compose_surface(surface, Some(&native_terrain))
                            .unwrap_or_else(|| static_map.static_only()),
                    );
                    self.overlay_cache
                        .insert(cache_key, Arc::clone(&built), used_catalog.clone());
                    composite = built;
                    catalog = used_catalog;
                }
            } else {
                composite = Arc::new(
                    static_map
                        .compose_surface(surface, None)
                        .expect("static surface matches its source"),
                );
                catalog = None;
            }
            (
                find_stairs(composite.surface()),
                composite.shared_terrain(),
                catalog,
                collision_mode,
                imported_baseline,
                tile_fingerprint,
                flags_fingerprint,
                true,
            )
        } else {
            let native = local.expect("non-static maps were validated above");
            let merged = imported.and_then(|imported| {
                let merged = merge_live_updates_into_imported(&native, &imported);
                if merged.is_none() {
                    log::warn!(
                        target: "heimowan_map::runtime",
                        "[地图] 忽略尺寸不匹配的导入探索地图：map={relative_path}，本机={}×{}，导入={}×{}",
                        native.width,
                        native.height,
                        imported.width,
                        imported.height
                    );
                }
                merged
            });
            let imported_baseline = merged.is_some();
            let map = merged.as_ref().unwrap_or(&native);
            let collision_mode = self
                .snapshot
                .collision_mode
                .unwrap_or_else(|| infer_collision_mode(map));
            let mut capture =
                |catalog: Option<&GraphicCatalog>,
                 classified: Option<(&TerrainMap, &[(Cell, MarkerKind)])>| {
                    if !self.online.enabled()
                        || stamp_after.is_none()
                        || !self
                            .snapshot
                            .map_path
                            .as_deref()?
                            .eq_ignore_ascii_case(relative_path)
                    {
                        return None;
                    }
                    let player = self.snapshot.player?;
                    // Reuse only this read's pure native classification. An import
                    // can change both inferred collision mode and stair markers.
                    let sample = if let Some((terrain, stairs)) =
                        classified.filter(|_| !imported_baseline)
                    {
                        MazeSample::capture_classified(
                            client,
                            relative_path,
                            &native,
                            player,
                            collision_mode,
                            terrain,
                            stairs,
                        )
                    } else {
                        MazeSample::capture(
                            client,
                            relative_path,
                            &native,
                            player,
                            self.snapshot.collision_mode,
                            catalog,
                        )
                    };
                    if sample.is_none() && crate::maze::candidate_key(relative_path).is_some() {
                        self.maze_wait = Some(crate::maze::SampleWait::after_failure(
                            &native,
                            player,
                            self.snapshot.collision_mode,
                            catalog,
                        ));
                    }
                    sample
                };
            let tile_fingerprint = tile_fingerprint(map);
            let flags_fingerprint = flags_fingerprint(map);
            if preserve_navigation {
                if let Some(loaded) = self.loaded.as_mut() {
                    if loaded.key.eq_ignore_ascii_case(relative_path)
                        && loaded.catalog.is_some()
                            == (collision_mode == CollisionMode::GraphicInfo)
                        && loaded.tile_fingerprint == tile_fingerprint
                        && loaded.flags_fingerprint == flags_fingerprint
                    {
                        // Even matching display fingerprints can hide new native
                        // evidence beneath an identical imported baseline.
                        self.maze_sample = capture(loaded.catalog.as_deref(), None);
                        loaded.source_stamp = stamp_after;
                        loaded.shared_stamp = shared_stamp_after;
                        self.status_error = None;
                        self.last_map_error_log = None;
                        return;
                    }
                }
            }
            let reusable_catalog = if preserve_navigation {
                self.loaded.as_ref().and_then(|loaded| {
                    if loaded.key.eq_ignore_ascii_case(relative_path)
                        && loaded.tile_fingerprint == tile_fingerprint
                    {
                        loaded.catalog.clone()
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            let (terrain, catalog) = if collision_mode == CollisionMode::GraphicInfo {
                let catalog = reusable_catalog.unwrap_or_else(|| {
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[地图] 载入 GraphicInfo 通行资料：开始，map={relative_path}"
                    );
                    let catalog = Arc::new(if let Some(resources) = resource_profile(client) {
                        self.catalog_cache.load_for_map(&game_dir, map, &resources)
                    } else {
                        GraphicCatalog::new()
                    });
                    log::info!(
                        target: "heimowan_map::runtime",
                        "[地图] 载入 GraphicInfo 通行资料：完成，map={relative_path}"
                    );
                    catalog
                });
                let terrain = TerrainMap::classify_with_mode(map, catalog.as_ref(), collision_mode);
                (Arc::new(terrain), Some(catalog))
            } else {
                let terrain =
                    TerrainMap::classify_with_mode(map, &GraphicCatalog::new(), collision_mode);
                (Arc::new(terrain), None)
            };
            let stairs = find_stairs(map);
            self.maze_sample = capture(catalog.as_deref(), Some((&terrain, &stairs)));
            (
                stairs,
                terrain,
                catalog,
                collision_mode,
                imported_baseline,
                tile_fingerprint,
                flags_fingerprint,
                false,
            )
        };
        let pixels = Arc::new(MapPixels::from_kinds(
            terrain.width() as usize,
            terrain.height() as usize,
            terrain.kinds(),
            map_colors(self.settings.dark_mode),
        ));
        let stairs = stairs
            .into_iter()
            .map(|(cell, kind)| StairPoint { cell, kind })
            .collect();
        let mut teleports = find_teleports(&terrain);
        if client == ClientKind::BlueCg {
            if let Some(map_id) = map_graph_id_from_key(relative_path) {
                if static_applied {
                    enrich_teleports_for_map(map_id, static_map.as_deref(), &mut teleports);
                } else {
                    WorldMapGraph::bundled().name_teleports(map_id, &mut teleports);
                }
            }
        }
        let zoom_key = map_setting_key(client, relative_path);
        if let Some(zoom) = self.settings.map_zooms.get(&zoom_key).copied() {
            let clamped = zoom.clamp(1.0, 16.0);
            if (clamped - zoom).abs() > f32::EPSILON {
                self.settings.map_zooms.insert(zoom_key, clamped);
                self.save_settings();
            }
            self.current_zoom = clamped;
        } else {
            self.settings.map_zooms.insert(zoom_key, self.current_zoom);
            self.save_settings();
        }
        self.scene_revision += 1;
        if !preserve_navigation {
            self.automatic_target = false;
        }
        self.loaded = Some(LoadedMap {
            key: relative_path.to_owned(),
            client,
            pixels,
            terrain,
            catalog,
            tile_fingerprint,
            flags_fingerprint,
            stairs,
            teleports,
            revision: self.scene_revision,
            source_stamp: stamp_after,
            shared_stamp: shared_stamp_after,
        });
        self.status_error = None;
        self.last_map_error_log = None;
        let loaded = self.loaded.as_ref();
        log::info!(
            target: "heimowan_map::runtime",
            "[地图] 载入完成：map={relative_path}，尺寸={}×{}，碰撞模式={:?}，楼梯={}，传送点={}，通行资料已附加={}，采用导入底图={imported_baseline}，采用静态底图={static_applied}",
            loaded.map_or(0, |loaded| loaded.terrain.width()),
            loaded.map_or(0, |loaded| loaded.terrain.height()),
            collision_mode,
            loaded.map_or(0, |loaded| loaded.stairs.len()),
            loaded.map_or(0, |loaded| loaded.teleports.len()),
            loaded.is_some_and(|loaded| loaded.catalog.is_some())
        );
    }

    fn rebuild_route(&mut self) {
        let Some(target) = self.tracker.target() else {
            self.target_from_sharing = false;
            self.route = None;
            self.route_key = None;
            return;
        };
        let (Some(player), Some(loaded)) = (self.snapshot.player, self.loaded.as_ref()) else {
            self.route = None;
            self.route_key = None;
            return;
        };
        let layer = self.online.layer.as_ref();
        let revision = layer.map_or(loaded.revision, |l| l.revision);
        let key = (player, target, revision);
        if self.route_key == Some(key) {
            return;
        }
        if self.target_from_sharing && self.online.locally_explored(target) {
            self.target_from_sharing = false;
        }
        // A suffix of a known shortest path is still optimal on the same terrain.
        // Unknown and approximate paths need a fresh search from the new cell.
        if self
            .route_key
            .is_some_and(|(_, goal, previous)| goal == target && previous == revision)
        {
            if let Some(plan) = self
                .route
                .as_mut()
                .filter(|p| !p.uses_unknown && !p.approximate)
            {
                if let Some(start) = plan.path.iter().position(|&cell| cell == player) {
                    Arc::make_mut(plan).path.drain(..start);
                    self.route_key = Some(key);
                    return;
                }
            }
        }
        self.route_key = Some(key);
        let terrain = layer.map_or(&loaded.terrain, |l| &l.terrain);
        self.route = RoutePlanner::find_path(terrain, player, target).map(Arc::new);
    }

    fn trigger_automatic_clue_target(&mut self, path: &str, clues: &[cg_clues::CoordinateClue]) {
        let path_key = path.to_ascii_lowercase();
        if (self.tracker.target().is_some() && !self.automatic_target)
            || self.automatic_clue_disabled_maps.contains(&path_key)
        {
            return;
        }
        if self.automatic_target {
            self.set_route_target(None);
            self.selected_cell = None;
            self.route = None;
            self.route_key = None;
            self.automatic_target = false;
        }
        let Some(player) = self.snapshot.player else {
            return;
        };
        let arrival = self
            .arrival_map_path
            .as_deref()
            .filter(|arrival_path| arrival_path.eq_ignore_ascii_case(path))
            .and(self.arrival_cell);
        if let Some(farthest) = find_farthest_excluding_arrival(clues, player, arrival) {
            let cell = Cell::new(farthest.east, farthest.south);
            if cell == player {
                return;
            }
            self.tracker.set_target(Some(cell));
            self.target_from_sharing = false;
            self.selected_cell = Some(cell);
            self.automatic_target = true;
        }
    }

    fn record_map_arrival(&mut self, path: &str, player: Option<Cell>) {
        if self
            .arrival_map_path
            .as_deref()
            .is_none_or(|arrival_path| !arrival_path.eq_ignore_ascii_case(path))
        {
            self.arrival_map_path = Some(path.to_owned());
            self.arrival_cell = player;
        }
    }

    fn poll_chat_clues(&mut self, path: &str) {
        let Some(game_dir) = self.settings.client_dir(ClientKind::BlueCg) else {
            return;
        };
        let include_existing = self.clue_initialized;
        let new_clues = self.clue_reader.read_new(game_dir, include_existing);
        self.clue_initialized = true;
        if new_clues.is_empty() {
            return;
        }
        let now = unix_now();
        let mut cache = ClueCache::from_records(self.settings.clues.clone());
        cache.upsert_batch(path, &self.snapshot.map_name, &new_clues, now);
        self.settings.clues = cache.records(now);
        self.save_settings();
        self.trigger_automatic_clue_target(path, &new_clues);
    }

    fn save_settings(&mut self) {
        // Any settings write includes the latest in-memory zoom for every map.
        self.zoom_save_due = None;
        if let Err(error) = self.settings_store.save(&self.settings) {
            log::warn!(
                target: "heimowan_map::runtime",
                "[设置] 保存设置失败：{error}"
            );
        }
    }

    fn game_text(&self, text: &str) -> String {
        display_text(text, self.settings.game_text_script)
    }

    fn ui_text(&self, text: &str) -> String {
        display_ui_text(text, self.settings.game_text_script)
    }

    fn recolor_loaded_map(&mut self) {
        let Some(loaded) = self.loaded.as_mut() else {
            return;
        };
        let revision = self.scene_revision.max(loaded.revision) + 1;
        loaded.pixels = Arc::new(MapPixels::from_kinds(
            loaded.terrain.width() as usize,
            loaded.terrain.height() as usize,
            loaded.terrain.kinds(),
            map_colors(self.settings.dark_mode),
        ));
        loaded.revision = revision;
        self.scene_revision = revision;
    }
}

fn should_hold_title_drop(
    was_online: bool,
    dropped_at: &mut Option<Instant>,
    now: Instant,
) -> bool {
    if !was_online {
        return false;
    }
    let started = *dropped_at.get_or_insert(now);
    now.saturating_duration_since(started) < ONLINE_TITLE_GRACE
}

#[cfg(windows)]
fn relaunch_elevated(selected_process_id: Option<u32>) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    let Ok(executable) = std::env::current_exe() else {
        return false;
    };
    let operation = wide(std::ffi::OsStr::new("runas"));
    let file = wide(executable.as_os_str());
    let directory = executable
        .parent()
        .map(|path| wide(path.as_os_str()))
        .unwrap_or_else(|| vec![0]);
    // SAFETY: all strings are NUL-terminated UTF-16 buffers that outlive the
    // synchronous ShellExecuteW call. No shell process handle is retained.
    let parameters = selected_process_id
        .map(|process_id| wide(std::ffi::OsStr::new(&format!("--autostart {process_id}"))))
        .unwrap_or_else(|| vec![0]);
    let result = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            parameters.as_ptr(),
            directory.as_ptr(),
            SW_SHOWNORMAL,
        )
    };
    if result as isize <= 32 {
        false
    } else {
        // The elevated instance reads the same portable settings and log. The
        // old token exits after the elevated process has been created.
        std::process::exit(0);
    }
}

#[cfg(not(windows))]
fn relaunch_elevated(_selected_process_id: Option<u32>) -> bool {
    false
}

fn requested_autostart_pid() -> Option<u32> {
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        if argument == "--autostart" {
            return arguments.next()?.parse().ok();
        }
    }
    None
}

fn interval_due(last: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last.is_none_or(|last| now.saturating_duration_since(last) >= interval)
}

fn tile_fingerprint(map: &MapData) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for value in [map.width, map.height, map.len() as i32]
        .into_iter()
        .flat_map(i32::to_le_bytes)
        .chain(
            map.ground
                .iter()
                .chain(&map.objects)
                .copied()
                .flat_map(u16::to_le_bytes),
        )
    {
        hash ^= u64::from(value);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn flags_fingerprint(map: &MapData) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for value in map.flags.iter().copied().flat_map(u16::to_le_bytes) {
        hash ^= u64::from(value);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn summarize_windows(windows: &[WindowInfo]) -> String {
    if windows.is_empty() {
        return "无游戏窗口".to_owned();
    }
    windows
        .iter()
        .map(|window| format!("pid={} title={:?}", window.process_id, window.title))
        .collect::<Vec<_>>()
        .join("；")
}

fn map_setting_key(client: ClientKind, relative_path: &str) -> String {
    let path = relative_path.to_ascii_lowercase();
    if client == ClientKind::BlueCg {
        // Preserve existing BlueCG zoom records written before client
        // namespaces were introduced.
        path
    } else {
        format!("{}|{path}", client.id())
    }
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or(0)
}

fn clue_selection_key(name: &str, east: i32, south: i32) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in name.trim().as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("clue:{east}:{south}:{hash:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_clues::MapClue;
    use cg_core::CellKind;
    use cg_game::identity::MemoryIdentity;
    use cg_map::MapColors;
    use tempfile::TempDir;

    fn controller_with_map(temp: &TempDir) -> AppController {
        controller_with_square_map(temp, 4)
    }

    fn controller_with_square_map(temp: &TempDir, side: usize) -> AppController {
        let mut controller = AppController {
            settings_store: SettingsStore::new(
                temp.path().join("portable.json"),
                temp.path().join("fallback.json"),
            ),
            settings: Settings::default(),
            windows: vec![WindowInfo {
                process_id: 42,
                title: "BlueCG [露比 I] Map:测试 Name:角色 Hp:100".to_owned(),
                client: ClientKind::BlueCg,
            }],
            selected_process_id: Some(42),
            directory_process_id: None,
            tracker: DetectionTracker::default(),
            reader: None,
            catalog_cache: GraphicCatalogCache::default(),
            loaded: None,
            maze_sample: None,
            maze_wait: None,
            map_file_reads: 0,
            online: Online::default(),
            overlay_cache: OverlayCache::default(),
            snapshot: GameSnapshot {
                npc_list_valid: true,
                player: Some(Cell::new(0, 0)),
                ..GameSnapshot::default()
            },
            trail: WalkTrail::default(),
            npc_finder: NpcFinder::default(),
            selected_npc: None,
            route: None,
            route_key: None,
            target_from_sharing: false,
            selected_cell: None,
            current_zoom: 1.0,
            zoom_save_due: None,
            automatic_clue_disabled_maps: HashSet::new(),
            automatic_target: false,
            arrival_map_path: None,
            arrival_cell: None,
            clue_reader: ChatLogReader::default(),
            clue_initialized: false,
            status_error: None,
            elevation_available: false,
            last_connection_log: None,
            last_memory_state: None,
            last_map_error_log: None,
            last_poll: None,
            last_player_poll: None,
            last_window_refresh: None,
            title_drop_started: None,
            scene_revision: 0,
            guide: GuideState::load(temp.path().join("guide")),
            tasks: TaskState::load(temp.path()),
            task_map_choices_cache: RefCell::new(None),
            update: UpdateManager::new("test", ClientKind::BlueCg, temp.path().join("data")),
        };
        let map = MapData {
            width: side as i32,
            height: side as i32,
            ground: vec![1; side * side],
            objects: vec![0; side * side],
            flags: vec![0xC000; side * side],
        };
        let terrain = Arc::new(TerrainMap::classify(&map, &cg_map::GraphicCatalog::new()));
        let pixels = Arc::new(MapPixels::from_kinds(
            side,
            side,
            terrain.kinds(),
            MapColors::default(),
        ));
        controller.loaded = Some(LoadedMap {
            key: "map\\0\\1.dat".to_owned(),
            client: ClientKind::BlueCg,
            pixels,
            terrain,
            catalog: None,
            tile_fingerprint: tile_fingerprint(&map),
            flags_fingerprint: flags_fingerprint(&map),
            stairs: Vec::new(),
            teleports: Vec::new(),
            revision: 1,
            source_stamp: None,
            shared_stamp: None,
        });
        controller.tracker.start(42);
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:测试 Name:角色 Hp:100",
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some("map\\0\\1.dat"),
        });
        controller
    }

    #[test]
    fn ground_items_are_independent_of_npc_visibility_search_and_session() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        c.settings.npc_visible = false;
        c.apply(UiAction::SetGroundItemsVisible(true));
        assert!(!c.should_read_npcs());
        let cell = Cell::new(1, 2);
        c.snapshot.ground_items.push(cg_adapter_api::GroundItem {
            name: "白色寶箱".into(),
            cell,
        });
        c.apply(UiAction::StartNpcFinder {
            name: "宝箱".into(),
            exact: false,
            continuous: true,
        });
        c.advance_npc_finder();
        let view = c.view_model();
        assert!(view.ground_items_visible && !view.npc_visible);
        assert!(view.npc_finder.available_names.is_empty());
        assert!(c.npc_finder.searching() && c.tracker.target().is_none());
        let scene = view.scene.unwrap();
        assert!(scene.npcs.is_empty());
        assert_eq!(scene.ground_items.len(), 1);
        let point = &scene.ground_items[0];
        assert_eq!(point.cell, cell);
        c.apply(UiAction::SelectItem {
            key: point.key.clone(),
            cell,
        });
        assert_eq!(c.tracker.target(), Some(cell));
        assert!(c.selected_npc.is_none());
        c.apply(UiAction::SetGroundItemsVisible(false));
        assert!(c.tracker.target().is_none());
        assert!(c.view_model().scene.unwrap().ground_items.is_empty());
        assert!(c.npc_finder.searching());
        c.apply(UiAction::SetGroundItemsVisible(true));
        c.apply(UiAction::Stop);
        assert!(c.view_model().ground_items_visible);
        assert!(!c.view_model().npc_visible);
    }

    #[test]
    fn hiding_ground_items_keeps_unrelated_navigation() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        c.apply(UiAction::SetGroundItemsVisible(true));
        let cell = Cell::new(2, 2);
        c.apply(UiAction::SelectItem {
            key: "stair:2:2".into(),
            cell,
        });
        c.apply(UiAction::SetGroundItemsVisible(false));
        assert_eq!(c.tracker.target(), Some(cell));
    }

    #[test]
    fn npc_list_selection_moves_with_the_unit_without_starting_a_search() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.npc_visible = true;
        let mut npc = cg_adapter_api::Npc {
            name: "冰企鹅".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 123,
        };
        controller.snapshot.npcs = vec![npc.clone()];
        controller.apply(UiAction::SelectItem {
            key: "npc:1:2".into(),
            cell: Cell::new(1, 2),
        });
        npc.east = 2;
        controller.snapshot.npcs = vec![npc.clone()];
        controller.advance_npc_finder();
        let view = controller.view_model();
        assert_eq!(view.scene.unwrap().npcs[0].cell, Cell::new(2, 2));
        assert_eq!(view.selected_key.as_deref(), Some("npc:2:2"));
        assert_eq!(view.route.unwrap().target, Cell::new(2, 2));
        assert!(controller.npc_finder.target_name().is_none());
        assert_eq!(controller.npc_finder_notification_serial(), 0);
        controller.snapshot.npcs.clear();
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        npc.east = 3;
        controller.snapshot.npcs = vec![npc];
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 2)));
        controller.apply(UiAction::SelectItem {
            key: "npc:3:2".into(),
            cell: Cell::new(3, 2),
        });
        controller.snapshot.npcs[0].east = 1;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), None);
    }

    #[test]
    fn selecting_the_same_list_item_twice_cancels_navigation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);

        controller.apply(UiAction::SelectItem {
            key: "npc:2:2".to_owned(),
            cell: Cell::new(2, 2),
        });
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert!(controller.route.is_some());

        controller.apply(UiAction::SelectItem {
            key: "npc:2:2".to_owned(),
            cell: Cell::new(2, 2),
        });
        assert_eq!(controller.tracker.target(), None);
        assert_eq!(controller.tracker.selected_item(), None);
        assert!(controller.route.is_none());
    }

    #[test]
    fn repeated_marker_clicks_keep_the_marker_selected_and_navigating() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let action = || UiAction::NavigateMarker {
            key: "npc:2:2".to_owned(),
            cell: Cell::new(2, 2),
        };

        controller.apply(action());

        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(controller.tracker.selected_item(), Some("npc:2:2"));
        assert!(controller.route.is_some());

        controller.apply(action());

        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(controller.tracker.selected_item(), Some("npc:2:2"));
        assert_eq!(controller.selected_cell, Some(Cell::new(2, 2)));
        assert!(controller.route.is_some());
    }

    #[test]
    fn npc_finder_switches_from_exact_to_partial_only_after_confirmation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "倉庫管理員".into(),
            east: 2,
            south: 1,
            unit_id: 10,
            model_id: 1,
        }];
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            name: "仓库".into(),
            exact: true,
        });
        controller.advance_npc_finder();
        assert!(controller.npc_finder_view().exact);
        assert!(controller.tracker.target().is_none());
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            name: "仓库".into(),
            exact: false,
        });
        controller.advance_npc_finder();
        assert!(!controller.npc_finder_view().exact);
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 1)));
        assert_eq!(controller.npc_finder_notification_serial(), 1);
    }

    fn start_doctor_search(temp: &TempDir, continuous: bool) -> AppController {
        let mut c = controller_with_map(temp);
        c.settings.npc_visible = false;
        c.apply(UiAction::StartNpcFinder {
            name: "医师".into(),
            exact: true,
            continuous,
        });
        c.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "医师".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 1,
        }];
        c.advance_npc_finder();
        assert_eq!(c.npc_finder_notification_serial(), 1);
        assert!(c.following_npc());
        assert_eq!(c.npc_finder_view().continuous, continuous);
        c
    }

    #[test]
    fn npc_finder_releases_nearby_route_on_first_valid_absence_and_navigates_again() {
        let temp = TempDir::new().unwrap();
        let mut c = start_doctor_search(&temp, false);
        let mut npc = c.snapshot.npcs.pop().unwrap();
        c.snapshot.npc_list_valid = false;
        c.advance_npc_finder();
        assert_eq!(c.npc_finder.visible_cell(), Some(Cell::new(1, 2)));
        c.snapshot.npc_list_valid = true;
        let player = c.snapshot.player.take();
        c.advance_npc_finder();
        assert!(c.following_npc());
        c.snapshot.player = player;
        c.advance_npc_finder();
        assert!(matches!(
            c.npc_finder_view().state,
            NpcFinderViewState::Searching { .. }
        ));
        assert!(c.should_read_npcs());
        assert!(c.tracker.target().is_none() && c.tracker.selected_item().is_none());
        assert!(c.route.is_none() && c.selected_cell.is_none());
        assert_eq!(c.npc_finder_notification_serial(), 1);

        npc.east = 3;
        npc.unit_id = 42;
        npc.model_id = 99;
        c.snapshot.npcs.push(npc);
        c.advance_npc_finder();
        assert_eq!(c.view_model().route.unwrap().target, Cell::new(3, 2));
        assert_eq!(c.npc_finder_notification_serial(), 2);
        c.apply(UiAction::DismissNpcFinder);
        c.snapshot.npcs.clear();
        c.advance_npc_finder();
        assert!(c.route.is_none() && c.npc_finder.searching());
        c.apply(UiAction::StopNpcFinder);
        assert!(!c.should_read_npcs());
    }

    #[test]
    fn continuous_search_waits_for_fresh_reads_then_releases_only_its_own_route() {
        let temp = TempDir::new().unwrap();
        let mut c = start_doctor_search(&temp, true);
        c.apply(UiAction::DismissNpcFinder);
        let mut npc = c.snapshot.npcs.pop().unwrap();
        c.snapshot.npc_list_valid = false;
        for _ in 0..5 {
            c.advance_npc_finder();
        }
        assert_eq!(c.npc_finder.visible_cell(), Some(Cell::new(1, 2)));
        c.snapshot.npc_list_valid = true;
        let player = c.snapshot.player.take();
        for _ in 0..5 {
            c.advance_npc_finder();
        }
        assert_eq!(c.npc_finder.visible_cell(), Some(Cell::new(1, 2)));
        c.snapshot.player = player;
        for _ in 0..2 {
            c.advance_npc_finder();
            assert_eq!(c.tracker.target(), Some(Cell::new(1, 2)));
        }
        c.advance_npc_finder();
        assert!(c.should_read_npcs());
        assert!(matches!(
            c.npc_finder_view().state,
            NpcFinderViewState::Searching { .. }
        ));
        assert!(c.npc_finder_view().continuous && c.npc_finder_view().exact);
        assert!(c.tracker.target().is_none() && c.route.is_none());
        assert_eq!(c.npc_finder_notification_serial(), 1);
        // A respawn can reuse an ID. Once loss was confirmed, it's a new hit.
        npc.east = 3;
        c.snapshot.npcs.push(npc);
        c.advance_npc_finder();
        assert_eq!(c.npc_finder_notification_serial(), 2);
        assert_eq!(c.tracker.target(), Some(Cell::new(3, 2)));
        assert!(c.npc_finder.found().is_some());
        c.apply(UiAction::StopNpcFinder);
        c.advance_npc_finder();
        assert_eq!(c.npc_finder_notification_serial(), 2);
        assert!(c.tracker.target().is_none() && !c.should_read_npcs());
        assert!(!c.npc_finder_view().continuous);
    }

    #[test]
    fn npc_finder_retries_keep_a_manual_route_until_user_chooses_the_new_target() {
        for continuous in [false, true] {
            check_manual_route_during_retry(continuous);
        }
    }

    fn check_manual_route_during_retry(continuous: bool) {
        let temp = TempDir::new().unwrap();
        let mut c = start_doctor_search(&temp, continuous);
        let manual = Cell::new(3, 3);
        c.apply(UiAction::Navigate(manual));
        let mut npc = c.snapshot.npcs.pop().unwrap();
        for _ in 0..3 {
            c.advance_npc_finder();
        }
        assert_eq!(c.tracker.target(), Some(manual));
        assert!(c.npc_finder.searching());
        npc.unit_id = 99;
        npc.east = 2;
        c.snapshot.npcs.push(npc);
        c.advance_npc_finder();
        assert_eq!(c.npc_finder_notification_serial(), 2);
        assert_eq!(c.tracker.target(), Some(manual));
        assert!(!c.following_npc());
        c.apply(UiAction::NavigateNpcFinder);
        assert!(c.following_npc());
        assert_eq!(c.tracker.target(), Some(Cell::new(2, 2)));
    }

    #[test]
    fn npc_finder_match_takes_over_navigation_once_and_alert_survives_cancel_navigation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);

        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            exact: false,
            name: "仓库管理员".to_owned(),
        });
        assert!(controller.npc_finder.searching());
        controller.apply(UiAction::Navigate(Cell::new(3, 3)));
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 3)));

        controller.snapshot.npcs = vec![
            cg_adapter_api::Npc {
                east: 3,
                south: 3,
                name: "仓库管理员".into(),
                unit_id: 0,
                model_id: 0,
            },
            cg_adapter_api::Npc {
                east: 1,
                south: 2,
                name: "仓库管理员".into(),
                unit_id: 0,
                model_id: 0,
            },
        ];
        controller.advance_npc_finder();

        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert_eq!(controller.tracker.selected_item(), Some("npc-finder:1:2"));
        assert!(controller.route.is_some());
        assert_eq!(controller.npc_finder_notification_serial(), 1);
        let view = controller.view_model();
        assert!(matches!(
            view.npc_finder.state,
            cg_ui::view_model::NpcFinderViewState::Found {
                cell: Cell { east: 1, south: 2 },
                navigating: true,
                matching_count: 2,
                ..
            }
        ));

        controller.advance_npc_finder();
        assert_eq!(controller.npc_finder_notification_serial(), 1);

        controller.apply(UiAction::CancelNavigation);
        assert_eq!(controller.tracker.target(), None);
        assert!(matches!(
            controller.view_model().npc_finder.state,
            cg_ui::view_model::NpcFinderViewState::Found {
                navigating: false,
                ..
            }
        ));

        controller.apply(UiAction::NavigateNpcFinder);
        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert!(controller.route.is_some());

        controller.apply(UiAction::DismissNpcFinder);
        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert_eq!(
            controller.view_model().npc_finder.state,
            NpcFinderViewState::Acknowledged {
                target_name: "仓库管理员".into()
            }
        );
    }

    #[test]
    fn npc_finder_replans_when_the_only_matching_distant_unit_is_recreated() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_square_map(&temp, 10);
        controller.snapshot.player = Some(Cell::new(9, 9));
        controller.settings.npc_visible = false;
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            name: "冰企鹅".into(),
            exact: false,
        });
        let penguin = |unit_id, east, south| cg_adapter_api::Npc {
            name: "冰企鵝".into(),
            east,
            south,
            unit_id,
            model_id: 123,
        };
        controller.snapshot.npcs = vec![penguin(17, 3, 3)];
        controller.advance_npc_finder();
        assert_eq!(
            controller.view_model().route.unwrap().target,
            Cell::new(3, 3)
        );
        controller.snapshot.npcs.clear();
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 3)));
        controller.snapshot.npcs = vec![penguin(21, 1, 2)];
        controller.advance_npc_finder();
        let view = controller.view_model();
        assert_eq!(view.route.unwrap().target, Cell::new(1, 2));
        assert_eq!(
            view.npc_finder.found_target(),
            Some((Cell::new(1, 2), true, true))
        );
        controller.apply(UiAction::DismissNpcFinder);
        controller.snapshot.npcs = vec![penguin(21, 2, 2), penguin(42, 1, 1)];
        controller.advance_npc_finder();
        assert_eq!(
            controller.view_model().route.unwrap().target,
            Cell::new(2, 2)
        );
        controller.snapshot.npcs = vec![penguin(42, 1, 1)];
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(controller.npc_finder_notification_serial(), 1);
    }

    #[test]
    fn npc_finder_clicking_the_tracked_marker_keeps_following_the_moving_target() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            name: "冰企鹅".into(),
            exact: false,
        });
        controller.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "冰企鹅".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 123,
        }];
        controller.advance_npc_finder();
        controller.apply(UiAction::DismissNpcFinder);
        controller.apply(UiAction::NavigateMarker {
            key: "npc:1:2".into(),
            cell: Cell::new(1, 2),
        });
        controller.snapshot.npcs[0].east = 2;
        controller.advance_npc_finder();
        assert_eq!(
            controller.view_model().route.unwrap().target,
            Cell::new(2, 2)
        );
        controller.apply(UiAction::SelectItem {
            key: "npc:2:2".into(),
            cell: Cell::new(2, 2),
        });
        controller.snapshot.npcs[0].east = 3;
        controller.advance_npc_finder();
        assert_eq!(
            controller.view_model().route.unwrap().target,
            Cell::new(3, 2)
        );
    }

    #[test]
    fn npc_finder_reselects_latest_position_after_cancel_and_allows_list_toggle() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            name: "冰企鹅".into(),
            exact: false,
        });
        controller.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "冰企鹅".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 123,
        }];
        controller.advance_npc_finder();
        controller.apply(UiAction::DismissNpcFinder);
        controller.apply(UiAction::CancelNavigation);
        controller.snapshot.npcs[0].east = 2;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), None);
        assert_eq!(controller.npc_finder.visible_cell(), Some(Cell::new(2, 2)));
        let click = || UiAction::SelectItem {
            key: "npc:2:2".into(),
            cell: Cell::new(2, 2),
        };
        controller.apply(click());
        assert!(controller.following_npc());
        assert_eq!(
            controller.view_model().selected_key.as_deref(),
            Some("npc:2:2")
        );
        controller.apply(click());
        assert_eq!(controller.tracker.target(), None);
    }

    #[test]
    fn npc_finder_updates_route_and_keeps_distant_position_after_dismissal() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_square_map(&temp, 10);
        controller.snapshot.player = Some(Cell::new(9, 9));
        controller.settings.npc_visible = false;
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            exact: false,
            name: "医师".into(),
        });
        let doctor = |east| cg_adapter_api::Npc {
            name: "医师".into(),
            east,
            south: 2,
            unit_id: 17,
            model_id: 1,
        };
        controller.snapshot.npcs = vec![doctor(1)];
        controller.advance_npc_finder();
        assert!(controller.should_read_npcs());
        controller.snapshot.npcs = vec![doctor(2)];
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(controller.selected_cell, Some(Cell::new(2, 2)));
        assert_eq!(
            controller.route.as_ref().unwrap().path.last(),
            Some(&Cell::new(2, 2))
        );
        controller.snapshot.npcs.clear();
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(
            controller.npc_finder_view().found_target(),
            Some((Cell::new(2, 2), true, true))
        );
        assert!(matches!(
            controller.npc_finder_view().state,
            NpcFinderViewState::Found {
                in_sight: false,
                ..
            }
        ));
        controller.apply(UiAction::DismissNpcFinder);
        assert!(controller.should_read_npcs());
        controller.snapshot.npcs = vec![doctor(3)];
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 2)));
        assert_eq!(
            controller.npc_finder_view().state,
            NpcFinderViewState::Acknowledged {
                target_name: "医师".into()
            }
        );
        assert_eq!(controller.npc_finder_notification_serial(), 1);
        controller.apply(UiAction::CancelNavigation);
        assert!(controller.should_read_npcs());
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:新图 Name:角色 Hp:100",
            memory_identity: None,
            map_path: Some("map-b"),
        });
        controller.snapshot.npcs.clear();
        controller.advance_npc_finder();
        assert!(controller.npc_finder.searching());
        assert_eq!(controller.tracker.target(), None);
        assert_eq!(controller.npc_finder_view().found_target(), None);
        controller.apply(UiAction::StopNpcFinder);
        assert!(!controller.should_read_npcs());
        controller.snapshot.npcs = vec![doctor(2)];
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), None);
        assert_eq!(controller.npc_finder_notification_serial(), 1);
    }

    #[test]
    fn npc_finder_updates_card_without_replacing_manual_navigation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            exact: false,
            name: "医师".into(),
        });
        controller.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "医师".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 1,
        }];
        controller.advance_npc_finder();
        controller.apply(UiAction::Navigate(Cell::new(1, 2)));
        controller.snapshot.npcs[0].east = 2;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert_eq!(
            controller.npc_finder_view().found_target(),
            Some((Cell::new(2, 2), true, false))
        );
        controller.apply(UiAction::CancelNavigation);
        controller.snapshot.npcs[0].east = 3;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), None);
        controller.apply(UiAction::NavigateNpcFinder);
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 2)));
        controller.snapshot.npcs[0].east = 1;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert_eq!(controller.npc_finder_notification_serial(), 1);
        controller.apply(UiAction::Navigate(Cell::new(3, 3)));
        controller.apply(UiAction::StopNpcFinder);
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 3)));
    }

    #[test]
    fn npc_finder_follows_previous_route_until_new_search_matches() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            exact: false,
            name: "医师".into(),
        });
        controller.snapshot.npcs = vec![cg_adapter_api::Npc {
            name: "医师".into(),
            east: 1,
            south: 2,
            unit_id: 17,
            model_id: 1,
        }];
        controller.advance_npc_finder();
        controller.apply(UiAction::StartNpcFinder {
            continuous: false,
            exact: false,
            name: "护士".into(),
        });
        controller.snapshot.npcs[0].east = 2;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert!(controller.npc_finder.searching());
        controller.snapshot.npcs[0].name = "护士".into();
        controller.snapshot.npcs[0].east = 3;
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 2)));
        assert_eq!(controller.npc_finder_notification_serial(), 2);
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:新图 Name:角色 Hp:100",
            memory_identity: None,
            map_path: Some("other-map"),
        });
        controller.snapshot.npcs[0].east = 1;
        controller.snapshot.npcs[0].unit_id = 88;
        controller.loaded.as_mut().unwrap().key = "other-map".into();
        controller.advance_npc_finder();
        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
        assert_eq!(controller.npc_finder_notification_serial(), 3);
        assert_eq!(
            controller.npc_finder_view().found_target(),
            Some((Cell::new(1, 2), true, true))
        );
        controller.apply(UiAction::StopNpcFinder);
        assert_eq!(controller.tracker.target(), None);
        assert_eq!(
            controller.npc_finder_view().state,
            NpcFinderViewState::Hidden
        );
    }

    #[test]
    fn single_clicking_a_user_annotation_starts_navigation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);

        controller.apply(UiAction::NavigateMarker {
            key: "annotation:task-npc".to_owned(),
            cell: Cell::new(2, 2),
        });

        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert_eq!(controller.selected_cell, Some(Cell::new(2, 2)));
        assert_eq!(
            controller.tracker.selected_item(),
            Some("annotation:task-npc")
        );
        assert!(controller.route.is_some());
    }

    #[test]
    fn double_click_navigation_clears_the_list_selection() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::SelectItem {
            key: "stair:2:2".to_owned(),
            cell: Cell::new(2, 2),
        });

        controller.apply(UiAction::Navigate(Cell::new(3, 1)));

        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 1)));
        assert_eq!(controller.tracker.selected_item(), None);
        assert_eq!(controller.selected_cell, Some(Cell::new(3, 1)));
        assert_eq!(
            controller
                .route
                .as_ref()
                .and_then(|route| route.path.last().copied()),
            Some(Cell::new(3, 1))
        );
    }

    #[test]
    fn zoom_is_saved_for_the_visible_map() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);

        controller.apply(UiAction::SetZoom(2.5));

        assert_eq!(controller.current_zoom, 2.5);
        assert_eq!(
            controller.settings.map_zooms.get("map\\0\\1.dat"),
            Some(&2.5)
        );
    }

    #[test]
    fn zoom_burst_is_coalesced_and_flushed_on_map_change_and_exit() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        let start = Instant::now();
        let path = r"map\0\1.dat";
        for tick in 0..=150 {
            let now = start + Duration::from_millis(20 * tick);
            c.set_zoom(1.0 + tick as f32 / 50.0, now);
            c.save_zoom_if_due(now);
        }
        let due = start + Duration::from_secs(3) + ZOOM_SAVE_DELAY;
        c.save_zoom_if_due(due - Duration::from_millis(1));
        assert!(!c.settings_store.exists());
        c.save_zoom_if_due(due);
        assert_eq!(c.settings_store.load().map_zooms[path], 4.0);
        assert!(c.zoom_save_due.is_none());

        c.set_zoom(2.5, due);
        c.load_map(r"map\0\2.dat");
        assert_eq!(c.settings_store.load().map_zooms[path], 2.5);
        assert!(c.zoom_save_due.is_none());
        c.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:测试 Name:角色 Hp:100",
            memory_identity: None,
            map_path: Some(r"map\0\2.dat"),
        });
        c.apply(UiAction::SetZoom(3.0));
        c.flush_settings();
        let saved = c.settings_store.load();
        assert_eq!(saved.map_zooms[path], 2.5);
        assert_eq!(saved.map_zooms[r"map\0\2.dat"], 3.0);
        assert!(c.zoom_save_due.is_none());
    }

    #[test]
    fn escaping_an_automatic_clue_target_suppresses_it_for_that_map_session() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.clues.push(MapClue {
            name: "宝箱".to_owned(),
            east: 3,
            south: 3,
            source_map_path: "map\\0\\1.dat".to_owned(),
            source_map_name: "测试".to_owned(),
            observed_at: unix_now(),
        });
        let clues = vec![cg_clues::CoordinateClue::new("宝箱", 3, 3)];
        controller.trigger_automatic_clue_target("map\\0\\1.dat", &clues);
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 3)));
        assert!(controller.automatic_clue_disabled_maps.is_empty());

        controller.apply(UiAction::CancelNavigation);
        controller.trigger_automatic_clue_target("map\\0\\1.dat", &clues);

        assert_eq!(controller.tracker.target(), None);
        assert!(controller
            .automatic_clue_disabled_maps
            .contains("map\\0\\1.dat"));
    }

    #[test]
    fn manual_navigation_takes_priority_over_automatic_clues() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.clues.push(MapClue {
            name: "远标".to_owned(),
            east: 3,
            south: 3,
            source_map_path: "map\\0\\1.dat".to_owned(),
            source_map_name: "测试".to_owned(),
            observed_at: unix_now(),
        });

        controller.apply(UiAction::Navigate(Cell::new(1, 2)));
        let clues = vec![cg_clues::CoordinateClue::new("远标", 3, 3)];
        controller.trigger_automatic_clue_target("map\\0\\1.dat", &clues);

        assert_eq!(controller.tracker.target(), Some(Cell::new(1, 2)));
    }

    #[test]
    fn stopping_detection_clears_the_current_navigation_goal() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::Navigate(Cell::new(2, 2)));

        controller.apply(UiAction::Stop);

        assert!(!controller.tracker.is_running());
        assert_eq!(controller.tracker.target(), None);
        assert!(controller.route.is_none());
    }

    #[test]
    fn window_selection_is_locked_while_detection_is_running_and_unlocks_on_stop() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);

        assert!(controller.view_model().detection_running);

        controller.apply(UiAction::Stop);

        assert!(!controller.view_model().detection_running);
    }

    #[test]
    fn trail_starts_here_and_preserves_navigation_when_hidden_paused_or_cleared() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        let goal = Cell::new(3, 3);
        c.apply(UiAction::Navigate(goal));
        let walk = |c: &mut AppController, x| {
            c.snapshot.player = Some(Cell::new(x, 0));
            c.record_trail_position();
        };
        walk(&mut c, 1);
        c.apply(UiAction::SetTrailRecording(true));
        walk(&mut c, 2);
        assert_eq!(
            *c.view_model().trail.segments,
            [[Cell::new(1, 0), Cell::new(2, 0)]]
        );
        c.apply(UiAction::SetTrailVisible(false));
        walk(&mut c, 3);
        let view = c.view_model();
        assert!(view.trail.hidden && view.trail.recording);
        assert_eq!(view.trail.steps, 2);
        c.apply(UiAction::SetTrailRecording(false));
        walk(&mut c, 2);
        c.apply(UiAction::SetTrailRecording(true));
        assert_eq!(c.view_model().trail.steps, 2);
        c.apply(UiAction::ClearCurrentTrail);
        assert!(c.view_model().trail.segments.is_empty());
        walk(&mut c, 1);
        assert_eq!(c.view_model().trail.steps, 1);
        assert_eq!(c.view_model().route.unwrap().target, goal);
        walk(&mut c, -1);
        walk(&mut c, 0);
        assert_eq!(c.view_model().trail.steps, 1);
        c.apply(UiAction::Stop);
        let trail = c.view_model().trail;
        assert!(!trail.recording && trail.map_count == 0);
    }

    #[test]
    fn checkbox_preferences_are_saved_and_reloaded() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let settings_path = temp.path().join("settings.json");
        controller.settings_store =
            SettingsStore::new(settings_path.clone(), settings_path.clone());

        controller.apply(UiAction::SetNpcVisible(false));
        assert!(controller.view_model().ground_items_visible);
        controller.apply(UiAction::SetGroundItemsVisible(false));
        controller.apply(UiAction::SetFollow(false));
        controller.apply(UiAction::SetStairGuidance(false));
        assert!(!controller.view_model().sight_visible);
        controller.apply(UiAction::SetSightVisible(true));

        let view = controller.view_model();
        assert!(!view.npc_visible);
        assert!(!view.ground_items_visible);
        assert!(!view.follow_player);
        assert!(!view.stair_guidance);
        assert!(view.sight_visible);
        let reloaded = SettingsStore::new(settings_path.clone(), settings_path).load();
        assert!(!reloaded.npc_visible);
        assert!(!reloaded.ground_items_visible);
        assert!(!reloaded.follow_player);
        assert!(!reloaded.stair_guidance);
        assert!(reloaded.sight_visible);
        assert!(!temp.path().join("fallback.json").exists());
    }

    #[test]
    fn runtime_portals_are_added_to_the_visible_marker_scene() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.snapshot.portals.push(cg_game::entities::Portal {
            east: 116,
            south: 64,
            unit_id: 24286,
            model_id: 0,
        });

        let view = controller.view_model();
        let scene = view.scene.expect("visible scene");

        assert!(scene.stairs.iter().any(|point| {
            point.cell == Cell::new(116, 64) && point.kind == MarkerKind::CaveEntrance
        }));
    }

    #[test]
    fn only_the_nearest_teleport_stone_is_shown_in_a_shared_arena_map() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.loaded.as_mut().unwrap().stairs = vec![
            StairPoint {
                cell: Cell::new(1, 1),
                kind: MarkerKind::TeleportStone,
            },
            StairPoint {
                cell: Cell::new(3, 2),
                kind: MarkerKind::TeleportStone,
            },
        ];

        let scene = controller.view_model().scene.expect("visible scene");
        assert_eq!(scene.stairs.len(), 1);
        assert_eq!(scene.stairs[0].cell, Cell::new(1, 1));

        controller.snapshot.player = Some(Cell::new(3, 3));
        let scene = controller.view_model().scene.expect("visible scene");
        assert_eq!(scene.stairs.len(), 1);
        assert_eq!(scene.stairs[0].cell, Cell::new(3, 2));
    }

    #[test]
    fn unchanged_player_and_target_reuse_the_same_route_plan() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::Navigate(Cell::new(3, 3)));
        let first = Arc::clone(controller.route.as_ref().expect("initial route"));

        controller.rebuild_route();

        assert!(Arc::ptr_eq(
            &first,
            controller.route.as_ref().expect("cached route")
        ));
    }

    #[test]
    fn walking_a_known_route_reuses_the_plan_until_the_terrain_or_target_changes() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        c.loaded.as_mut().unwrap().terrain = Arc::new(TerrainMap::from_kinds(
            512,
            512,
            vec![CellKind::Walkable; 512 * 512],
        ));
        c.apply(UiAction::Navigate(Cell::new(150, 0)));
        let initial = Arc::as_ptr(c.route.as_ref().unwrap());
        for x in 1..=100 {
            let player = Cell::new(x, 0);
            c.snapshot.player = Some(player);
            c.rebuild_route();
            let plan = c.route.as_ref().unwrap();
            assert_eq!(Arc::as_ptr(plan), initial);
            assert_eq!(plan.path.first(), Some(&player));
            assert_eq!(plan.path.len(), 151 - x as usize);
        }
        c.loaded.as_mut().unwrap().revision += 1;
        c.snapshot.player = Some(Cell::new(104, 0));
        c.rebuild_route();
        let updated = Arc::clone(c.route.as_ref().unwrap());
        assert_ne!(Arc::as_ptr(&updated), initial);
        c.apply(UiAction::Navigate(Cell::new(120, 0)));
        assert_eq!(
            c.route.as_ref().unwrap().path.last(),
            Some(&Cell::new(120, 0))
        );
        assert!(!Arc::ptr_eq(c.route.as_ref().unwrap(), &updated));
    }

    #[test]
    fn unknown_and_approximate_routes_are_rechecked_on_movement() {
        let temp = TempDir::new().unwrap();
        for kind in [CellKind::Unexplored, CellKind::Wall] {
            let mut c = controller_with_map(&temp);
            c.loaded.as_mut().unwrap().terrain = Arc::new(TerrainMap::from_kinds(
                3,
                1,
                vec![CellKind::Walkable, kind, CellKind::Walkable],
            ));
            c.apply(UiAction::Navigate(Cell::new(2, 0)));
            let route = c.route.as_ref().unwrap();
            assert!(route.uses_unknown || route.approximate);
            let first = Arc::as_ptr(route);
            c.snapshot.player = Some(route.path[1]);
            c.rebuild_route();
            assert_ne!(first, Arc::as_ptr(c.route.as_ref().unwrap()));
        }
    }

    #[test]
    fn moving_the_player_recomputes_the_route() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::Navigate(Cell::new(3, 3)));
        let first = Arc::clone(controller.route.as_ref().expect("initial route"));
        controller.snapshot.player = Some(Cell::new(1, 0));

        controller.rebuild_route();

        assert!(!Arc::ptr_eq(
            &first,
            controller.route.as_ref().expect("recomputed route")
        ));
    }

    #[test]
    fn compact_layout_migration_runs_once_and_then_preserves_user_resizing() {
        let mut settings = Settings {
            window: Some(WindowBounds {
                x: 120,
                y: 80,
                width: 1280,
                height: 800,
            }),
            ..Settings::default()
        };

        assert!(migrate_window_layout(&mut settings));
        assert_eq!(
            settings.window,
            Some(WindowBounds {
                x: 120,
                y: 80,
                width: DEFAULT_WINDOW_SIZE[0] as u32,
                height: DEFAULT_WINDOW_SIZE[1] as u32,
            })
        );
        assert_eq!(settings.window_layout_version, WINDOW_LAYOUT_VERSION);

        let resized = WindowBounds {
            width: 900,
            height: 650,
            ..settings.window.unwrap()
        };
        settings.window = Some(resized);
        assert!(!migrate_window_layout(&mut settings));
        assert_eq!(settings.window, Some(resized));
    }

    #[test]
    fn compact_layout_migration_restores_the_new_minimum_size() {
        let mut settings = Settings {
            window: Some(WindowBounds {
                x: 20,
                y: 30,
                width: 320,
                height: 240,
            }),
            ..Settings::default()
        };

        assert!(migrate_window_layout(&mut settings));
        let bounds = settings.window.unwrap();
        assert_eq!(
            (bounds.width, bounds.height),
            (MIN_WINDOW_SIZE[0] as u32, MIN_WINDOW_SIZE[1] as u32)
        );
    }

    #[test]
    fn detected_bluecg_directory_follows_selection_and_respects_manual_changes() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let game = |pid: u32| {
            let path = temp.path().join(format!("水蓝 魔力 {pid}"));
            std::fs::create_dir_all(path.join("map")).unwrap();
            std::fs::write(path.join("bluecg.exe"), b"stub").unwrap();
            path
        };
        let first = game(42);
        let second = game(73);
        controller
            .settings
            .set_client_dir(ClientKind::BlueCg, second.clone());
        controller.clue_initialized = true;
        controller.detect_bluecg_directory(&[73, 42], |pid| {
            assert_eq!(pid, 42);
            Some(first.clone())
        });
        assert!(controller.loaded.is_none());
        assert!(!controller.clue_initialized);
        assert_eq!(controller.settings_store.load().cg_dir, Some(first.clone()));
        assert_eq!(
            controller.view_model().cg_dir,
            Some(first.display().to_string())
        );

        let manual = game(77);
        controller.apply(UiAction::SetGameDirectory {
            client: ClientKind::BlueCg,
            directory: manual.display().to_string(),
        });
        controller.detect_bluecg_directory(&[42, 73], |_| panic!("already identified"));
        assert_eq!(controller.settings.cg_dir.as_ref(), Some(&manual));

        controller.tracker.stop();
        controller.apply(UiAction::SelectWindow(73));
        controller.detect_bluecg_directory(&[42, 73], |_| None);
        assert_eq!(controller.settings.cg_dir.as_ref(), Some(&manual));
        controller.detect_bluecg_directory(&[42, 73], |pid| {
            assert_eq!(pid, 73);
            Some(second.clone())
        });
        assert_eq!(controller.settings_store.load().cg_dir, Some(second));
    }

    #[test]
    fn bluecg_directory_can_be_found_before_a_window_appears_without_guessing_between_installs() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.tracker.stop();
        controller.selected_process_id = None;
        controller.windows.clear();
        controller.detect_bluecg_directory(&[], |_| unreachable!());
        controller.detect_bluecg_directory(&[8, 9], |pid| Some(temp.path().join(pid.to_string())));
        assert_eq!(controller.settings.cg_dir, None);
        let root = temp.path().join("BlueCG");
        controller.detect_bluecg_directory(&[8, 9], |_| Some(root.clone()));
        assert_eq!(controller.settings.cg_dir.as_ref(), Some(&root));
        controller.detect_bluecg_directory(&[], |_| unreachable!());
        assert_eq!(controller.directory_process_id, None);
        assert_eq!(controller.settings.cg_dir, Some(root));
    }

    #[cfg(windows)]
    #[test]
    fn running_bluecg_directory_is_detected_and_saved_when_configured_for_live_testing() {
        let Some(expected) = std::env::var_os("HEIMOWAN_MAP_CGDIR").map(PathBuf::from) else {
            return;
        };
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.tracker.stop();
        let (_, pids) = list_game_windows_and_bluecg_pids();
        let pid = pids
            .iter()
            .copied()
            .find(|&pid| {
                bluecg_process_directory(pid).is_some_and(|dir| {
                    dir.canonicalize().unwrap() == expected.canonicalize().unwrap()
                })
            })
            .expect("expected a running bluecg.exe from the configured directory");
        controller.apply(UiAction::SelectWindow(pid));
        controller.poll_if_due();
        let saved = controller.settings_store.load();
        assert_eq!(controller.directory_process_id, Some(pid));
        assert_eq!(
            saved
                .client_dir(ClientKind::BlueCg)
                .unwrap()
                .canonicalize()
                .unwrap(),
            expected.canonicalize().unwrap()
        );
        assert_eq!(saved.cg_dir, controller.settings.cg_dir);
    }

    #[test]
    fn game_directory_changes_are_validated_and_saved_immediately() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let invalid = temp.path().join("not-a-game");
        std::fs::create_dir_all(&invalid).unwrap();

        controller.apply(UiAction::SetGameDirectory {
            client: ClientKind::BlueCg,
            directory: invalid.display().to_string(),
        });

        assert_eq!(controller.settings.cg_dir, None);
        assert!(controller.status_error.is_some());

        let valid = temp.path().join("BlueCG");
        std::fs::create_dir_all(valid.join("map")).unwrap();
        std::fs::write(valid.join("bluecg.exe"), b"stub").unwrap();
        controller.apply(UiAction::SetGameDirectory {
            client: ClientKind::BlueCg,
            directory: valid.display().to_string(),
        });

        assert_eq!(controller.settings.cg_dir.as_deref(), Some(valid.as_path()));
        assert_eq!(controller.status_error, None);
        let saved = SettingsStore::new(
            temp.path().join("portable.json"),
            temp.path().join("fallback.json"),
        )
        .load();
        assert_eq!(saved.cg_dir.as_deref(), Some(valid.as_path()));

        let paused = ClientKind::MainlandClassic3000;
        let previous = temp.path().join("old-install");
        controller.settings.set_client_dir(paused, previous.clone());
        assert!(!clear_invalid_game_directories(&mut controller.settings));
        controller.save_settings();
        let classic = temp.path().join("魔力宝贝怀旧");
        std::fs::create_dir_all(classic.join("map")).unwrap();
        std::fs::write(classic.join("cg_se_3000.exe"), b"stub").unwrap();
        controller.apply(UiAction::SetGameDirectory {
            client: paused,
            directory: classic.display().to_string(),
        });
        assert_eq!(
            controller.settings.client_dir(paused),
            Some(previous.as_path())
        );
        let reloaded = controller.settings_store.load();
        assert_eq!(reloaded.client_dir(paused), Some(previous.as_path()));
        assert_eq!(reloaded.cg_dir.as_deref(), Some(valid.as_path()));
    }

    #[cfg(feature = "client-classic-3000")]
    #[test]
    fn classic_view_enables_native_npcs_gathering_and_hides_bluecg_only_overlays() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.windows = vec![WindowInfo {
            process_id: 42,
            title: "魔力宝贝 3.0.0 [牧羊座 II]".to_owned(),
            client: ClientKind::MainlandClassic3000,
        }];
        controller.selected_process_id = Some(42);
        controller.loaded.as_mut().unwrap().client = ClientKind::MainlandClassic3000;
        controller.loaded.as_mut().unwrap().key = r"map\0\100.dat".to_owned();
        controller.guide = GuideState::load_for_profile(
            temp.path().join("classic-guide"),
            ClientKind::MainlandClassic3000,
        );
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "魔力宝贝 3.0.0 [牧羊座 II] Map:芙蕾雅 Name:角色 Hp:100",
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some(r"map\0\100.dat"),
        });
        controller.settings.gathering_visible = true;

        let view = controller.view_model();

        assert_eq!(view.active_client, ClientKind::MainlandClassic3000);
        assert!(view.npc_supported);
        assert!(!view.support_author_available);
        assert!(view.library.server_content_available);
        assert_eq!(
            view.gathering.available_skills,
            vec![
                GatheringSkill::Mining,
                GatheringSkill::Hunting,
                GatheringSkill::Logging,
            ]
        );
        let scene = view.scene.expect("classic scene");
        assert_eq!(scene.gathering.len(), 23);
        assert!(
            scene
                .gathering
                .iter()
                .any(|point| point.item_id == "logging:apple-mint"
                    && point.cell == Cell::new(500, 85))
        );
        assert!(scene
            .gathering
            .iter()
            .all(|point| point.item_id != "hunting:soybean"
                && !point.item_id.starts_with("cutting:")));
        let area_items: Vec<_> = view
            .gathering_areas
            .iter()
            .map(|area| area.item_id.as_str())
            .collect();
        for expected in [
            "logging:lightwood",
            "hunting:tomato",
            "hunting:flour",
            "hunting:milk",
            "hunting:sugar",
        ] {
            assert!(area_items.contains(&expected));
        }
        assert!(view.map_annotations.is_empty());
        assert!(view.live_annotations.is_empty());
        assert!(view.live_routes.is_empty());
    }

    #[test]
    fn bluecg_view_exposes_all_four_gathering_categories_including_cutting() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.gathering_visible = true;

        let view = controller.view_model();
        assert!(view.support_author_available);
        assert_eq!(
            view.gathering.available_skills,
            vec![
                GatheringSkill::Mining,
                GatheringSkill::Hunting,
                GatheringSkill::Logging,
                GatheringSkill::Cutting,
            ]
        );

        controller.apply(UiAction::SetGatheringSkill(GatheringSkill::Cutting));
        let cutting = controller.view_model().gathering;
        assert_eq!(cutting.skill, GatheringSkill::Cutting);
        assert_eq!(cutting.items.len(), 11);
        assert!(cutting
            .items
            .iter()
            .all(|item| item.id.starts_with("cutting:")));
    }

    #[test]
    fn window_bounds_are_cached_while_moving_and_flushed_on_exit() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let bounds = cg_settings::WindowBounds {
            x: 120,
            y: 80,
            width: 1280,
            height: 800,
        };

        controller.set_window_bounds(bounds);

        assert_eq!(controller.window_bounds(), Some(bounds));
        assert!(!temp.path().join("portable.json").exists());
        controller.flush_settings();
        assert!(temp.path().join("portable.json").exists());
    }

    #[test]
    fn switching_theme_recolors_the_loaded_map_pixels() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        for (dark_mode, revision) in [(true, 2), (false, 3)] {
            controller.apply(UiAction::SetDarkMode(dark_mode));
            let scene = controller.view_model().scene.expect("visible map");
            let theme = cg_ui::theme::Theme::for_dark_mode(dark_mode);
            assert_eq!(scene.pixels.pixel(0, 0), theme.walkable.to_array());
            assert_eq!(scene.revision, revision);
        }
    }

    #[test]
    fn process_access_failure_is_reported_as_an_error_not_waiting_for_login() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Simplified;
        controller.tracker = DetectionTracker::default();
        controller.tracker.start(42);
        controller.status_error = Some("需要管理员权限".to_owned());

        let view = controller.view_model();

        assert_eq!(
            view.connection,
            ConnectionStatus::Error("需要管理员权限".to_owned())
        );
        assert_eq!(view.status_error.as_deref(), Some("需要管理员权限"));
    }

    #[test]
    fn game_text_is_converted_for_display_and_can_be_restored_to_original() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Simplified;
        controller.settings.npc_visible = true;
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:法蘭城 Name:舊角色 Hp:100",
            memory_identity: None,
            map_path: Some("map\\0\\1.dat"),
        });
        controller.snapshot.map_name = "法蘭城".to_owned();
        controller.snapshot.npcs = vec![cg_game::entities::Npc {
            east: 2,
            south: 2,
            name: "遺失物使者".to_owned(),
            unit_id: 1,
            model_id: 1,
        }];
        controller.settings.clues.push(MapClue {
            name: "雲煙山嶺".to_owned(),
            east: 3,
            south: 3,
            source_map_path: "map\\0\\1.dat".to_owned(),
            source_map_name: "法蘭城".to_owned(),
            observed_at: unix_now(),
        });

        let simplified = controller.view_model();
        let simplified_scene = simplified.scene.as_ref().expect("visible scene");

        assert_eq!(
            simplified.chinese_script,
            cg_core::chinese::ChineseScript::Simplified
        );
        assert_eq!(simplified.identity_display, "露比 I · 旧角色");
        assert!(controller.window_title().contains("旧角色"));
        assert_eq!(simplified.map_name, "法兰城");
        assert_eq!(simplified_scene.npcs[0].name, "遗失物使者");
        assert_eq!(simplified_scene.clues[0].name, "云烟山岭");

        controller.apply(UiAction::SetChineseScript(
            cg_core::chinese::ChineseScript::Traditional,
        ));
        let original = controller.view_model();
        let original_scene = original.scene.as_ref().expect("visible scene");

        assert_eq!(
            original.chinese_script,
            cg_core::chinese::ChineseScript::Traditional
        );
        assert_eq!(original.identity_display, "露比 I · 舊角色");
        assert!(controller.window_title().contains("舊角色"));
        assert_eq!(original.map_name, "法蘭城");
        assert_eq!(original_scene.npcs[0].name, "遺失物使者");
        assert_eq!(original_scene.clues[0].name, "雲煙山嶺");
    }

    #[test]
    fn new_world_map_batch_replaces_the_previous_automatic_target() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.trigger_automatic_clue_target(
            "map\\0\\1.dat",
            &[cg_clues::CoordinateClue::new("旧目标", 3, 3)],
        );
        assert_eq!(controller.tracker.target(), Some(Cell::new(3, 3)));
        assert!(controller.automatic_target);

        controller.trigger_automatic_clue_target(
            "map\\0\\1.dat",
            &[cg_clues::CoordinateClue::new("新目标", 0, 3)],
        );

        assert_eq!(controller.tracker.target(), Some(Cell::new(0, 3)));
        assert!(controller.automatic_target);
    }

    #[test]
    fn new_world_map_batch_at_player_position_clears_stale_automatic_target() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.trigger_automatic_clue_target(
            "map\\0\\1.dat",
            &[cg_clues::CoordinateClue::new("旧目标", 3, 3)],
        );

        controller.trigger_automatic_clue_target(
            "map\\0\\1.dat",
            &[cg_clues::CoordinateClue::new("当前位置", 0, 0)],
        );

        assert_eq!(controller.tracker.target(), None);
        assert!(!controller.automatic_target);
    }

    #[test]
    fn software_ui_messages_switch_scripts_without_restarting() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Simplified;
        controller.status_error = Some("需要管理员权限".to_owned());

        let simplified = controller.view_model();
        assert_eq!(simplified.status_text(), "连接异常");
        assert_eq!(
            simplified.connection,
            ConnectionStatus::Error("需要管理员权限".to_owned())
        );

        controller.apply(UiAction::SetChineseScript(
            cg_core::chinese::ChineseScript::Traditional,
        ));
        let traditional = controller.view_model();

        assert_eq!(
            traditional.status_text(),
            cg_core::chinese::ui_text("连接异常", cg_core::chinese::ChineseScript::Traditional)
        );
        assert_eq!(
            traditional.connection,
            ConnectionStatus::Error(cg_core::chinese::ui_text(
                "需要管理员权限",
                cg_core::chinese::ChineseScript::Traditional
            ))
        );
    }

    #[test]
    fn escape_disables_world_map_auto_navigation_case_insensitively() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let clue = [cg_clues::CoordinateClue::new("宝箱", 3, 3)];
        controller.trigger_automatic_clue_target("map\\0\\1.dat", &clue);
        controller.apply(UiAction::CancelNavigation);

        controller.trigger_automatic_clue_target("MAP\\0\\1.DAT", &clue);

        assert_eq!(controller.tracker.target(), None);
    }

    #[test]
    fn different_world_map_names_on_one_cell_keep_distinct_selection_keys() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        for name in ["入口", "出口"] {
            controller.settings.clues.push(MapClue {
                name: name.to_owned(),
                east: 2,
                south: 2,
                source_map_path: "map\\0\\1.dat".to_owned(),
                source_map_name: "测试".to_owned(),
                observed_at: unix_now(),
            });
        }

        let view = controller.view_model();
        let clues = &view.scene.expect("visible scene").clues;

        assert_eq!(clues.len(), 2);
        assert_ne!(clues[0].key, clues[1].key);
    }

    #[test]
    fn arrival_point_excludes_the_incoming_stair_from_automatic_world_map_target() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.record_map_arrival("map\\0\\1.dat", Some(Cell::new(3, 3)));
        controller.snapshot.player = Some(Cell::new(1, 1));

        controller.trigger_automatic_clue_target(
            "map\\0\\1.dat",
            &[
                cg_clues::CoordinateClue::new("入口楼梯", 3, 3),
                cg_clues::CoordinateClue::new("其他标点", 0, 3),
            ],
        );

        assert_eq!(controller.tracker.target(), Some(Cell::new(0, 3)));
    }

    #[test]
    fn entering_a_new_layer_records_a_new_arrival_point_only_once() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.record_map_arrival("map\\1\\3\\100.dat", Some(Cell::new(8, 9)));
        controller.record_map_arrival("MAP\\1\\3\\100.DAT", Some(Cell::new(1, 1)));
        assert_eq!(controller.arrival_cell, Some(Cell::new(8, 9)));

        controller.record_map_arrival("map\\1\\3\\101.dat", Some(Cell::new(4, 5)));
        assert_eq!(controller.arrival_cell, Some(Cell::new(4, 5)));
    }

    #[test]
    fn gathering_double_click_reuses_the_existing_route_planner() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let map = MapData {
            width: 100,
            height: 100,
            ground: vec![1; 10_000],
            objects: vec![0; 10_000],
            flags: vec![0xC000; 10_000],
        };
        let terrain = Arc::new(TerrainMap::classify(&map, &cg_map::GraphicCatalog::new()));
        let pixels = Arc::new(MapPixels::from_kinds(
            100,
            100,
            terrain.kinds(),
            MapColors::default(),
        ));
        let loaded = controller.loaded.as_mut().unwrap();
        loaded.key = r"map\0\11000.dat".to_owned();
        loaded.terrain = terrain;
        loaded.pixels = pixels;
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:維諾亞洞穴 Name:角色 Hp:100",
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some(r"map\0\11000.dat"),
        });

        controller.apply(UiAction::NavigateGathering {
            location_id: "mining:gold:r021:1:11000:53:9".to_owned(),
        });

        assert_eq!(controller.tracker.target(), Some(Cell::new(53, 9)));
        assert!(controller.route.is_some());
        assert_eq!(controller.selected_cell, Some(Cell::new(53, 9)));
        assert_eq!(controller.view_model().gathering.message, None);
    }

    #[test]
    fn main_map_annotation_layers_are_filtered_independently() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller
            .guide
            .add_annotation(
                "personal",
                r"map\0\1.dat",
                AnnotationKind::Npc,
                Cell::new(1, 1),
                "任务 NPC",
                "",
                1,
            )
            .unwrap();
        controller
            .guide
            .add_annotation(
                "personal",
                r"map\0\1.dat",
                AnnotationKind::LevelOneMonster,
                Cell::new(2, 2),
                "1 等怪物",
                "",
                1,
            )
            .unwrap();
        assert_eq!(controller.view_model().live_annotations.len(), 2);

        controller.apply(UiAction::SetAnnotationVisible(AnnotationKind::Npc, false));
        let view = controller.view_model();
        assert_eq!(view.map_annotations.len(), 2);
        assert_eq!(view.live_annotations.len(), 1);
        assert_eq!(
            view.live_annotations[0].kind,
            AnnotationKind::LevelOneMonster
        );
        assert!(!controller.settings.annotation_npc_visible);
        assert!(controller.settings.annotation_monster_visible);
    }

    #[test]
    fn task_step_coordinate_navigates_when_current_loaded_map_contains_the_cell() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller
            .guide
            .learn_runtime_map(None, r"map\0\1.dat", "测试地图", 1);
        let guide = cg_tasks::TaskGuide {
            schema_version: 1,
            id: "task:nav:one".into(),
            title: "导航测试".into(),
            summary: String::new(),
            source: Default::default(),
            created_at: 1,
            updated_at: 1,
            steps: vec![cg_tasks::TaskStep {
                id: "step:nav".into(),
                title: "点击坐标".into(),
                instruction: String::new(),
                optional: false,
                targets: vec![cg_tasks::TaskTarget {
                    id: "target:nav".into(),
                    label: "目标".into(),
                    kind: cg_tasks::TaskTargetKind::Location,
                    map: cg_tasks::TaskMapRef {
                        map_id: None,
                        fallback_path: None,
                        map_name: "测试地图".into(),
                    },
                    cell: Some(Cell::new(2, 1)),
                    note: String::new(),
                }],
                branches: Vec::new(),
            }],
        };
        controller
            .tasks
            .import_text(&cg_tasks::render_share_markdown(&guide).unwrap());
        let draft = controller.tasks.view(None).editor.unwrap().draft;
        controller.tasks.save_draft(draft, 2);

        controller.apply(UiAction::NavigateTaskCoordinate {
            guide_id: guide.id.clone(),
            step_id: "step:nav".into(),
            target_id: "target:nav".into(),
            cell: Cell::new(2, 1),
        });

        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 1)));
        assert_eq!(
            controller.tracker.selected_item(),
            Some("task:task:nav:one:step:nav:target:nav")
        );
    }

    #[test]
    fn gathering_request_outside_the_live_map_never_changes_navigation() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.tracker.set_target(Some(Cell::new(2, 2)));

        controller.apply(UiAction::NavigateGathering {
            location_id: "mining:gold:r022:2:15000:14:41".to_owned(),
        });

        assert_eq!(controller.tracker.target(), Some(Cell::new(2, 2)));
        assert!(controller.view_model().gathering.message.is_some());
    }

    #[test]
    fn main_map_gathering_categories_default_to_all_and_filter_independently() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.loaded.as_mut().unwrap().key = "map\\0\\43000.dat".to_owned();
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:库鲁克斯岛 Name:角色 Hp:100",
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some("map\\0\\43000.dat"),
        });
        controller.settings.gathering_visible = true;

        let view = controller.view_model();
        let scene = view.scene.expect("visible gathering map");
        assert_eq!(scene.gathering.len(), 33);
        let hunting_count = scene
            .gathering
            .iter()
            .filter(|point| point.item_id.starts_with("hunting:"))
            .count();
        let logging_count = scene
            .gathering
            .iter()
            .filter(|point| point.item_id.starts_with("logging:"))
            .count();
        assert!(hunting_count > 0);
        assert!(logging_count > 0);
        assert_eq!(hunting_count + logging_count, scene.gathering.len());

        // Browsing a skill and expanding one item only focuses that item; it
        // must not remove other enabled categories from the main map.
        controller.apply(UiAction::SetGatheringSkill(GatheringSkill::Hunting));
        controller.apply(UiAction::SelectGatheringItem(Some(
            "hunting:onion-special".to_owned(),
        )));
        assert_eq!(controller.view_model().scene.unwrap().gathering.len(), 33);

        controller.apply(UiAction::SetGatheringSkillVisible(
            GatheringSkill::Hunting,
            false,
        ));
        let only_logging = controller.view_model().scene.unwrap().gathering.clone();
        assert_eq!(only_logging.len(), logging_count);
        assert!(only_logging
            .iter()
            .all(|point| point.item_id.starts_with("logging:")));
        assert!(!controller.settings.gathering_hunting_visible);
        assert!(controller.settings.gathering_logging_visible);

        controller.apply(UiAction::SetGatheringSkillVisible(
            GatheringSkill::Hunting,
            true,
        ));
        controller.apply(UiAction::SetGatheringSkillVisible(
            GatheringSkill::Logging,
            false,
        ));
        let only_hunting = controller.view_model().scene.unwrap().gathering.clone();
        assert_eq!(only_hunting.len(), hunting_count);
        assert!(only_hunting
            .iter()
            .all(|point| point.item_id.starts_with("hunting:")));

        controller.apply(UiAction::SetGatheringVisible(false));
        assert!(controller.view_model().scene.unwrap().gathering.is_empty());
    }

    #[test]
    fn main_map_range_notice_follows_enabled_gathering_categories() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.loaded.as_mut().unwrap().key = "map\\0\\100.dat".to_owned();
        controller.tracker.observe(PollInput {
            process_id: 42,
            title: "BlueCG [露比 I] Map:芙蕾雅 Name:角色 Hp:100",
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some("map\\0\\100.dat"),
        });
        controller.settings.gathering_visible = true;
        assert_eq!(
            controller
                .view_model()
                .gathering_areas
                .iter()
                .map(|area| area.item_id.as_str())
                .collect::<Vec<_>>(),
            ["hunting:tomato", "hunting:wyrm"]
        );

        controller.apply(UiAction::SetGatheringSkillVisible(
            GatheringSkill::Hunting,
            false,
        ));
        assert!(controller.view_model().gathering_areas.is_empty());
        controller.apply(UiAction::SetGatheringVisible(false));
        assert!(controller.view_model().gathering_areas.is_empty());
        assert!(controller.view_model().scene.unwrap().gathering.is_empty());
    }

    #[test]
    fn product_window_title_uses_the_new_brand_in_both_scripts() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.tracker = DetectionTracker::default();
        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Simplified;

        assert_eq!(
            controller.window_title(),
            format!("黑魔丸地图助手 v{}", env!("CARGO_PKG_VERSION"))
        );

        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Traditional;
        assert_eq!(
            controller.window_title(),
            format!("黑魔丸地圖助手 v{}", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn classic_product_has_a_distinct_name_and_executable() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.tracker = DetectionTracker::default();
        controller.windows[0].client = ClientKind::MainlandClassic3000;
        controller.settings.game_text_script = cg_core::chinese::ChineseScript::Simplified;

        assert_eq!(
            controller.window_title(),
            format!("黑魔丸怀旧服地图助手 v{}", env!("CARGO_PKG_VERSION"))
        );
        assert_eq!(ClientKind::BlueCg.executable_name(), "heimowan-map.exe");
        assert_eq!(
            ClientKind::MainlandClassic3000.executable_name(),
            "heimowan-map-classic.exe"
        );
        assert_ne!(
            ClientKind::BlueCg.product_name(),
            ClientKind::MainlandClassic3000.product_name()
        );
    }

    #[test]
    fn refreshes_the_same_map_when_the_game_updates_explored_cells() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let relative = "map\\0\\1.dat";
        let full = temp.path().join("map").join("0").join("1.dat");
        write_test_map(&full, 3, 1, &[0xC000, 0, 0xC000]);
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller
            .settings
            .map_zooms
            .insert(relative.to_ascii_lowercase(), 2.5);
        controller.loaded = None;
        controller.load_map(relative);

        let initial = controller.loaded.as_ref().unwrap();
        assert_eq!(CellKind::Unexplored, initial.terrain.kind_at(1, 0));
        assert_eq!(2.5, controller.current_zoom);
        let initial_revision = initial.revision;
        let initial_catalog = initial.catalog.clone();
        controller.automatic_target = true;

        std::fs::write(&full, b"updating").unwrap();
        controller.refresh_loaded_map_if_changed(relative);
        assert_eq!(3, controller.loaded.as_ref().unwrap().terrain.width());
        assert_eq!(
            initial_revision,
            controller.loaded.as_ref().unwrap().revision
        );
        assert_eq!(None, controller.status_error);

        std::thread::sleep(Duration::from_millis(25));
        write_test_map(&full, 3, 1, &[0xC000, 0xC000, 0xC000]);
        controller.refresh_loaded_map_if_changed(relative);

        let refreshed = controller.loaded.as_ref().unwrap();
        assert!(refreshed.revision > initial_revision);
        assert_eq!(3, refreshed.terrain.width());
        assert_eq!(CellKind::Walkable, refreshed.terrain.kind_at(1, 0));
        assert_eq!(CellKind::Walkable, refreshed.terrain.kind_at(2, 0));
        assert!(Arc::ptr_eq(
            initial_catalog.as_ref().unwrap(),
            refreshed.catalog.as_ref().unwrap()
        ));
        assert_eq!(2.5, controller.current_zoom);
        assert!(controller.automatic_target);

        let stable_revision = refreshed.revision;
        let old_stamp = refreshed.source_stamp;
        let file = std::fs::OpenOptions::new().write(true).open(&full).unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        drop(file);
        controller.refresh_loaded_map_if_changed(relative);
        assert_eq!(
            stable_revision,
            controller.loaded.as_ref().unwrap().revision
        );
        assert_ne!(old_stamp, controller.loaded.as_ref().unwrap().source_stamp);
    }

    #[test]
    fn maze_sample_requires_sharing_and_matches_an_independent_native_read() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.snapshot.map_path = Some(SYNC_MAP.into());
        let full = temp.path().join(SYNC_MAP);
        write_test_map_layers(
            &full,
            6,
            1,
            &[1; 6],
            &[0, 12000, 0, 0, 0, 0],
            &[0xc000, 0xc003, 0xc100, 0xc00a, 0, 0xc000],
        );
        let native = MapData::load(&full).unwrap();
        for mode in [CollisionMode::Flags, CollisionMode::GraphicInfo] {
            controller.snapshot.collision_mode = Some(mode);
            controller.online = Online::default();
            controller.load_map(SYNC_MAP);
            assert!(controller.maze_sample.is_none());
            assert!(controller.maze_wait.is_none());
            assert_eq!(controller.loaded.as_ref().unwrap().stairs.len(), 1);

            // Direct loads exercise capture without creating a network worker.
            controller.online = Online::for_loopback(0);
            controller.load_map(SYNC_MAP);
            let expected = MazeSample::capture(
                ClientKind::BlueCg,
                SYNC_MAP,
                &native,
                Cell::new(0, 0),
                Some(mode),
                controller.loaded.as_ref().unwrap().catalog.as_deref(),
            )
            .unwrap();
            assert!(controller.maze_sample.as_ref() == Some(&expected));
            let reads = controller.map_file_reads;
            controller.reload_map(SYNC_MAP, true);
            assert_eq!(controller.map_file_reads, reads + 1);
            assert!(controller.maze_sample.as_ref() == Some(&expected));
            controller.online = Online::default();
            controller.reload_map(SYNC_MAP, true);
            assert!(controller.maze_sample.is_none());
        }
    }

    #[test]
    fn rejected_maze_reads_wait_for_relevant_changes_but_retry_transient_errors() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.snapshot.map_path = Some(SYNC_MAP.into());
        controller.snapshot.collision_mode = Some(CollisionMode::Flags);
        controller.online = Online::for_loopback(0);
        let full = temp.path().join(SYNC_MAP);
        write_test_map(&full, 513, 100, &vec![0xc000; 513 * 100]);
        let poll = |c: &mut AppController| c.refresh_live_map(SYNC_MAP, ClientKind::BlueCg, true);
        for east in 0..20 {
            controller.snapshot.player = Some(Cell::new(east, 0));
            poll(&mut controller);
        }
        assert_eq!(controller.map_file_reads, 1);
        assert!(controller.maze_wait.is_some());
        assert_eq!(controller.loaded.as_ref().unwrap().terrain.width(), 513);

        // The new file fits, but both player positions are still unknown.
        write_test_map(&full, 3, 1, &[0, 0, 0xc000]);
        controller.snapshot.player = Some(Cell::new(0, 0));
        for _ in 0..20 {
            poll(&mut controller);
        }
        assert_eq!(controller.map_file_reads, 2);
        controller.snapshot.player = Some(Cell::new(1, 0));
        poll(&mut controller);
        assert_eq!(controller.map_file_reads, 3);
        controller.snapshot.collision_mode = Some(CollisionMode::GraphicInfo);
        poll(&mut controller);
        assert_eq!(controller.map_file_reads, 4);

        std::fs::write(&full, b"updating").unwrap();
        poll(&mut controller);
        assert!(controller.maze_wait.is_none());
        assert_eq!(controller.map_file_reads, 5);
        write_test_map(&full, 3, 1, &[0, 0xc000, 0xc000]);
        controller.reload_map(SYNC_MAP, true);
        assert!(controller.maze_sample.is_some());
        assert!(controller.maze_wait.is_none());
    }

    #[test]
    fn imported_collision_mode_cannot_replace_missing_native_graphics() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.snapshot.map_path = Some(SYNC_MAP.into());
        controller.snapshot.collision_mode = None;
        controller.online = Online::for_loopback(0);
        write_test_map(&temp.path().join(SYNC_MAP), 2, 1, &[0xc000, 0]);
        let shared = shared_map_path(controller.guide.data_dir(), SYNC_MAP);
        write_test_map(&shared, 2, 1, &[0, 0xc100]);

        // Only the imported wall implies flag collision. No native graphic
        // catalog is available, and movement alone cannot supply one.
        controller.load_map(SYNC_MAP);
        assert!(controller.maze_sample.is_none());
        assert!(controller.maze_wait.is_some());
        controller.snapshot.player = Some(Cell::new(1, 0));
        controller.refresh_live_map(SYNC_MAP, ClientKind::BlueCg, true);
        assert_eq!(controller.map_file_reads, 1);
        controller.snapshot.collision_mode = Some(CollisionMode::Flags);
        controller.refresh_live_map(SYNC_MAP, ClientKind::BlueCg, true);
        assert_eq!(controller.map_file_reads, 2);
        assert!(controller.maze_sample.is_none());
    }

    #[test]
    fn maze_sample_ignores_imported_stairs_and_preserves_rendering() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.online = Online::for_loopback(0);
        let relative = r"map\1\3\2855.dat";
        let local = temp.path().join(relative);
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.snapshot.player = Some(Cell::new(0, 0));
        controller.snapshot.map_path = Some(relative.to_owned());
        controller.snapshot.collision_mode = Some(CollisionMode::Flags);
        write_test_map_layers(
            &local,
            4,
            1,
            &[1; 4],
            &[12000, 0, 0, 0],
            &[0xc003, 0xc100, 0, 0xc000],
        );
        let shared = shared_map_path(controller.guide.data_dir(), relative);
        write_test_map_layers(
            &shared,
            4,
            1,
            &[1; 4],
            &[0, 0, 12002, 0],
            &[0xc000, 0xc000, 0xc003, 0xc000],
        );
        controller.load_map(relative);
        let sample = controller.maze_sample.as_ref().unwrap();
        let encoded = serde_json::to_value(sample).unwrap();
        assert_eq!(encoded["cells"], "U#?.");
        assert_eq!(encoded["map"], "1/3/2855");
        assert!(controller
            .loaded
            .as_ref()
            .unwrap()
            .stairs
            .iter()
            .any(|p| p.cell == Cell::new(2, 0)));
        controller.snapshot.player = Some(Cell::new(2, 0));
        controller.reload_map(relative, true);
        assert!(controller.maze_sample.is_none());
        let revision = controller.loaded.as_ref().unwrap().revision;
        // The displayed cells stay identical, but only the new independent
        // read can prove that the player actually reached the imported exit.
        write_test_map_layers(
            &local,
            4,
            1,
            &[1; 4],
            &[12000, 0, 12002, 0],
            &[0xc003, 0xc100, 0xc003, 0xc000],
        );
        controller.reload_map(relative, true);
        assert_eq!(controller.loaded.as_ref().unwrap().revision, revision);
        assert_eq!(controller.maze_sample.as_ref().unwrap().cells, "U#D.");
        controller.load_map(r"map\0\1.dat");
        assert!(controller.maze_sample.is_none());
    }

    #[test]
    fn imported_map_is_full_baseline_and_live_updates_replace_changed_cells() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let relative = "map\\0\\1.dat";
        let local = temp.path().join("map").join("0").join("1.dat");
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.loaded = None;
        write_test_map(&local, 4, 1, &[0, 0, 0, 0]);
        controller.load_map(relative);

        let initial_revision = controller.loaded.as_ref().unwrap().revision;
        for east in 0..4 {
            assert_eq!(
                CellKind::Unexplored,
                controller.loaded.as_ref().unwrap().terrain.kind_at(east, 0)
            );
        }

        let shared = shared_map_path(controller.guide.data_dir(), relative);
        write_test_map_layers(
            &shared,
            4,
            1,
            &[100, 1, 1, 1],
            &[0, 0, 0, 0],
            &[0xC000, 0xC000, 0xC000, 0],
        );
        controller.refresh_loaded_map_if_changed(relative);

        let imported = controller.loaded.as_ref().unwrap();
        assert!(imported.revision > initial_revision);
        // Imported ground layer is displayed as-is even though the unexplored
        // local file still stores a different ground value there.
        assert_eq!(CellKind::WallInterior, imported.terrain.kind_at(0, 0));
        for east in 1..3 {
            assert_eq!(CellKind::Walkable, imported.terrain.kind_at(east, 0));
        }
        assert_eq!(CellKind::Unexplored, imported.terrain.kind_at(3, 0));
        let imported_revision = imported.revision;

        std::thread::sleep(Duration::from_millis(25));
        write_test_map(&local, 4, 1, &[0, 0xC00A, 0, 0]);
        controller.refresh_loaded_map_if_changed(relative);

        let refreshed = controller.loaded.as_ref().unwrap();
        assert!(refreshed.revision > imported_revision);
        assert_eq!(CellKind::WallInterior, refreshed.terrain.kind_at(0, 0));
        assert_eq!(CellKind::Teleport, refreshed.terrain.kind_at(1, 0));
        assert_eq!(CellKind::Walkable, refreshed.terrain.kind_at(2, 0));
        assert_eq!(CellKind::Unexplored, refreshed.terrain.kind_at(3, 0));
        assert_eq!(None, controller.status_error);
    }

    #[test]
    fn static_2100_falls_back_when_local_map_is_missing_corrupt_or_wrong_sized() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let relative = r"map\0\2100.dat";
        let full = temp.path().join("map").join("0").join("2100.dat");
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.loaded = None;

        controller.load_map(relative);
        let missing = controller.loaded.as_ref().unwrap();
        assert_eq!(
            (missing.terrain.width(), missing.terrain.height()),
            (100, 100)
        );
        assert_eq!(
            missing
                .terrain
                .kinds()
                .iter()
                .filter(|kind| **kind == CellKind::Walkable)
                .count(),
            4_423
        );
        assert!(!missing.terrain.kinds().contains(&CellKind::Unexplored));
        assert!(missing.teleports.len() >= 7);
        assert_eq!(missing.source_stamp, None);

        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(&full, b"not a MAP file").unwrap();
        controller.refresh_loaded_map_if_changed(relative);
        let corrupt = controller.loaded.as_ref().unwrap();
        assert_eq!(
            corrupt
                .terrain
                .kinds()
                .iter()
                .filter(|kind| **kind == CellKind::Walkable)
                .count(),
            4_423
        );
        assert_eq!(corrupt.source_stamp, file_stamp(&full));

        write_test_map(&full, 2, 2, &[0xC000; 4]);
        controller.refresh_loaded_map_if_changed(relative);
        let wrong_size = controller.loaded.as_ref().unwrap();
        assert_eq!(
            (wrong_size.terrain.width(), wrong_size.terrain.height()),
            (100, 100)
        );
        assert!(!wrong_size.terrain.kinds().contains(&CellKind::Unexplored));
        assert_eq!(wrong_size.source_stamp, file_stamp(&full));
    }

    #[test]
    fn revealing_a_static_wall_keeps_its_graphic_collision_on_refresh() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.settings.cg_dir = Some(temp.path().to_owned());
        controller.loaded = None;
        controller.snapshot.collision_mode = Some(CollisionMode::GraphicInfo);
        let relative = r"map\0\32197.dat";
        let full = temp.path().join(relative);
        let base = controller.guide.static_map(32_197).unwrap();

        // The first record is the walkable fallback. Object 13024 blocks one tile.
        let mut info = [0_u8; 80];
        info[28..31].copy_from_slice(&[1, 1, 1]);
        info[68..71].copy_from_slice(&[1, 1, 0]);
        info[76..80].copy_from_slice(&13_024_i32.to_le_bytes());
        let bin = temp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("GraphicInfo_66.bin"), info).unwrap();

        let mut local = MapData {
            width: base.width(),
            height: base.height(),
            ground: vec![0; base.cell_count()],
            objects: vec![0; base.cell_count()],
            flags: vec![0; base.cell_count()],
        };
        let reveal = |local: &mut MapData, east| {
            let i = local.index(east, 9).unwrap();
            local.ground[i] = base.ground()[i];
            local.objects[i] = base.objects()[i];
            local.flags[i] = 0xC000;
            write_test_map_layers(
                &full,
                local.width,
                local.height,
                &local.ground,
                &local.objects,
                &local.flags,
            );
        };
        reveal(&mut local, 23);
        controller.load_map(relative);
        let initial = controller.loaded.as_ref().unwrap();
        assert_eq!(initial.terrain.kind_at(24, 9), CellKind::Wall);
        let catalog = initial.catalog.clone().unwrap();

        // Only exploration changes. The newly revealed tile matches the static base.
        reveal(&mut local, 24);
        std::fs::File::options()
            .write(true)
            .open(&full)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        assert!(controller.refresh_loaded_map_if_changed(relative));
        let refreshed = controller.loaded.as_ref().unwrap();
        assert_eq!(refreshed.terrain.kind_at(24, 9), CellKind::Wall);
        assert!(Arc::ptr_eq(&catalog, refreshed.catalog.as_ref().unwrap()));
    }

    #[test]
    fn static_overlay_refreshes_for_changed_map_timestamp_and_size_then_falls_back() {
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        let relative = r"map\0\2100.dat";
        let full = temp.path().join("map").join("0").join("2100.dat");
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        controller.settings.cg_dir = Some(temp.path().to_path_buf());
        controller.loaded = None;
        let static_map = controller.guide.static_map(2_100).unwrap();
        let walkable = (0..static_map.cell_count())
            .find(|index| static_map.is_walkable_index(*index))
            .unwrap();
        let east = (walkable % 100) as i32;
        let south = (walkable / 100) as i32;

        let mut ground = vec![0_u16; static_map.cell_count()];
        let objects = vec![0_u16; static_map.cell_count()];
        let mut flags = vec![0_u16; static_map.cell_count()];
        ground[walkable] = 1;
        flags[walkable] = 0xC100;
        write_test_map_layers(&full, 100, 100, &ground, &objects, &flags);
        controller.load_map(relative);
        let blocked = controller.loaded.as_ref().unwrap();
        assert_eq!(blocked.terrain.kind_at(east, south), CellKind::Wall);
        let blocked_revision = blocked.revision;

        // A same-path metadata refresh changes the overlay cache key. The new
        // explored flag opens the cell without decoding or replacing other maps.
        flags[walkable] = 0xC000;
        write_test_map_layers(&full, 100, 100, &ground, &objects, &flags);
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(&full)
            .unwrap();
        std::io::Write::write_all(&mut file, b"xx").unwrap();
        file.set_modified(SystemTime::now() + Duration::from_secs(2))
            .unwrap();
        drop(file);
        controller.refresh_loaded_map_if_changed(relative);
        let reopened = controller.loaded.as_ref().unwrap();
        assert!(reopened.revision > blocked_revision);
        assert_eq!(reopened.terrain.kind_at(east, south), CellKind::Walkable);
        assert_eq!(controller.overlay_cache.len(), 1);
        assert!(!controller.overlay_cache.is_empty());
        let reopened_revision = reopened.revision;
        let reopened_stamp = reopened.source_stamp;

        std::fs::remove_file(&full).unwrap();
        controller.refresh_loaded_map_if_changed(relative);
        let fallback = controller.loaded.as_ref().unwrap();
        assert!(fallback.revision > reopened_revision);
        assert_ne!(fallback.source_stamp, reopened_stamp);
        assert_eq!(fallback.source_stamp, None);
        assert_eq!(fallback.terrain.kind_at(east, south), CellKind::Walkable);
        assert!(!fallback.terrain.kinds().contains(&CellKind::Unexplored));
    }

    #[test]
    fn brief_battle_title_drop_keeps_the_online_scene() {
        let started = Instant::now();
        let mut dropped_at = None;

        assert!(should_hold_title_drop(true, &mut dropped_at, started));
        assert_eq!(Some(started), dropped_at);
        assert!(should_hold_title_drop(
            true,
            &mut dropped_at,
            started + Duration::from_millis(1499)
        ));
        assert!(!should_hold_title_drop(
            true,
            &mut dropped_at,
            started + Duration::from_millis(1500)
        ));

        let mut offline = None;
        assert!(!should_hold_title_drop(false, &mut offline, started));
        assert_eq!(None, offline);
    }

    #[test]
    fn fast_player_poll_interval_is_independent_from_full_polling() {
        let started = Instant::now();
        assert!(interval_due(None, started, PLAYER_POLL_INTERVAL));
        assert!(!interval_due(
            Some(started),
            started + Duration::from_millis(49),
            PLAYER_POLL_INTERVAL
        ));
        assert!(interval_due(
            Some(started),
            started + Duration::from_millis(50),
            PLAYER_POLL_INTERVAL
        ));
        assert!(!interval_due(
            Some(started),
            started + Duration::from_millis(499),
            FULL_POLL_INTERVAL
        ));
    }

    #[test]
    fn maze_sharing_survives_stops_and_persists_the_players_choice() {
        let temp = TempDir::new().unwrap();
        let mut c = controller_with_map(&temp);
        c.online = Online::from_settings(&c.settings);
        assert!(c.view_model().sharing.enabled);
        c.apply(UiAction::Stop);
        assert!(c.view_model().sharing.enabled);
        assert!(!c.view_model().sharing.connected);
        c.apply(UiAction::SetSharing(None));
        assert!(!c.settings_store.load().sync_enabled);
        c.apply(UiAction::Stop);
        assert!(!c.view_model().sharing.enabled);
        let mut restored = Online::from_settings(&c.settings_store.load());
        assert!(!restored.prepare("map/1/2/3.dat", ClientKind::BlueCg, "樱之舞 I"));
        assert!(!restored.enabled());
        c.apply(UiAction::SetSharing(Some(
            cg_ui::view_model::ShareConfig::default(),
        )));
        let saved = c.settings_store.load();
        assert!(saved.sync_enabled);
        assert!(Online::from_settings(&saved).enabled());
    }

    #[test]
    fn sharing_follows_server_and_line_without_manually_configuring_a_realm() {
        use cg_ui::view_model::ShareConfig;
        let temp = TempDir::new().unwrap();
        let mut controller = controller_with_map(&temp);
        controller.apply(UiAction::SetSharing(Some(ShareConfig::default())));
        for (label, server, line) in [
            ("露比 I", "露比", "I"),
            ("露比 II", "露比", "II"),
            ("櫻之舞 I", "樱之舞", "I"),
            ("卡蓮　Ⅱ", "卡莲", "II"),
            ("狮子座 I", "狮子", "I"),
            ("獅子 I", "狮子", "I"),
            ("歌姬 I", "歌姬", "I"),
            ("雙子座 I", "双子", "I"),
            ("双子 I", "双子", "I"),
            ("露比", "露比", ""),
        ] {
            controller.tracker.observe(PollInput {
                process_id: 42,
                title: &format!("BlueCG [{label}] Map:测试 Name:角色 Hp:100"),
                memory_identity: None,
                map_path: Some(r"map\1\3\2855.dat"),
            });
            let sharing = controller.view_model().sharing;
            assert_eq!(sharing.server, server, "{label}");
            assert_eq!(sharing.line, line, "{label}");
            assert!(sharing.enabled);
        }
    }

    const SYNC_MAP: &str = r"map\1\3\2855.dat";

    fn maze_controller(
        dir: &TempDir,
        client: ClientKind,
        online: Online,
        realm: &str,
        line: u128,
        character: &str,
    ) -> AppController {
        let mut c = controller_with_map(dir);
        c.windows[0].client = client;
        c.settings.set_client_dir(client, dir.path().to_path_buf());
        c.snapshot.map_path = Some(SYNC_MAP.into());
        c.snapshot.player = Some(Cell::new(2, 3));
        c.snapshot.collision_mode = Some(CollisionMode::Flags);
        c.tracker.observe(PollInput {
            process_id: 42,
            title: &format!(
                "{} [{realm} {line}] Map:测试 Name:{character} Hp:100",
                client.short_name()
            ),
            memory_identity: Some(&MemoryIdentity::default()),
            map_path: Some(SYNC_MAP),
        });
        c.online = online;
        assert!(c.online.enabled());
        c.refresh_live_map(SYNC_MAP, client, true);
        c
    }

    #[tokio::test]
    async fn temporary_missing_window_keeps_the_worker_until_the_grace_expires() {
        let dir = TempDir::new().unwrap();
        write_test_map(&dir.path().join(SYNC_MAP), 8, 10, &[0xc000; 80]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let online = Online::for_loopback(listener.local_addr().unwrap().port());
        let mut c = maze_controller(&dir, ClientKind::BlueCg, online, "狮子", 1, "甲");
        let local = Cell::new(3, 3);
        c.apply(UiAction::Navigate(local));
        let start = Instant::now();
        let old = c.tracker.identity().clone();
        assert!(c.can_hold_read_gap(ClientKind::BlueCg, &old, None));
        assert!(!c.can_hold_read_gap(ClientKind::BlueCg, &old, Some("map/1/3/888.dat")));
        for changed in [
            Identity {
                character_name: "乙".into(),
                ..old.clone()
            },
            Identity {
                line_name: "露比 II".into(),
                ..old.clone()
            },
        ] {
            assert!(!c.can_hold_read_gap(ClientKind::BlueCg, &changed, None));
        }
        c.windows.clear();
        for ms in [0, 500, 1000, 1499] {
            c.poll_selected_window(start + Duration::from_millis(ms));
            assert!(
                c.online.locally_explored(local),
                "worker dropped at {ms} ms"
            );
            assert!(c.maze_sample.is_none());
            assert_eq!(c.tracker.target(), Some(local));
            assert!(c.route.is_some());
        }
        c.poll_selected_window(start + ONLINE_TITLE_GRACE);
        assert!(!c.online.locally_explored(local));
        assert_eq!(c.tracker.connection(), ConnectionState::WaitingForLogin);
        assert!(c.online.layer.is_none());
    }

    #[tokio::test]
    async fn disabling_sharing_keeps_a_destination_confirmed_locally() {
        let dir = TempDir::new().unwrap();
        write_test_map(&dir.path().join(SYNC_MAP), 8, 10, &[0xc000; 80]);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let online = Online::for_loopback(listener.local_addr().unwrap().port());
        let mut c = maze_controller(&dir, ClientKind::BlueCg, online, "狮子", 1, "甲");
        let target = Cell::new(6, 7);
        c.apply(UiAction::Navigate(target));
        // The local read has just confirmed a formerly shared target.
        c.target_from_sharing = true;
        c.apply(UiAction::SetSharing(None));
        assert_eq!(c.tracker.target(), Some(target));
        assert!(!c.route.unwrap().uses_unknown);
    }

    #[tokio::test]
    async fn local_map_and_routes_survive_unavailable_sync_and_resume_on_reconnect() {
        use futures_util::{SinkExt, StreamExt};
        use serde_json::{json, Value};
        use tokio::{
            net::TcpListener,
            time::{sleep, timeout},
        };
        use tokio_tungstenite::{accept_async, tungstenite::Message};

        async fn wait_for(c: &mut AppController, connected: bool) -> ViewModel {
            let start = Instant::now();
            loop {
                c.refresh_shared_layer();
                let view = c.view_model();
                assert!(view.status_error.is_none());
                assert!(view.sharing.enabled);
                if view.sharing.connected == connected
                    && (connected || view.sharing.status.contains("重试"))
                {
                    return view;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "{}",
                    view.sharing.status
                );
                sleep(Duration::from_millis(10)).await;
            }
        }

        let dir = TempDir::new().unwrap();
        let mut flags = [0xc000; 80];
        flags[56..].fill(0);
        write_test_map(&dir.path().join(SYNC_MAP), 8, 10, &flags);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let online = Online::for_loopback(listener.local_addr().unwrap().port());
        let mut c = maze_controller(&dir, ClientKind::BlueCg, online, "狮子", 1, "甲");
        let local = Cell::new(5, 3);
        let down = Cell::new(6, 7);
        let revision = c.loaded.as_ref().unwrap().revision;
        let accept = || timeout(Duration::from_secs(5), listener.accept());
        // Leave the upgrade hanging while the user navigates, then drop TCP.
        let (peer, _) = accept().await.unwrap().unwrap();
        c.apply(UiAction::Navigate(local));
        assert!(!c.route.as_ref().unwrap().uses_unknown);
        drop(peer);
        let offline = wait_for(&mut c, false).await;
        assert!(offline.sharing.status.contains("本机"));
        assert!(!offline.route.unwrap().uses_unknown);
        for _ in 0..3 {
            c.refresh_live_map(SYNC_MAP, ClientKind::BlueCg, true);
            c.refresh_shared_layer();
            assert_eq!(c.loaded.as_ref().unwrap().revision, revision);
        }

        for attempt in 0..2 {
            let (peer, _) = accept().await.unwrap().unwrap();
            let mut ws = accept_async(peer).await.unwrap();
            let hello = timeout(Duration::from_secs(3), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            let mut sample =
                serde_json::from_str::<Value>(hello.to_text().unwrap()).unwrap()["sample"].take();
            let mut cells = sample["cells"].as_str().unwrap().to_owned();
            assert_eq!(&cells[62..63], "?");
            assert_eq!(&cells[56..57], if attempt == 0 { "?" } else { "." });
            cells.replace_range(62..63, "D");
            sample["cells"] = json!(cells);
            let snapshot = json!({"type":"snapshot", "instance":"12345678-1234-4321-8123-000000000001",
                                  "generation":1, "revision":1, "sample":sample});
            ws.send(Message::text(snapshot.to_string())).await.unwrap();
            let view = wait_for(&mut c, true).await;
            assert!(view.sharing.stairs.contains(&down));
            if attempt == 1 {
                assert!(!view.route.unwrap().uses_unknown);
                c.apply(UiAction::SelectItem {
                    key: "stair:6:7".into(),
                    cell: down,
                });
                assert!(c.target_from_sharing);
                drop(ws);
                wait_for(&mut c, false).await;
                assert!(c.online.layer.is_none());
                c.apply(UiAction::SetSharing(None));
                assert!(c.tracker.target().is_none() && c.route.is_none());
                break;
            }
            c.apply(UiAction::Navigate(down));
            assert!(c.target_from_sharing);
            assert!(!c.route.as_ref().unwrap().uses_unknown);
            drop(ws);
            let offline = wait_for(&mut c, false).await;
            assert!(offline.sharing.stairs.is_empty());
            assert_eq!(
                offline.scene.unwrap().terrain.kind_at(6, 7),
                CellKind::Unexplored
            );
            assert_eq!(c.tracker.target(), Some(down));
            assert!(offline.route.unwrap().uses_unknown);
            // Keep exploring locally during backoff. Only this native change may be re-uploaded.
            flags[56] = 0xc000;
            write_test_map(&dir.path().join(SYNC_MAP), 8, 10, &flags);
            c.refresh_live_map(SYNC_MAP, ClientKind::BlueCg, true);
            c.refresh_shared_layer();
            assert_eq!(
                c.loaded.as_ref().unwrap().terrain.kind_at(0, 7),
                CellKind::Walkable
            );
        }
    }

    #[test]
    #[ignore = "set HEIMOWAN_SYNC_TEST_URL to an isolated loopback test server"]
    fn online_two_clients() {
        use cg_ui::view_model::ShareConfig;
        const MAP: &str = SYNC_MAP;
        fn write_grid(dir: &TempDir, rows: &[usize], refreshed: bool) {
            let layout = [
                "##..#...", ".##.#..#", "..#.##..", "..U...#.", "#.....#.", "#..#..#.", "##.##...",
                ".J.#..D.", "..#.....", "......##",
            ];
            let mut flags = [0; 80];
            let mut objects = [0; 80];
            for (i, c) in layout.concat().bytes().enumerate() {
                if !rows.contains(&(i / 8)) {
                    continue;
                }
                flags[i] = match c {
                    b'U' | b'D' => {
                        objects[i] = if c == b'U' { 12000 } else { 12002 };
                        0xc003
                    }
                    b'J' => 0xc003,
                    _ if (c == b'#') != refreshed => 0xc100,
                    _ => 0xc000,
                };
            }
            write_test_map_layers(&dir.path().join(MAP), 8, 10, &[1; 80], &objects, &flags);
        }
        fn wait(c: &mut AppController, done: impl Fn(&ViewModel) -> bool) -> ViewModel {
            let start = Instant::now();
            loop {
                c.refresh_shared_layer();
                let view = c.view_model();
                if done(&view) {
                    return view;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(6),
                    "{}",
                    view.sharing.status
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        let line = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for &client in cg_game::client::available_clients() {
            let start = |dir: &TempDir, realm: &str, character: &str| {
                maze_controller(
                    dir,
                    client,
                    Online::for_signed_loopback(),
                    realm,
                    line,
                    character,
                )
            };
            let down = Cell::new(6, 7);
            let jump = Cell::new(1, 7);
            {
                let (first, second) = (TempDir::new().unwrap(), TempDir::new().unwrap());
                write_grid(&first, &[0, 1, 2, 3, 4, 5, 7], false);
                write_grid(&second, &[0, 1, 2, 3, 4, 5, 6], false);
                let mut a = start(&first, "獅子座", "甲");
                wait(&mut a, |v| v.sharing.connected);
                let mut b = start(&second, "狮子", "乙");
                let from_a = wait(&mut b, |v| v.sharing.stairs.contains(&down));
                let from_b = wait(&mut a, |v| v.sharing.status.contains("共享补全 8 格"));
                let theme = cg_ui::theme::Theme::for_dark_mode(b.settings.dark_mode);
                let scene = from_a.scene.unwrap();
                assert!(from_a.sharing.stairs.contains(&jump));
                assert_eq!(scene.terrain.kind_at(6, 7), CellKind::Teleport);
                assert_eq!(scene.terrain.kind_at(1, 7), CellKind::Teleport);
                assert_eq!(scene.terrain.kind_at(3, 7), CellKind::Wall);
                assert_eq!(scene.terrain.kind_at(5, 7), CellKind::Walkable);
                assert_eq!(
                    b.loaded.as_ref().unwrap().terrain.kind_at(6, 7),
                    CellKind::Unexplored
                );
                for target in [down, jump, Cell::new(5, 7)] {
                    b.apply(UiAction::Navigate(target));
                    let plan = b.route.as_ref().unwrap();
                    assert!(!plan.uses_unknown && !plan.approximate, "{plan:?}");
                    assert_eq!(plan.path.last(), Some(&target));
                    assert!(!plan.path.contains(&Cell::new(3, 7)));
                }
                assert!(scene
                    .stairs
                    .iter()
                    .any(|s| s.cell == jump && s.kind == cg_map::MarkerKind::StairJump));
                assert!(scene
                    .stairs
                    .iter()
                    .any(|s| s.cell == down && s.kind == cg_map::MarkerKind::StairDown));
                assert_eq!(scene.pixels.pixel(6, 7), theme.shared_road().to_array());
                assert_eq!(
                    from_b.scene.unwrap().pixels.pixel(0, 6),
                    theme.shared_wall().to_array()
                );
                assert!(!b
                    .loaded
                    .as_ref()
                    .unwrap()
                    .stairs
                    .iter()
                    .any(|s| s.cell == down));
                assert!(!from_a.sharing.stairs.contains(&Cell::new(2, 3)));
                b.apply(UiAction::SetSharing(None));
                assert!(b.route.is_none() && b.tracker.target().is_none());
                let hidden = b.view_model();
                assert!(
                    !hidden.sharing.enabled
                        && !hidden.sharing.connected
                        && hidden.sharing.stairs.is_empty()
                );
                assert!(!hidden
                    .scene
                    .unwrap()
                    .stairs
                    .iter()
                    .any(|s| s.cell == jump || s.cell == down));
                b.refresh_live_map(MAP, client, true);
                b.refresh_shared_layer();
                assert!(!b.view_model().sharing.enabled && b.online.layer.is_none());
                b.apply(UiAction::Navigate(down));
                assert!(b.route.as_ref().unwrap().uses_unknown);
                assert_eq!(
                    b.view_model().scene.unwrap().terrain.kind_at(6, 7),
                    CellKind::Unexplored
                );
                b.apply(UiAction::SetSharing(Some(ShareConfig::default())));
                b.refresh_live_map(MAP, client, true);
                let restored = wait(&mut b, |v| v.sharing.stairs.contains(&down));
                assert!(!restored.route.unwrap().uses_unknown);
                eprintln!("{client:?} shared paths and stationary replanning on disable/rejoin OK");
                {
                    // Keep the same map file and position while changing only the channel.
                    for (realm, number, shared) in [
                        ("露比", line, false),
                        ("狮子座", line + 1, client == ClientKind::BlueCg),
                        ("狮子", line, true),
                    ] {
                        b.tracker.observe(PollInput {
                            process_id: 42,
                            title: &format!(
                                "{} [{realm} {number}] Map:测试 Name:乙",
                                client.short_name()
                            ),
                            memory_identity: None,
                            map_path: Some(MAP),
                        });
                        b.refresh_live_map(MAP, client, true);
                        assert!(!b.view_model().sharing.connected);
                        let view = wait(&mut b, |v| v.sharing.connected);
                        assert_eq!(view.sharing.stairs.contains(&down), shared);
                        assert_eq!(view.sharing.stairs.contains(&jump), shared);
                    }
                    eprintln!("{client:?} channel matching OK");
                }
                write_grid(&second, &[0, 1, 2, 3, 4, 5, 6, 7], false);
                b.refresh_live_map(MAP, client, true);
                let local = wait(&mut b, |v| {
                    v.sharing.connected && !v.sharing.stairs.contains(&down)
                });
                let scene = local.scene.unwrap();
                assert!(!local.sharing.stairs.contains(&jump));
                assert_eq!(
                    scene
                        .stairs
                        .iter()
                        .filter(|s| s.cell == jump)
                        .map(|s| s.kind)
                        .collect::<Vec<_>>(),
                    [cg_map::MarkerKind::StairJump]
                );
                assert_eq!(scene.stairs.iter().filter(|s| s.cell == down).count(), 1);
                assert_eq!(
                    scene.pixels.pixel(6, 7),
                    b.loaded.as_ref().unwrap().pixels.pixel(6, 7)
                );
                assert_ne!(scene.pixels.pixel(6, 7), theme.shared_road().to_array());
                {
                    a.online.pause("等待读取当前地图");
                    assert!(!a.view_model().sharing.connected);
                    a.refresh_live_map(MAP, client, true);
                    wait(&mut a, |v| v.sharing.connected);
                    write_grid(&first, &[0, 1, 2, 3, 4, 5, 6], true);
                    a.refresh_live_map(MAP, client, true);
                    wait(&mut a, |v| v.sharing.status.contains("复核"));
                    std::thread::sleep(Duration::from_millis(810));
                    a.refresh_live_map(MAP, client, true);
                    let refreshed = wait(&mut a, |v| v.sharing.status.contains("第 2 版"));
                    assert!(!refreshed
                        .scene
                        .unwrap()
                        .stairs
                        .iter()
                        .any(|s| s.cell == jump));
                    wait(&mut b, |v| {
                        !v.sharing.connected && v.sharing.status.contains("刷新")
                    });
                    eprintln!("confirmed refresh and invalidated previous instance");
                }
                a.apply(UiAction::SetSharing(None));
                assert!(!a.view_model().sharing.enabled);
                assert_eq!(
                    a.view_model().scene.unwrap().pixels,
                    a.loaded.as_ref().unwrap().pixels
                );
            }
        }
    }

    fn write_test_map(path: &Path, width: i32, height: i32, flags: &[u16]) {
        let count = (width * height) as usize;
        assert_eq!(count, flags.len());
        write_test_map_layers(path, width, height, &vec![1; count], &vec![0; count], flags);
    }

    fn write_test_map_layers(
        path: &Path,
        width: i32,
        height: i32,
        ground: &[u16],
        objects: &[u16],
        flags: &[u16],
    ) {
        let count = (width * height) as usize;
        assert_eq!(count, ground.len());
        assert_eq!(count, objects.len());
        assert_eq!(count, flags.len());
        let mut bytes = Vec::with_capacity(20 + count * 6);
        bytes.extend_from_slice(b"MAP\0");
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        for value in ground {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for value in objects {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        for flag in flags {
            bytes.extend_from_slice(&flag.to_le_bytes());
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, bytes).unwrap();
    }
}
