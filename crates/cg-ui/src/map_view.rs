use crate::app::{
    center_after_cursor_zoom, fit_isometric_cells, hover_tooltip_rect, isometric_inverse,
    isometric_raw, paint_gathering_icon, paint_isometric_map, paint_navigation_path,
    paint_teleport, styled_list_button,
};
use crate::icon_cache::GatheringIconCache;
use crate::theme::Theme;
use crate::view_model::{
    gathering_filter_options, map_file_stem_id, AnnotationView, GatheringPointView,
    LibrarySearchTarget, MapExitView, MapRouteView, MapScene, UiAction, ViewModel,
};
use cg_core::chinese::{ui_text, ChineseScript};
use cg_core::Cell;
use cg_guide::{
    AnnotationKind, AnnotationSchemeOrigin, CoordinatePrecision, RouteDirection, RouteStyle,
};
use cg_map::TeleportGroup;
use eframe::egui::{
    self, pos2, vec2, Color32, Id, Pos2, Rect, RichText, Sense, Shape, Stroke, TextureHandle,
    TextureOptions, ViewportBuilder, ViewportId,
};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAP_PACKAGE_EXTENSION: &str = "hmmap";
const MARKER_PACKAGE_EXTENSION: &str = "hmmark";
const TELEPORT_HOVER_RADIUS: f32 = 13.0;

struct AnnotationDraft {
    id: Option<String>,
    scheme_id: String,
    map_key: String,
    kind: AnnotationKind,
    cell: Cell,
    name: String,
    note: String,
}

enum SchemeEditor {
    Create { name: String },
    Rename { id: String, name: String },
}

struct MarkerExportDialog {
    scheme_id: String,
    current_map_only: bool,
    copied: bool,
}

#[derive(Debug)]
#[allow(dead_code)]
struct MarkerExportLayout {
    dialog: egui::Rect,
    content: egui::Rect,
    title: egui::Rect,
    explanation: egui::Rect,
    privacy: egui::Rect,
}

#[derive(Debug)]
#[allow(dead_code)]
struct AnnotationDialogLayout {
    dialog: egui::Rect,
    content: egui::Rect,
    title: egui::Rect,
    note: egui::Rect,
    footer: egui::Rect,
    privacy: egui::Rect,
}

#[derive(Debug)]
#[allow(dead_code)]
struct SchemeEditorLayout {
    dialog: egui::Rect,
    content: egui::Rect,
    title: egui::Rect,
    explanation: egui::Rect,
    input: egui::Rect,
    footer: egui::Rect,
}

#[derive(Debug)]
#[allow(dead_code)]
struct MarkerImportLayout {
    dialog: egui::Rect,
    content: egui::Rect,
    title: egui::Rect,
    explanation: egui::Rect,
    input: egui::Rect,
    footer: egui::Rect,
    privacy: egui::Rect,
}

struct MarkerImportDialog {
    text: String,
    error: Option<String>,
}

struct RouteDraft {
    id: Option<String>,
    scheme_id: String,
    map_key: String,
    name: String,
    note: String,
    waypoints: Vec<Cell>,
    direction: RouteDirection,
    style: RouteStyle,
}

impl RouteDraft {
    fn belongs_to(&self, view: &ViewModel) -> bool {
        self.scheme_id == view.library.selected_annotation_scheme
            && view
                .library
                .selected
                .as_ref()
                .is_some_and(|map| self.map_key.eq_ignore_ascii_case(&map.map_key))
    }

    fn can_save(&self, view: &ViewModel) -> bool {
        self.belongs_to(view)
            && !self.name.trim().is_empty()
            && (2..=20_000).contains(&self.waypoints.len())
    }

    fn append(&mut self, view: &ViewModel, cell: Cell) {
        if self.belongs_to(view) && self.waypoints.last() != Some(&cell) {
            self.waypoints.push(cell);
        }
    }
}

// A map selection can also change the scheme or gathering filter. Defer the
// entire operation so cancelling leaves the current view and draft untouched.
enum LibrarySwitch {
    Scheme {
        id: String,
        expand: bool,
    },
    Map {
        id: String,
        scheme_id: Option<String>,
        target: Option<LibrarySearchTarget>,
    },
    Action(UiAction),
}

impl LibrarySwitch {
    fn map(id: &str) -> Self {
        Self::Map {
            id: id.to_owned(),
            scheme_id: None,
            target: None,
        }
    }

    fn switches_annotation_scheme(target: &LibrarySearchTarget, view: &ViewModel) -> bool {
        let LibrarySearchTarget::Annotation(id) = target else {
            return false;
        };
        view.library.selected.as_ref().is_some_and(|selected| {
            selected.all_annotations.iter().any(|annotation| {
                annotation.id == *id
                    && annotation.scheme_id != view.library.selected_annotation_scheme
            })
        })
    }

    fn changes_context(&self, view: &ViewModel) -> bool {
        let scheme = &view.library.selected_annotation_scheme;
        match self {
            Self::Map {
                id,
                scheme_id,
                target,
            } => {
                let Some(selected) = &view.library.selected else {
                    return true;
                };
                id != &selected.id
                    || scheme_id.as_ref().is_some_and(|id| id != scheme)
                    || target
                        .as_ref()
                        .is_some_and(|target| Self::switches_annotation_scheme(target, view))
            }
            Self::Scheme { id, .. } => id != scheme,
            Self::Action(_) => true,
        }
    }
}

#[derive(Clone, Copy)]
enum DraftChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryNavigation {
    PickStart,
    PickEnd { start: Cell },
}

#[derive(Clone)]
struct LibraryRoute {
    path: Vec<Cell>,
    uses_unknown: bool,
    approximate: bool,
}

struct PreparedNavigationRoute {
    name: String,
    note: String,
    waypoints: Vec<Cell>,
    direction: RouteDirection,
    style: RouteStyle,
}

struct NavigationOverlayLayout {
    action: Rect,
    status: Option<Rect>,
}

enum TeleportActivation {
    Open { catalog_id: String },
    NeedsChoice,
}

impl NavigationOverlayLayout {
    fn contains(&self, pointer: Pos2) -> bool {
        self.action.contains(pointer) || self.status.is_some_and(|rect| rect.contains(pointer))
    }

    fn rects(&self) -> impl Iterator<Item = Rect> {
        std::iter::once(self.action).chain(self.status)
    }
}

struct PendingSearchFocus {
    map_id: String,
    target: LibrarySearchTarget,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum LibraryMapHover {
    Gathering(String),
    Annotation(String),
    Route(String),
    Teleport(Cell),
}

pub struct MapLibraryUi {
    query: String,
    handled_library_reveal_request: Option<u64>,
    zoom: f32,
    center: Pos2,
    scene_key: Option<String>,
    texture: Option<(u64, TextureHandle)>,
    blink_epoch: Instant,
    gathering_icons: GatheringIconCache,
    hovered_map_item: Option<LibraryMapHover>,
    pending_search_focus: Option<PendingSearchFocus>,
    selected_marker: Option<String>,
    scroll_to_gathering: Option<String>,
    annotation_mode: bool,
    selected_annotation: Option<String>,
    scroll_to_annotation: Option<String>,
    annotation_draft: Option<AnnotationDraft>,
    annotation_confirm_delete: Option<String>,
    scheme_editor: Option<SchemeEditor>,
    scheme_focus_pending: bool,
    scheme_import: Option<MarkerImportDialog>,
    scheme_export: Option<MarkerExportDialog>,
    scheme_confirm_delete: Option<String>,
    expanded_scheme: Option<String>,
    route_draft: Option<RouteDraft>,
    pending_switch: Option<LibrarySwitch>,
    selected_route: Option<String>,
    route_confirm_delete: Option<String>,
    library_navigation: Option<LibraryNavigation>,
    library_route: Option<LibraryRoute>,
    pending_route_save_revision: Option<u64>,
    pending_route_scroll: Option<String>,
    teleport_choice_notice: Option<(String, Instant)>,
    reveal_exits: bool,
}

impl Default for MapLibraryUi {
    fn default() -> Self {
        Self {
            query: String::new(),
            handled_library_reveal_request: None,
            zoom: 1.0,
            center: Pos2::ZERO,
            scene_key: None,
            texture: None,
            blink_epoch: Instant::now(),
            gathering_icons: GatheringIconCache::default(),
            hovered_map_item: None,
            pending_search_focus: None,
            selected_marker: None,
            scroll_to_gathering: None,
            annotation_mode: false,
            selected_annotation: None,
            scroll_to_annotation: None,
            annotation_draft: None,
            annotation_confirm_delete: None,
            scheme_editor: None,
            scheme_focus_pending: false,
            scheme_import: None,
            scheme_export: None,
            scheme_confirm_delete: None,
            expanded_scheme: None,
            route_draft: None,
            pending_switch: None,
            selected_route: None,
            route_confirm_delete: None,
            library_navigation: None,
            library_route: None,
            pending_route_save_revision: None,
            pending_route_scroll: None,
            teleport_choice_notice: None,
            reveal_exits: false,
        }
    }
}

impl MapLibraryUi {
    pub fn show(&mut self, root_ui: &mut egui::Ui, view: &ViewModel, actions: &mut Vec<UiAction>) {
        if !view.library.open {
            self.hovered_map_item = None;
            self.pending_search_focus = None;
            self.route_confirm_delete = None;
            self.annotation_confirm_delete = None;
            self.teleport_choice_notice = None;
            self.reveal_exits = false;
            return;
        }
        // The task drawer in the main window can also replace the offline map.
        if self.route_draft.is_some() {
            if let Some(index) = actions
                .iter()
                .position(|a| matches!(a, UiAction::OpenTaskTargetMap { .. }))
            {
                let action = actions.remove(index);
                self.request_switch(view, LibrarySwitch::Action(action), actions);
                actions.push(UiAction::OpenLibrary);
            }
        }
        self.apply_route_save_result(view, actions);
        let ctx = root_ui.ctx().clone();
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("heimowan-map-library"),
            ViewportBuilder::default()
                .with_title(match view.chinese_script {
                    ChineseScript::Traditional => "黑魔丸地圖庫",
                    ChineseScript::Simplified => "黑魔丸地图库",
                })
                .with_inner_size([1180.0, 760.0])
                .with_min_inner_size([840.0, 540.0]),
            |ui, _class| {
                if ui.input(|input| input.viewport().close_requested()) {
                    if self.route_draft.is_none() {
                        actions.push(UiAction::CloseLibrary);
                        return;
                    }
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::CancelClose);
                    self.request_switch(
                        view,
                        LibrarySwitch::Action(UiAction::CloseLibrary),
                        actions,
                    );
                }
                if let Some(commands) = pending_library_reveal(
                    &mut self.handled_library_reveal_request,
                    view.library.reveal_request,
                ) {
                    for command in commands {
                        ui.ctx().send_viewport_cmd(command);
                    }
                }
                // This is the immediate child viewport's real inner rectangle. Do not use
                // `ctx.content_rect()` here: during an immediate viewport it can describe
                // the parent application window, making a "fitting" dialog taller than
                // the map-library window it is drawn inside.
                let viewport_rect = ui.max_rect();
                if ui.input(|input| input.key_pressed(egui::Key::Escape))
                    && self.annotation_draft.is_none()
                    && self.pending_switch.is_none()
                {
                    if self.annotation_confirm_delete.is_some() {
                        self.cancel_annotation_delete();
                    } else if self.route_confirm_delete.is_some() {
                        self.cancel_route_delete();
                    } else if self.library_navigation.is_some() || self.library_route.is_some() {
                        self.clear_library_navigation();
                    }
                }
                let theme = Theme::for_dark_mode(view.dark_mode);
                self.top(ui, view, &theme, actions);
                self.results(ui, view, &theme, actions);
                self.marker_panel(ui, view, &theme, actions);
                self.map(ui, view, &theme, actions);
                let _ = self.show_annotation_dialog(ui.ctx(), view, &theme, actions, viewport_rect);
                let _ =
                    self.show_scheme_editor_dialog(ui.ctx(), view, &theme, actions, viewport_rect);
                let _ =
                    self.show_marker_import_dialog(ui.ctx(), view, &theme, actions, viewport_rect);
                let _ = self.show_plain_marker_export_dialog(
                    ui.ctx(),
                    view,
                    &theme,
                    actions,
                    viewport_rect,
                );
                self.show_draft_switch_dialog(ui.ctx(), view, actions);
                let animate_selected_route = self.selected_route.as_ref().is_some_and(|route_id| {
                    view.library.selected.as_ref().is_some_and(|selected| {
                        selected.routes.iter().any(|route| {
                            route.id.as_str() == route_id.as_str()
                                && route.visible
                                && route.waypoints.len() >= 2
                        })
                    })
                });
                if self.selected_marker.is_some() || animate_selected_route {
                    ui.ctx().request_repaint_after(Duration::from_millis(
                        if animate_selected_route { 33 } else { 50 },
                    ));
                }
            },
        );
    }

    fn t(&self, text: &str, script: ChineseScript) -> String {
        ui_text(text, script)
    }

    fn select_marker(&mut self, key: &str, cell: Pos2) {
        self.selected_marker = Some(key.to_owned());
        self.scroll_to_gathering = Some(key.to_owned());
        self.selected_annotation = None;
        self.scroll_to_annotation = None;
        if self.zoom > 1.001 {
            self.center = cell;
        }
    }

    fn select_annotation(&mut self, id: &str, cell: Pos2) {
        self.cancel_annotation_delete();
        self.selected_annotation = Some(id.to_owned());
        self.scroll_to_annotation = Some(id.to_owned());
        self.selected_marker = None;
        self.scroll_to_gathering = None;
        if self.zoom > 1.001 {
            self.center = cell;
        }
    }

    fn consume_gathering_scroll(&mut self, key: &str) -> bool {
        if self.scroll_to_gathering.as_deref() == Some(key) {
            self.scroll_to_gathering = None;
            true
        } else {
            false
        }
    }

    fn consume_annotation_scroll(&mut self, id: &str) -> bool {
        if self.scroll_to_annotation.as_deref() == Some(id) {
            self.scroll_to_annotation = None;
            true
        } else {
            false
        }
    }

    fn apply_pending_search_focus(
        &mut self,
        selected: &crate::view_model::OfflineMapView,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) -> bool {
        const FOCUS_MIN_ZOOM: f32 = 2.0;
        let Some(pending) = self.pending_search_focus.as_ref() else {
            return false;
        };
        if pending.map_id != selected.id {
            return false;
        }
        let target = pending.target.clone();
        if self.route_draft.is_some() && LibrarySwitch::switches_annotation_scheme(&target, view) {
            self.pending_search_focus = None;
            self.request_switch(
                view,
                LibrarySwitch::Map {
                    id: selected.id.clone(),
                    scheme_id: None,
                    target: Some(target),
                },
                actions,
            );
            return true;
        }
        match &target {
            LibrarySearchTarget::GatheringRecord(key)
                if !selected
                    .gathering_records
                    .iter()
                    .any(|record| record.key.as_str() == key.as_str()) =>
            {
                // A same-map search may be waiting for the queued filter reset.
                return false;
            }
            LibrarySearchTarget::Annotation(id)
                if !selected
                    .all_annotations
                    .iter()
                    .any(|annotation| annotation.id.as_str() == id.as_str()) =>
            {
                self.pending_search_focus = None;
                return true;
            }
            _ => {}
        }
        self.pending_search_focus = None;
        match target {
            LibrarySearchTarget::GatheringRecord(key) => {
                let record = selected
                    .gathering_records
                    .iter()
                    .find(|record| record.key == key)
                    .expect("pending gathering target was validated");
                if let Some(cell) = record.cell {
                    self.zoom = self.zoom.max(FOCUS_MIN_ZOOM);
                    self.select_marker(
                        &record.key,
                        pos2(cell.east as f32 + 0.5, cell.south as f32 + 0.5),
                    );
                    self.annotation_mode = false;
                    self.annotation_draft = None;
                } else {
                    self.selected_marker = Some(record.key.clone());
                    self.scroll_to_gathering = Some(record.key.clone());
                    self.selected_annotation = None;
                    self.scroll_to_annotation = None;
                }
            }
            LibrarySearchTarget::Annotation(id) => {
                let annotation = selected
                    .all_annotations
                    .iter()
                    .find(|annotation| annotation.id == id)
                    .expect("pending annotation target was validated");
                self.zoom = self.zoom.max(FOCUS_MIN_ZOOM);
                self.select_annotation(
                    &annotation.id,
                    pos2(
                        annotation.cell.east as f32 + 0.5,
                        annotation.cell.south as f32 + 0.5,
                    ),
                );
                self.annotation_mode = false;
                self.annotation_draft = None;
                if view.library.selected_annotation_scheme != annotation.scheme_id {
                    actions.push(UiAction::SelectAnnotationScheme(
                        annotation.scheme_id.clone(),
                    ));
                }
                if let Some(scheme) = view
                    .library
                    .annotation_schemes
                    .iter()
                    .find(|scheme| scheme.id == annotation.scheme_id)
                {
                    if !scheme.active {
                        actions.push(UiAction::SetAnnotationSchemeActive {
                            scheme_id: annotation.scheme_id.clone(),
                            active: true,
                        });
                    }
                    if let Some(map) = scheme
                        .maps
                        .iter()
                        .find(|map| map.map_key.eq_ignore_ascii_case(&selected.map_key))
                    {
                        if !map.active {
                            actions.push(UiAction::SetAnnotationMapActive {
                                scheme_id: annotation.scheme_id.clone(),
                                map_key: map.map_key.clone(),
                                active: true,
                            });
                        }
                    }
                }
            }
        }
        true
    }

    fn start_library_navigation(&mut self) {
        self.cancel_annotation_delete();
        self.cancel_route_delete();
        self.annotation_mode = false;
        self.library_route = None;
        self.library_navigation = Some(LibraryNavigation::PickStart);
    }

    fn pick_navigation_cell(&mut self, cell: Cell, terrain: &cg_map::TerrainMap) {
        match self.library_navigation.take() {
            Some(LibraryNavigation::PickStart) => {
                self.library_navigation = Some(LibraryNavigation::PickEnd { start: cell });
                self.library_route = None;
            }
            Some(LibraryNavigation::PickEnd { start }) => {
                self.library_route =
                    cg_route::RoutePlanner::find_path(terrain, start, cell).map(|plan| {
                        LibraryRoute {
                            path: plan.path,
                            uses_unknown: plan.uses_unknown,
                            approximate: plan.approximate,
                        }
                    });
            }
            None => {}
        }
    }

    fn clear_library_navigation(&mut self) {
        self.library_navigation = None;
        self.library_route = None;
    }

    fn navigation_overlay_status(
        &self,
        script: ChineseScript,
        theme: &Theme,
    ) -> Option<(String, Color32)> {
        match self.library_navigation.as_ref() {
            Some(LibraryNavigation::PickStart) => {
                Some((self.t("选择导航起点", script), theme.accent))
            }
            Some(LibraryNavigation::PickEnd { start }) => Some((
                self.t(
                    &format!("起点 ({},{}) · 请选择终点", start.east, start.south),
                    script,
                ),
                theme.accent,
            )),
            None => {
                let route = self.library_route.as_ref()?;
                if route.approximate {
                    Some((
                        self.t("未找到完整路线，仅显示方向", script),
                        theme.route_unknown,
                    ))
                } else if route.uses_unknown {
                    Some((
                        self.t(
                            &format!(
                                "离线路线 · {} 步 · 经过未知区域",
                                route.path.len().saturating_sub(1)
                            ),
                            script,
                        ),
                        theme.route_unknown,
                    ))
                } else {
                    Some((
                        self.t(
                            &format!("离线路线 · {} 步", route.path.len().saturating_sub(1)),
                            script,
                        ),
                        theme.route,
                    ))
                }
            }
        }
    }

    fn request_switch(
        &mut self,
        view: &ViewModel,
        change: LibrarySwitch,
        actions: &mut Vec<UiAction>,
    ) {
        if self.pending_switch.is_some() {
            return;
        }
        if self.route_draft.is_some() && change.changes_context(view) {
            self.pending_switch = Some(change);
        } else {
            self.apply_switch(change, actions);
        }
    }

    fn apply_switch(&mut self, change: LibrarySwitch, actions: &mut Vec<UiAction>) {
        self.pending_search_focus = None;
        match change {
            LibrarySwitch::Action(action) => actions.push(action),
            LibrarySwitch::Scheme { id, expand } => {
                self.expanded_scheme = expand.then(|| id.clone());
                self.scheme_confirm_delete = None;
                self.annotation_mode = false;
                actions.push(UiAction::SelectAnnotationScheme(id));
            }
            LibrarySwitch::Map {
                id,
                scheme_id,
                target,
            } => {
                if let Some(scheme_id) = scheme_id {
                    actions.push(UiAction::SelectAnnotationScheme(scheme_id));
                    self.annotation_mode = false;
                    self.selected_annotation = None;
                }
                if matches!(target, Some(LibrarySearchTarget::GatheringRecord(_))) {
                    actions.push(UiAction::SetLibraryGatheringFilter(None));
                }
                self.pending_search_focus = target.map(|target| PendingSearchFocus {
                    map_id: id.clone(),
                    target,
                });
                actions.push(UiAction::OpenLibraryMap(id));
            }
        }
    }

    fn resolve_draft(
        &mut self,
        choice: DraftChoice,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) {
        match choice {
            DraftChoice::Cancel => self.pending_switch = None,
            DraftChoice::Discard => {
                self.route_draft = None;
                if let Some(change) = self.pending_switch.take() {
                    self.apply_switch(change, actions);
                }
            }
            DraftChoice::Save => {
                let Some(draft) = self
                    .route_draft
                    .as_ref()
                    .filter(|draft| draft.can_save(view))
                else {
                    return;
                };
                self.pending_route_save_revision = Some(view.library.route_save_revision);
                actions.push(UiAction::SaveMapRoute {
                    id: draft.id.clone(),
                    scheme_id: draft.scheme_id.clone(),
                    map_key: draft.map_key.clone(),
                    name: draft.name.trim().to_owned(),
                    note: draft.note.trim().to_owned(),
                    waypoints: draft.waypoints.clone(),
                    direction: draft.direction,
                    style: draft.style,
                });
            }
        }
    }

    fn show_draft_switch_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(draft) = self
            .route_draft
            .as_ref()
            .filter(|_| self.pending_switch.is_some())
        else {
            return;
        };
        let script = view.chinese_script;
        let mut choice = None;
        let response = egui::Modal::new(Id::new("library-route-switch")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading(self.t("路线尚未保存", script));
            ui.label(self.t(
                if !draft.belongs_to(view) {
                    "草稿属于其他地图或方案，不能在这里保存。"
                } else if !draft.can_save(view) {
                    "请取消切换，填写路线名称并保留 2 至 20000 个路径点。"
                } else {
                    "是否先将路线保存到当前地图和方案？"
                },
                script,
            ));
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        draft.can_save(view),
                        egui::Button::new(self.t("保存并继续", script)),
                    )
                    .clicked()
                {
                    choice = Some(DraftChoice::Save);
                }
                if ui.button(self.t("放弃草稿", script)).clicked() {
                    choice = Some(DraftChoice::Discard);
                }
                if ui.button(self.t("取消切换", script)).clicked() {
                    choice = Some(DraftChoice::Cancel);
                }
            });
        });
        if let Some(choice) =
            choice.or_else(|| response.should_close().then_some(DraftChoice::Cancel))
        {
            self.resolve_draft(choice, view, actions);
            ctx.request_repaint();
        }
    }

    fn save_library_route_as_marker(
        &mut self,
        map_key: &str,
        scheme_id: &str,
        script: ChineseScript,
        save_revision: u64,
        actions: &mut Vec<UiAction>,
    ) -> bool {
        let Some(marker) = self
            .library_route
            .as_ref()
            .and_then(|route| prepare_navigation_route_marker(route, script))
        else {
            return false;
        };
        self.pending_route_save_revision = Some(save_revision);
        actions.push(UiAction::SaveMapRoute {
            id: None,
            scheme_id: scheme_id.to_owned(),
            map_key: map_key.to_owned(),
            name: marker.name,
            note: marker.note,
            waypoints: marker.waypoints,
            direction: marker.direction,
            style: marker.style,
        });
        self.library_navigation = None;
        self.library_route = None;
        self.annotation_mode = false;
        self.selected_annotation = None;
        self.selected_route = None;
        true
    }

    fn apply_route_save_result(&mut self, view: &ViewModel, actions: &mut Vec<UiAction>) {
        let Some(baseline) = self.pending_route_save_revision else {
            return;
        };
        if view.library.route_save_revision == baseline {
            // DesktopApp applies actions synchronously between frames. Rejection
            // before writing (e.g. an invalid route ID) doesn't bump the revision.
            if self.route_draft.is_some() {
                self.pending_route_save_revision = None;
                self.pending_switch = None;
            }
            return;
        }
        self.pending_route_save_revision = None;
        let Some(id) = view.library.last_saved_route_id.clone() else {
            self.pending_switch = None;
            return;
        };
        if let Some(draft) = &self.route_draft {
            if !draft.belongs_to(view) || draft.id.as_ref().is_some_and(|expected| expected != &id)
            {
                self.pending_switch = None;
                return;
            }
            self.route_draft = None;
            if let Some(change) = self.pending_switch.take() {
                self.apply_switch(change, actions);
                return;
            }
        }
        self.selected_route = Some(id.clone());
        self.pending_route_scroll = Some(id);
    }

    fn request_or_confirm_route_delete(&mut self, route_id: &str, actions: &mut Vec<UiAction>) {
        if self.route_confirm_delete.as_deref() != Some(route_id) {
            self.route_confirm_delete = Some(route_id.to_owned());
            return;
        }
        actions.push(UiAction::DeleteMapRoute(route_id.to_owned()));
        self.route_confirm_delete = None;
        if self.selected_route.as_deref() == Some(route_id) {
            self.selected_route = None;
        }
        if self.pending_route_scroll.as_deref() == Some(route_id) {
            self.pending_route_scroll = None;
        }
        if self
            .route_draft
            .as_ref()
            .and_then(|draft| draft.id.as_deref())
            == Some(route_id)
        {
            self.route_draft = None;
        }
    }

    fn cancel_route_delete(&mut self) {
        self.route_confirm_delete = None;
    }

    fn request_or_confirm_annotation_delete(
        &mut self,
        annotation_id: &str,
        actions: &mut Vec<UiAction>,
    ) {
        if self.annotation_confirm_delete.as_deref() != Some(annotation_id) {
            self.annotation_confirm_delete = Some(annotation_id.to_owned());
            return;
        }
        actions.push(UiAction::DeleteAnnotation(annotation_id.to_owned()));
        self.annotation_confirm_delete = None;
        if self.selected_annotation.as_deref() == Some(annotation_id) {
            self.selected_annotation = None;
        }
        if self.scroll_to_annotation.as_deref() == Some(annotation_id) {
            self.scroll_to_annotation = None;
        }
        if self
            .annotation_draft
            .as_ref()
            .and_then(|draft| draft.id.as_deref())
            == Some(annotation_id)
        {
            self.annotation_draft = None;
        }
    }

    fn cancel_annotation_delete(&mut self) {
        self.annotation_confirm_delete = None;
    }

    fn top(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        egui::Panel::top("map-library-top")
            .exact_size(56.0)
            .frame(egui::Frame::new().fill(theme.surface).inner_margin(10.0))
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(match view.chinese_script {
                            ChineseScript::Traditional => "黑魔丸地圖庫",
                            ChineseScript::Simplified => "黑魔丸地图库",
                        })
                        .strong()
                        .size(19.0)
                        .color(theme.accent),
                    );
                    // Reserve the right end for import, export and close on narrow windows.
                    if ui.available_width() >= 850.0 || view.gathering.available_skills.is_empty() {
                        ui.separator();
                        ui.label(secondary_text(theme, self.t("固定地形 · 不需要连接游戏", view.chinese_script)));
                    }
                    if !view.gathering.available_skills.is_empty() {
                        ui.separator();
                        ui.label(
                            RichText::new(self.t("采集图层", view.chinese_script))
                                .size(14.0)
                                .color(secondary_color(theme)),
                        );
                        for (filter, label) in
                            gathering_filter_options(&view.gathering.available_skills)
                        {
                            if ui
                                .selectable_label(
                                    view.library.gathering_filter == filter,
                                    self.t(label, view.chinese_script),
                                )
                                .clicked()
                            {
                                actions.push(UiAction::SetLibraryGatheringFilter(filter));
                            }
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(self.t("关闭", view.chinese_script)).clicked() {
                            self.request_switch(view, LibrarySwitch::Action(UiAction::CloseLibrary), actions);
                        }
                        if ui
                            .button(self.t("导出地图包", view.chinese_script))
                            .on_hover_text(self.t(
                                "另存为单个 .hmmap 压缩地图包，全量包含游戏 map 目录、已识别及已导入的地图",
                                view.chinese_script,
                            ))
                            .clicked()
                        {
                            let mut dialog = rfd::FileDialog::new()
                                .set_title(self.t("导出地图包", view.chinese_script))
                                .add_filter(
                                    self.t("黑魔丸地图包", view.chinese_script),
                                    &[MAP_PACKAGE_EXTENSION],
                                )
                                .set_file_name(default_export_name());
                            if let Some(directory) = default_export_directory() {
                                dialog = dialog.set_directory(directory);
                            }
                            if let Some(path) = dialog.save_file() {
                                let path = path.with_extension(MAP_PACKAGE_EXTENSION);
                                actions.push(UiAction::ExportMapPackage(
                                    path.display().to_string(),
                                ));
                            }
                        }
                        if ui
                            .button(self.t("导入地图包", view.chinese_script))
                            .on_hover_text(
                                self.t(
                                    "直接选择一个 .hmmap 地图包文件；旧版目录包可选择其中的 manifest.json",
                                    view.chinese_script,
                                ),
                            )
                            .clicked()
                        {
                            if let Some(path) = rfd::FileDialog::new()
                                .set_title(self.t("导入地图包", view.chinese_script))
                                .add_filter(
                                    self.t("黑魔丸地图包", view.chinese_script),
                                    &[MAP_PACKAGE_EXTENSION],
                                )
                                .add_filter(
                                    self.t("旧版地图包", view.chinese_script),
                                    &["json"],
                                )
                                .pick_file()
                            {
                                actions.push(UiAction::ImportMapPackage(
                                    path.display().to_string(),
                                ));
                            }
                        }
                    });
                });
            });
    }

    fn scheme_shelf(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal(|ui| {
            if ui
                .small_button(self.t("导入", view.chinese_script))
                .on_hover_text(self.t(
                    "粘贴论坛明文或选择方案文件；不会覆盖同名方案",
                    view.chinese_script,
                ))
                .clicked()
            {
                self.scheme_import = Some(MarkerImportDialog {
                    text: String::new(),
                    error: None,
                });
            }
            if ui
                .small_button(self.t("＋ 新建", view.chinese_script))
                .clicked()
            {
                self.scheme_editor = Some(SchemeEditor::Create {
                    name: String::new(),
                });
                self.scheme_focus_pending = true;
                self.scheme_confirm_delete = None;
            }
        });
        ui.label(secondary_text(
            theme,
            self.t("勾选加载，展开可选择地图。", view.chinese_script),
        ));
        let expanded_maps = self.expanded_scheme.as_deref().and_then(|expanded| {
            view.library
                .annotation_schemes
                .iter()
                .find(|scheme| scheme.id == expanded)
                .map(|scheme| scheme.maps.len())
        });
        let height = scheme_shelf_height(
            view.library.annotation_schemes.len(),
            expanded_maps,
            ui.available_height(),
        );
        egui::ScrollArea::vertical()
            .id_salt("scheme-library-scroll")
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                for scheme in &view.library.annotation_schemes {
                    let selected = view.library.selected_annotation_scheme == scheme.id;
                    let expanded = self.expanded_scheme.as_deref() == Some(scheme.id.as_str());
                    let color =
                        Color32::from_rgb(scheme.color[0], scheme.color[1], scheme.color[2]);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.y = 28.0;
                        let mut loaded = scheme.active;
                        if ui
                            .checkbox(&mut loaded, "")
                            .on_hover_text(self.t(
                                if loaded {
                                    "卸载整个方案；其中所有地图的标记同时隐藏"
                                } else {
                                    "加载整个方案；仅显示方案中已启用的地图"
                                },
                                view.chinese_script,
                            ))
                            .changed()
                        {
                            actions.push(UiAction::SetAnnotationSchemeActive {
                                scheme_id: scheme.id.clone(),
                                active: loaded,
                            });
                        }
                        let expand_id =
                            ui.make_persistent_id(("scheme-expand-chevron", scheme.id.as_str()));
                        if scheme_expand_button(ui, theme, expanded, expand_id)
                            .on_hover_text(self.t(
                                if expanded {
                                    "收起方案包含的地图"
                                } else {
                                    "展开方案包含的地图"
                                },
                                view.chinese_script,
                            ))
                            .clicked()
                        {
                            self.request_switch(
                                view,
                                LibrarySwitch::Scheme {
                                    id: scheme.id.clone(),
                                    expand: !expanded,
                                },
                                actions,
                            );
                        }
                        ui.label(RichText::new("●").color(color));
                        let name_limit = if ui.available_width() < 180.0 { 5 } else { 9 };
                        if ui
                            .selectable_label(
                                selected,
                                RichText::new(truncate_for_shelf(&scheme.name, name_limit)).color(
                                    if scheme.active {
                                        theme.text
                                    } else {
                                        theme.muted
                                    },
                                ),
                            )
                            .on_hover_text(&scheme.name)
                            .clicked()
                        {
                            self.request_switch(
                                view,
                                LibrarySwitch::Scheme {
                                    id: scheme.id.clone(),
                                    expand: true,
                                },
                                actions,
                            );
                        }
                        let mut summary =
                            format!("{}图 · {}点", scheme.map_count, scheme.total_count);
                        if scheme.total_routes > 0 {
                            summary.push_str(&format!(" · {}路", scheme.total_routes));
                        }
                        let summary = self.t(&summary, view.chinese_script);
                        ui.add(
                            egui::Label::new(RichText::new(&summary).size(13.0).color(theme.muted))
                                .truncate(),
                        )
                        .on_hover_text(summary);
                    });
                    if expanded {
                        ui.horizontal_wrapped(|ui| {
                            ui.add_space(24.0);
                            ui.label(
                                RichText::new(if scheme.active {
                                    self.t("方案已加载", view.chinese_script)
                                } else {
                                    self.t("方案已卸载，地图勾选会保留", view.chinese_script)
                                })
                                .size(12.5)
                                .color(theme.muted),
                            );
                            if scheme.origin != AnnotationSchemeOrigin::Personal {
                                if ui
                                    .small_button(self.t("重命名", view.chinese_script))
                                    .clicked()
                                {
                                    self.scheme_editor = Some(SchemeEditor::Rename {
                                        id: scheme.id.clone(),
                                        name: scheme.name.clone(),
                                    });
                                    self.scheme_focus_pending = true;
                                }
                                let confirming = self.scheme_confirm_delete.as_deref()
                                    == Some(scheme.id.as_str());
                                if confirming {
                                    if ui
                                        .small_button(self.t("取消", view.chinese_script))
                                        .clicked()
                                    {
                                        self.scheme_confirm_delete = None;
                                    }
                                    if ui
                                        .add_enabled(
                                            self.route_draft
                                                .as_ref()
                                                .is_none_or(|draft| draft.scheme_id != scheme.id),
                                            egui::Button::new(
                                                self.t("确认删除", view.chinese_script),
                                            )
                                            .small(),
                                        )
                                        .on_disabled_hover_text(
                                            self.t(
                                                "请先保存或取消当前路线草稿",
                                                view.chinese_script,
                                            ),
                                        )
                                        .clicked()
                                    {
                                        actions.push(UiAction::DeleteAnnotationScheme(
                                            scheme.id.clone(),
                                        ));
                                        self.scheme_confirm_delete = None;
                                    }
                                } else if ui
                                    .small_button(self.t("删除", view.chinese_script))
                                    .clicked()
                                {
                                    self.scheme_confirm_delete = Some(scheme.id.clone());
                                }
                            }
                            if ui
                                .add_enabled(
                                    scheme.total_count > 0 || scheme.total_routes > 0,
                                    egui::Button::new(self.t("导出", view.chinese_script)).small(),
                                )
                                .clicked()
                            {
                                self.scheme_export = Some(MarkerExportDialog {
                                    scheme_id: scheme.id.clone(),
                                    current_map_only: false,
                                    copied: false,
                                });
                            }
                        });
                        if scheme.maps.is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(28.0);
                                ui.label(
                                    RichText::new(self.t(
                                        "还没有地图。选择下面任意地图，再在右侧添加标记。",
                                        view.chinese_script,
                                    ))
                                    .size(12.5)
                                    .color(theme.muted),
                                );
                            });
                        }
                        for map in &scheme.maps {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().interact_size.y = 28.0;
                                ui.add_space(26.0);
                                ui.add_enabled_ui(scheme.active, |ui| {
                                    let mut active = map.active;
                                    if ui
                                        .checkbox(&mut active, "")
                                        .on_hover_text(self.t(
                                            "只在本方案内启用或隐藏这张地图",
                                            view.chinese_script,
                                        ))
                                        .changed()
                                    {
                                        actions.push(UiAction::SetAnnotationMapActive {
                                            scheme_id: scheme.id.clone(),
                                            map_key: map.map_key.clone(),
                                            active,
                                        });
                                    }
                                });
                                let label = if map.route_count > 0 {
                                    format!(
                                        "{}  · {} 点 · {} 路",
                                        map.name, map.marker_count, map.route_count
                                    )
                                } else {
                                    format!("{}  · {}", map.name, map.marker_count)
                                };
                                if ui
                                    .add_enabled_ui(map.map_id.is_some(), |ui| {
                                        ui.add_sized(
                                            [ui.available_width().max(96.0), 25.0],
                                            egui::Button::new(label)
                                                .selected(map.is_current_map)
                                                .truncate(),
                                        )
                                    })
                                    .inner
                                    .on_hover_text(
                                        self.t("打开方案中的这张地图", view.chinese_script),
                                    )
                                    .clicked()
                                {
                                    if let Some(map_id) = &map.map_id {
                                        self.request_switch(
                                            view,
                                            LibrarySwitch::Map {
                                                id: map_id.clone(),
                                                scheme_id: Some(scheme.id.clone()),
                                                target: None,
                                            },
                                            actions,
                                        );
                                    }
                                }
                            });
                        }
                    }
                }
            });
    }

    fn results(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let width = (ui.available_width() * 0.28).clamp(236.0, 308.0);
        egui::Panel::left("map-library-results")
            .exact_size(width)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(10.0))
            .show(ui, |ui| {
                library_sidebar(ui, |ui| {
                    library_section(
                        ui,
                        theme,
                        "map-library-schemes",
                        format!(
                            "{} · {}",
                            self.t("标记方案", view.chinese_script),
                            view.library.annotation_schemes.len()
                        ),
                        false,
                        |ui| self.scheme_shelf(ui, view, theme, actions),
                    );
                    if let Some(message) = &view.library.message {
                        ui.label(RichText::new(message).color(theme.route_unknown));
                        ui.add_space(4.0);
                    }
                    if let Some(status) = &view.library.package_status {
                        ui.label(RichText::new(status).size(14.0).color(theme.accent));
                        ui.add_space(4.0);
                    }
                    library_section(
                        ui,
                        theme,
                        "map-library-search",
                        format!(
                            "{} · {}",
                            self.t("查找地图", view.chinese_script),
                            view.library.results.len()
                        ),
                        false,
                        |ui| self.search_panel(ui, view, theme, actions),
                    );
                });
            });
    }

    fn search_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let search_hint = if view.library.server_content_available {
            "按地名、编号、采集物或标注查找"
        } else {
            "按地名、编号、文件名或标注查找"
        };
        ui.label(secondary_text(
            theme,
            self.t(search_hint, view.chinese_script),
        ));
        ui.add_space(4.0);
        let hint = self.t("例如：法兰城、鐵、神秘商人", view.chinese_script);
        if ui
            .add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(hint)
                    .desired_width(f32::INFINITY),
            )
            .changed()
        {
            self.pending_search_focus = None;
            actions.push(UiAction::SearchLibrary(self.query.clone()));
        }
        ui.add_space(3.0);
        let inactive = &mut ui.visuals_mut().widgets.inactive;
        inactive.weak_bg_fill = theme.surface;
        inactive.bg_stroke = Stroke::new(1.0, theme.muted.gamma_multiply(0.22));
        inactive.corner_radius = egui::CornerRadius::same(5);
        egui::ScrollArea::vertical()
            .id_salt("map-library-search-scroll")
            .min_scrolled_height(120.0)
            .auto_shrink([false, true])
            .show_rows(ui, 60.0, view.library.results.len(), |ui, row_range| {
                let selected_id = view
                    .library
                    .selected
                    .as_ref()
                    .map(|selected| selected.id.as_str());
                for index in row_range {
                    let result = &view.library.results[index];
                    let selected = selected_id == Some(result.id.as_str());
                    let mut detail = if result.category.is_empty() && result.region.is_empty() {
                        String::new()
                    } else if result.region.is_empty() {
                        result.category.clone()
                    } else {
                        format!("{} · {}", result.category, result.region)
                    };
                    if result.gathering_count > 0 {
                        detail.push_str(" · ");
                        let counts = if result.gathering_ranges > 0 {
                            format!(
                                "采集 {}（地图点 {} / 范围 {}）",
                                result.gathering_count,
                                result.gathering_pins,
                                result.gathering_ranges
                            )
                        } else {
                            format!(
                                "采集 {}（地图点 {}）",
                                result.gathering_count, result.gathering_pins
                            )
                        };
                        detail.push_str(&self.t(&counts, view.chinese_script));
                    }
                    if !result.annotation_matches.is_empty() {
                        detail.push_str(" · ");
                        detail.push_str(&self.t(
                            &format!("标注：{}", result.annotation_matches.join("、")),
                            view.chinese_script,
                        ));
                    }
                    if !result.available {
                        detail
                            .push_str(&format!(" · {}", self.t("本机未找到", view.chinese_script)));
                    }
                    let title = library_map_title(
                        &result.name,
                        library_map_id(&result.relative_path, &result.id),
                    );
                    // Virtual rows have a fixed height. Keep the title and metadata
                    // on separate lines and make elided content available on hover.
                    let color = if result.available {
                        theme.text
                    } else {
                        secondary_color(theme)
                    };
                    let mut job = egui::text::LayoutJob::simple(
                        title,
                        egui::FontId::proportional(15.0),
                        color,
                        (ui.available_width() - 2.0 * ui.spacing().button_padding.x - 4.0).max(1.0),
                    );
                    if !detail.is_empty() {
                        job.append(
                            &format!("\n{detail}"),
                            0.0,
                            egui::TextFormat::simple(
                                egui::FontId::proportional(13.0),
                                secondary_color(theme),
                            ),
                        );
                    }
                    job.wrap.max_rows = 2;
                    let galley = ui.painter().layout_job(job);
                    let response = ui.add_sized(
                        [ui.available_width(), 60.0],
                        egui::Button::new(())
                            .left_text(galley.clone())
                            .selected(selected),
                    );
                    let response = if galley.elided {
                        response.on_hover_text(galley.text())
                    } else {
                        response
                    };
                    if response.clicked() {
                        self.request_switch(
                            view,
                            LibrarySwitch::Map {
                                id: result.id.clone(),
                                scheme_id: None,
                                target: result.search_target.clone(),
                            },
                            actions,
                        );
                    }
                }
            });
        if view.library.results.is_empty() {
            ui.label(secondary_text(
                theme,
                self.t("没有匹配的固定地图", view.chinese_script),
            ));
        }
    }

    fn route_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        selected: &crate::view_model::OfflineMapView,
        actions: &mut Vec<UiAction>,
    ) {
        let scheme_id = view.library.selected_annotation_scheme.as_str();
        let routes: Vec<_> = selected
            .routes
            .iter()
            .filter(|route| route.scheme_id == scheme_id)
            .collect();
        if self
            .route_confirm_delete
            .as_ref()
            .is_some_and(|pending| !routes.iter().any(|route| route.id == *pending))
        {
            self.cancel_route_delete();
        }
        let reveal = self
            .pending_route_scroll
            .as_ref()
            .is_some_and(|id| routes.iter().any(|route| route.id == *id));
        let mut title = format!("{} · {}", self.t("路线", view.chinese_script), routes.len());
        if self.route_draft.is_some() {
            title.push_str(&self.t(" · 绘制中", view.chinese_script));
        }
        library_section(ui, theme, "map-library-routes", title, reveal, |ui| {
            if self.route_draft.is_none()
                && ui
                    .small_button(self.t("＋ 画路线", view.chinese_script))
                    .clicked()
            {
                self.cancel_route_delete();
                self.cancel_annotation_delete();
                self.route_draft = Some(RouteDraft {
                    id: None,
                    scheme_id: scheme_id.to_owned(),
                    map_key: selected.map_key.clone(),
                    name: String::new(),
                    note: String::new(),
                    waypoints: Vec::new(),
                    direction: RouteDirection::None,
                    style: RouteStyle::Recommended,
                });
                self.annotation_mode = false;
                self.clear_library_navigation();
                self.selected_annotation = None;
                self.selected_route = None;
            }
            if let Some(mut draft_owned) = self.route_draft.take() {
                let draft = &mut draft_owned;
                let mut choice = None;
                ui.group(|ui| {
                    if !draft.belongs_to(view) {
                        ui.colored_label(
                            theme.route_unknown,
                            self.t(
                                "草稿属于其他地图或方案，不能在这里绘制或保存。",
                                view.chinese_script,
                            ),
                        );
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.name)
                            .hint_text(self.t("路线名称", view.chinese_script))
                            .desired_width(f32::INFINITY),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.note)
                            .hint_text(self.t("路线备注（可选）", view.chinese_script))
                            .desired_width(f32::INFINITY),
                    );
                    ui.horizontal_wrapped(|ui| {
                        for (style, label) in [
                            (RouteStyle::Recommended, "推荐"),
                            (RouteStyle::Alternative, "备选"),
                            (RouteStyle::Danger, "危险"),
                        ] {
                            if ui
                                .selectable_label(
                                    draft.style == style,
                                    self.t(label, view.chinese_script),
                                )
                                .clicked()
                            {
                                draft.style = style;
                            }
                        }
                        let mut one_way = draft.direction == RouteDirection::Forward;
                        if ui
                            .checkbox(&mut one_way, self.t("单向箭头", view.chinese_script))
                            .changed()
                        {
                            draft.direction = if one_way {
                                RouteDirection::Forward
                            } else {
                                RouteDirection::None
                            };
                        }
                    });
                    let direction_label = match draft.direction {
                        RouteDirection::None => "无方向",
                        RouteDirection::Forward => "按点击顺序单向",
                    };
                    ui.label(
                        RichText::new(format!(
                            "{}：{} · {}",
                            self.t("当前路径点", view.chinese_script),
                            draft.waypoints.len(),
                            self.t(direction_label, view.chinese_script)
                        ))
                        .size(12.5)
                        .color(theme.muted),
                    );
                    if draft.waypoints.len() < 2 {
                        ui.label(
                            RichText::new(self.t(
                                "在地图上依次点击至少两个格子，路径会按点击顺序连接。",
                                view.chinese_script,
                            ))
                            .size(13.0)
                            .color(theme.accent),
                        );
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(
                                !draft.waypoints.is_empty(),
                                egui::Button::new(self.t("撤销上一点", view.chinese_script))
                                    .small(),
                            )
                            .clicked()
                        {
                            draft.waypoints.pop();
                        }
                        if ui
                            .add_enabled(
                                draft.can_save(view),
                                egui::Button::new(self.t("保存路线", view.chinese_script)).small(),
                            )
                            .clicked()
                        {
                            choice = Some(DraftChoice::Save);
                        }
                        if ui
                            .small_button(self.t("取消", view.chinese_script))
                            .clicked()
                        {
                            choice = Some(DraftChoice::Discard);
                        }
                    });
                });
                self.route_draft = Some(draft_owned);
                if let Some(choice) = choice {
                    self.resolve_draft(choice, view, actions);
                }
            }
            if routes.is_empty() && self.route_draft.is_none() {
                ui.label(
                    RichText::new(self.t("这个方案在这张地图还没有路线。", view.chinese_script))
                        .size(13.0)
                        .color(theme.muted),
                );
            }
            if !routes.is_empty() {
                let route_list_height = (ui.available_height() * 0.28).clamp(96.0, 148.0);
                egui::ScrollArea::vertical()
                    .id_salt("map-scheme-routes-scroll")
                    .min_scrolled_height(96.0)
                    .max_height(route_list_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for route in routes {
                            let selected_route =
                                self.selected_route.as_deref() == Some(route.id.as_str());
                            let map_highlighted = matches!(
                                self.hovered_map_item.as_ref(),
                                Some(LibraryMapHover::Route(id)) if id == &route.id
                            );
                            let scroll_to_saved =
                                self.pending_route_scroll.as_deref() == Some(route.id.as_str());
                            let confirming =
                                self.route_confirm_delete.as_deref() == Some(route.id.as_str());
                            let row = ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().interact_size.y = 28.0;
                                let mut visible = route.visible;
                                if ui
                                    .checkbox(&mut visible, "")
                                    .on_hover_text(self.t("显示或隐藏路线", view.chinese_script))
                                    .changed()
                                {
                                    actions.push(UiAction::SetMapRouteVisible {
                                        id: route.id.clone(),
                                        visible,
                                    });
                                }
                                let display_name = compact_route_name(&route.name);
                                let label = if map_highlighted {
                                    RichText::new(format!("↗ {display_name}"))
                                        .strong()
                                        .color(theme.accent)
                                } else {
                                    RichText::new(format!("↗ {display_name}"))
                                };
                                if ui
                                    .selectable_label(selected_route || map_highlighted, label)
                                    .on_hover_text(format!(
                                        "{} · {} 个路径点{}",
                                        route.scheme_name,
                                        route.waypoints.len(),
                                        if route.note.is_empty() {
                                            String::new()
                                        } else {
                                            format!("\n{}", route.note)
                                        }
                                    ))
                                    .clicked()
                                {
                                    self.cancel_route_delete();
                                    self.selected_route = Some(route.id.clone());
                                    self.selected_annotation = None;
                                }
                                if ui
                                    .add_enabled(
                                        self.route_draft.is_none(),
                                        egui::Button::new(self.t("编辑", view.chinese_script))
                                            .small(),
                                    )
                                    .on_disabled_hover_text(
                                        self.t("请先保存或取消当前路线草稿", view.chinese_script),
                                    )
                                    .clicked()
                                {
                                    self.cancel_route_delete();
                                    self.clear_library_navigation();
                                    self.route_draft = Some(RouteDraft {
                                        id: Some(route.id.clone()),
                                        scheme_id: route.scheme_id.clone(),
                                        map_key: selected.map_key.clone(),
                                        name: compact_route_name(&route.name).into_owned(),
                                        note: route.note.clone(),
                                        waypoints: route.waypoints.clone(),
                                        direction: route.direction,
                                        style: route.style,
                                    });
                                    self.annotation_mode = false;
                                }
                                if !confirming
                                    && ui
                                        .small_button(self.t("删除", view.chinese_script))
                                        .clicked()
                                {
                                    self.request_or_confirm_route_delete(&route.id, actions);
                                }
                            });
                            if confirming {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(
                                            self.t("删除这条路线？", view.chinese_script),
                                        )
                                        .size(13.0)
                                        .color(theme.muted),
                                    );
                                    if ui
                                        .small_button(self.t("取消", view.chinese_script))
                                        .on_hover_text(
                                            self.t("取消删除并保留这条路线", view.chinese_script),
                                        )
                                        .clicked()
                                    {
                                        self.cancel_route_delete();
                                    }
                                    let confirm = egui::Button::new(
                                        RichText::new(self.t("确认删除", view.chinese_script))
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .small()
                                    .fill(theme.route_unknown);
                                    if ui
                                        .add(confirm)
                                        .on_hover_text(
                                            self.t(
                                                "删除这条路线，此操作无法撤销",
                                                view.chinese_script,
                                            ),
                                        )
                                        .clicked()
                                    {
                                        self.request_or_confirm_route_delete(&route.id, actions);
                                    }
                                });
                            }
                            if map_highlighted || scroll_to_saved {
                                ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
                            }
                            if scroll_to_saved {
                                self.pending_route_scroll = None;
                            }
                        }
                    });
            }
        });
    }

    fn static_exits_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        exits: &[MapExitView],
        hovered_teleport: Option<&TeleportGroup>,
        actions: &mut Vec<UiAction>,
    ) {
        let highlighted_exit =
            hovered_teleport.and_then(|teleport| exit_index_for_teleport(exits, teleport));
        let list_height = (ui.available_height() * 0.22).clamp(72.0, 112.0);
        let title = format!(
            "{} · {}",
            self.t("跨图传送", view.chinese_script),
            self.t(&format!("{} 个目的地", exits.len()), view.chinese_script)
        );
        let reveal = std::mem::take(&mut self.reveal_exits);
        library_section(ui, theme, "map-library-static-exits", title, reveal, |ui| {
            ui.label(secondary_text(
                theme,
                self.t(
                    "静态资料仅供参考，实际传送可能受任务或活动影响。",
                    view.chinese_script,
                ),
            ));
            if exits.is_empty() {
                ui.label(secondary_text(
                    theme,
                    self.t(
                        "暂无跨图出口记录，游戏内仍可能有其他出口。",
                        view.chinese_script,
                    ),
                ));
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("map-library-static-exits-scroll")
                .min_scrolled_height(72.0)
                .max_height(list_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for (exit_index, exit) in exits.iter().enumerate() {
                        let map_highlighted = highlighted_exit == Some(exit_index);
                        let coordinate = match exit.cells.as_slice() {
                            [] => String::new(),
                            [cell] => format!("({},{})", cell.east, cell.south),
                            [cell, ..] => format!(
                                "({},{}) · {} {}",
                                cell.east,
                                cell.south,
                                exit.cells.len() - 1,
                                self.t("个附加格", view.chinese_script)
                            ),
                        };
                        let mut label = format!("→ {} · {coordinate}", exit.target_name);
                        if exit.caution {
                            label.push_str(&format!(" · {}", self.t("谨慎", view.chinese_script)));
                        }
                        let catalog_id = exit.target_catalog_id.as_deref();
                        let color = if catalog_id.is_some() {
                            theme.accent
                        } else {
                            theme.muted
                        };
                        let mut hover = format!(
                            "{}：{}",
                            self.t("出口格子", view.chinese_script),
                            exit.cells
                                .iter()
                                .take(10)
                                .map(|cell| format!("({},{})", cell.east, cell.south))
                                .collect::<Vec<_>>()
                                .join("、")
                        );
                        if exit.cells.len() > 10 {
                            hover.push_str(" …");
                        }
                        if exit.caution {
                            hover.push('\n');
                            hover.push_str(&self.t(
                                "这份关系带有谨慎提示，实际落点或可行走性可能与静态标记不同",
                                view.chinese_script,
                            ));
                        }
                        hover.push('\n');
                        hover.push_str(&self.t(
                            if catalog_id.is_some() {
                                "点击打开目标地图"
                            } else {
                                "原始资料中目标名称对应多个地图，未擅自消歧"
                            },
                            view.chinese_script,
                        ));
                        let label = if map_highlighted {
                            RichText::new(label).strong().color(theme.accent)
                        } else {
                            RichText::new(label).color(color)
                        };
                        let button = if map_highlighted {
                            egui::Button::new(label)
                                .frame(true)
                                .fill(theme.accent.gamma_multiply(0.16))
                                .stroke(Stroke::new(1.0, theme.accent.gamma_multiply(0.55)))
                        } else {
                            egui::Button::new(label).frame(false)
                        };
                        let response = ui.add_enabled(catalog_id.is_some(), button);
                        let response = response.on_hover_text(hover);
                        if map_highlighted {
                            ui.scroll_to_rect(response.rect, Some(egui::Align::Center));
                        }
                        if response.clicked() {
                            if let Some(catalog_id) = catalog_id {
                                self.request_switch(view, LibrarySwitch::map(catalog_id), actions);
                            }
                        }
                    }
                });
        });
    }

    fn marker_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        // The map canvas needs at least 320 points, even at the minimum window size.
        let width = (ui.available_width() - 328.0).clamp(268.0, 360.0);
        egui::Panel::right("map-library-markers")
            .exact_size(width)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(10.0))
            .show(ui, |ui| {
                library_sidebar(ui, |ui| self.map_details(ui, view, theme, actions));
            });
    }

    fn map_details(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(selected) = &view.library.selected else {
            ui.heading(self.t("地图资料", view.chinese_script));
            ui.label(secondary_text(
                theme,
                self.t("从左侧选择地图", view.chinese_script),
            ));
            return;
        };
        let title = library_map_title(
            &selected.name,
            library_map_id(&selected.map_key, &selected.id),
        );
        ui.label(RichText::new(title).strong().size(17.0));
        ui.label(secondary_text(
            theme,
            format!(
                "{} · {} · {} {} · {} {}",
                selected.category,
                self.t("固定地图", view.chinese_script),
                selected.scene.stairs.len(),
                self.t("楼梯 / 出口", view.chinese_script),
                selected.scene.teleports.len(),
                self.t("传送点", view.chinese_script)
            ),
        ));
        let selected_scheme = view
            .library
            .annotation_schemes
            .iter()
            .find(|scheme| scheme.id == view.library.selected_annotation_scheme);
        if let Some(scheme) = selected_scheme {
            let color = Color32::from_rgb(scheme.color[0], scheme.color[1], scheme.color[2]);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("●").color(color));
                ui.label(
                    RichText::new(format!(
                        "{}：{}",
                        self.t("当前方案", view.chinese_script),
                        scheme.name
                    ))
                    .strong(),
                );
            });
            let child = scheme.maps.iter().find(|map| map.is_current_map);
            if !scheme.active {
                ui.label(
                    RichText::new(self.t(
                        "方案已卸载。可在左侧勾选，或添加标记自动加载。",
                        view.chinese_script,
                    ))
                    .size(13.0)
                    .color(theme.route_unknown),
                );
            } else if child.is_none() {
                ui.label(
                    RichText::new(self.t(
                        "添加首个标记后，这张地图会自动加入方案。",
                        view.chinese_script,
                    ))
                    .size(13.0)
                    .color(theme.accent),
                );
            } else if !child.is_some_and(|map| map.active) {
                ui.label(
                    RichText::new(self.t(
                        "地图已隐藏。可在左侧展开方案并勾选，或添加标记自动启用。",
                        view.chinese_script,
                    ))
                    .size(13.0)
                    .color(theme.route_unknown),
                );
            }
        }
        self.route_panel(ui, view, theme, selected, actions);
        if let Some(exits) = selected.static_exits.as_deref() {
            let hovered_teleport = match self.hovered_map_item.as_ref() {
                Some(LibraryMapHover::Teleport(anchor)) => selected
                    .scene
                    .teleports
                    .iter()
                    .find(|teleport| teleport.anchor == *anchor),
                _ => None,
            };
            self.static_exits_panel(ui, view, theme, exits, hovered_teleport, actions);
        }
        self.annotation_panel(ui, view, theme, selected, actions);
        if view.library.server_content_available {
            self.gathering_panel(ui, view, theme, selected);
        }
    }

    fn annotation_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        selected: &crate::view_model::OfflineMapView,
        actions: &mut Vec<UiAction>,
    ) {
        let scheme_annotations: Vec<&AnnotationView> = selected
            .all_annotations
            .iter()
            .filter(|annotation| view.library.selected_annotation_scheme == annotation.scheme_id)
            .collect();
        if self
            .annotation_confirm_delete
            .as_ref()
            .is_some_and(|pending| {
                !scheme_annotations
                    .iter()
                    .any(|annotation| annotation.id == *pending)
            })
        {
            self.cancel_annotation_delete();
        }
        let reveal = self.scroll_to_annotation.as_ref().is_some_and(|id| {
            scheme_annotations
                .iter()
                .any(|annotation| annotation.id == *id)
        });
        let mut title = format!(
            "{} · {}",
            self.t("当前方案标记", view.chinese_script),
            scheme_annotations.len()
        );
        if self.annotation_mode {
            title.push_str(&self.t(" · 添加中", view.chinese_script));
        }
        library_section(ui, theme, "map-library-annotations", title, reveal, |ui| {
            if ui
                .small_button(self.t(
                    if self.annotation_mode {
                        "取消"
                    } else {
                        "＋ 添加"
                    },
                    view.chinese_script,
                ))
                .clicked()
            {
                self.cancel_annotation_delete();
                self.cancel_route_delete();
                self.annotation_mode = !self.annotation_mode;
                self.selected_annotation = None;
                if self.annotation_mode {
                    self.clear_library_navigation();
                }
            }
            if self.annotation_mode {
                ui.label(
                    RichText::new(self.t("请在地图上点击要标注的格子", view.chinese_script))
                        .size(14.0)
                        .color(theme.accent),
                );
            }
            if scheme_annotations.is_empty() && !self.annotation_mode {
                ui.label(secondary_text(
                    theme,
                    self.t(
                        "这个方案在当前地图还没有标记，点击“添加”创建。",
                        view.chinese_script,
                    ),
                ));
            }
            if !scheme_annotations.is_empty() {
                let annotation_height =
                    annotation_list_height(ui.available_height()).clamp(112.0, 230.0);
                egui::ScrollArea::vertical()
                    .id_salt("map-scheme-annotations-scroll")
                    .min_scrolled_height(120.0)
                    .max_height(annotation_height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for annotation in scheme_annotations {
                            let is_selected =
                                self.selected_annotation.as_deref() == Some(annotation.id.as_str());
                            let map_highlighted = matches!(
                                self.hovered_map_item.as_ref(),
                                Some(LibraryMapHover::Annotation(id)) if id == &annotation.id
                            );
                            let label = format!(
                                "{} {}  ({},{})",
                                annotation_glyph(annotation.kind),
                                annotation.name,
                                annotation.cell.east,
                                annotation.cell.south
                            );
                            let response = styled_list_button(
                                ui,
                                &label,
                                annotation_color(annotation.kind),
                                30.0,
                                is_selected,
                                map_highlighted,
                                theme,
                            )
                            .on_hover_text(format!(
                                "{} · {}",
                                annotation.scheme_name,
                                annotation_kind_label(annotation.kind, view.chinese_script)
                            ));
                            let scroll_selected = self.consume_annotation_scroll(&annotation.id);
                            if scroll_selected || map_highlighted {
                                ui.scroll_to_rect(response.rect, Some(egui::Align::Center));
                            }
                            if response.clicked() {
                                self.select_annotation(
                                    &annotation.id,
                                    pos2(
                                        annotation.cell.east as f32 + 0.5,
                                        annotation.cell.south as f32 + 0.5,
                                    ),
                                );
                                self.annotation_confirm_delete = None;
                            }
                            if !annotation.note.is_empty() {
                                ui.label(secondary_text(
                                    theme,
                                    format!(
                                        "　{}：{}",
                                        self.t("备注", view.chinese_script),
                                        annotation.note
                                    ),
                                ));
                            }
                            if is_selected {
                                ui.label(secondary_text(
                                    theme,
                                    annotation_kind_label(annotation.kind, view.chinese_script),
                                ));
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(self.t("编辑", view.chinese_script))
                                        .clicked()
                                    {
                                        self.cancel_annotation_delete();
                                        self.annotation_draft = Some(AnnotationDraft {
                                            id: Some(annotation.id.clone()),
                                            scheme_id: annotation.scheme_id.clone(),
                                            map_key: selected.map_key.clone(),
                                            kind: annotation.kind,
                                            cell: annotation.cell,
                                            name: annotation.name.clone(),
                                            note: annotation.note.clone(),
                                        });
                                        self.annotation_mode = false;
                                    }
                                    let confirming = self.annotation_confirm_delete.as_deref()
                                        == Some(annotation.id.as_str());
                                    if confirming {
                                        if ui
                                            .small_button(self.t("取消", view.chinese_script))
                                            .on_hover_text(
                                                self.t(
                                                    "取消删除并保留这个标注",
                                                    view.chinese_script,
                                                ),
                                            )
                                            .clicked()
                                        {
                                            self.cancel_annotation_delete();
                                        }
                                        let confirm = egui::Button::new(
                                            RichText::new(self.t("确认删除", view.chinese_script))
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .small()
                                        .fill(theme.route_unknown);
                                        if ui
                                            .add(confirm)
                                            .on_hover_text(self.t(
                                                "删除这个标注，此操作无法撤销",
                                                view.chinese_script,
                                            ))
                                            .clicked()
                                        {
                                            self.request_or_confirm_annotation_delete(
                                                &annotation.id,
                                                actions,
                                            );
                                        }
                                    } else if ui
                                        .small_button(self.t("删除", view.chinese_script))
                                        .clicked()
                                    {
                                        self.request_or_confirm_annotation_delete(
                                            &annotation.id,
                                            actions,
                                        );
                                    }
                                });
                                ui.separator();
                            }
                        }
                    });
            }
        });
    }

    fn gathering_panel(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        selected: &crate::view_model::OfflineMapView,
    ) {
        let title = format!(
            "{} · {}",
            self.t("采集物", view.chinese_script),
            selected.gathering_records.len()
        );
        let reveal = self.scroll_to_gathering.as_ref().is_some_and(|key| {
            selected
                .gathering_records
                .iter()
                .any(|record| record.key == *key)
        });
        library_section(ui, theme, "map-library-gathering", title, reveal, |ui| {
            if !view.gathering_visible {
                ui.label(secondary_text(
                    theme,
                    self.t("设置中的“显示采集坐标”已关闭。", view.chinese_script),
                ));
            } else if selected.gathering_records.is_empty() {
                ui.label(secondary_text(
                    theme,
                    self.t("这张地图当前没有匹配的采集物。", view.chinese_script),
                ));
            } else if selected.scene.gathering.is_empty() {
                ui.label(secondary_text(
                    theme,
                    self.t(
                        "这张地图只有范围资料，位置和备注仅供查阅，不会高亮具体格子。",
                        view.chinese_script,
                    ),
                ));
            } else if selected
                .gathering_records
                .iter()
                .any(|record| record.cell.is_none())
            {
                ui.label(secondary_text(
                    theme,
                    self.t(
                        "带坐标的采集物可点击高亮；范围资料只供查阅。",
                        view.chinese_script,
                    ),
                ));
            } else {
                ui.label(secondary_text(
                    theme,
                    self.t("点击采集物，在地图上高亮对应坐标。", view.chinese_script),
                ));
            }
            ui.add_space(3.0);
            egui::ScrollArea::vertical()
                .id_salt("map-library-gathering-scroll")
                .min_scrolled_height(140.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for record in &selected.gathering_records {
                        let is_selected =
                            self.selected_marker.as_deref() == Some(record.key.as_str());
                        let map_highlighted = matches!(
                            self.hovered_map_item.as_ref(),
                            Some(LibraryMapHover::Gathering(key)) if key == &record.key
                        );
                        let color =
                            Color32::from_rgb(record.color[0], record.color[1], record.color[2]);
                        let mut label = format!(
                            "◆ {}  {}",
                            record.name,
                            self.t(&format!("Lv.{}", record.level), view.chinese_script),
                        );
                        match record.cell {
                            Some(cell) => {
                                label.push_str(&format!(" ({},{})", cell.east, cell.south));
                                if record.precision == CoordinatePrecision::Nearby {
                                    label.push_str(&format!(
                                        " · {}",
                                        self.t("附近", view.chinese_script)
                                    ));
                                }
                            }
                            None => label
                                .push_str(&format!(" · {}", self.t("范围", view.chinese_script))),
                        }
                        let response = styled_list_button(
                            ui,
                            &label,
                            color,
                            30.0,
                            is_selected,
                            map_highlighted,
                            theme,
                        );
                        let response = match record.cell {
                            Some(_) => response.on_hover_text(
                                self.t("点击在地图上高亮这个坐标", view.chinese_script),
                            ),
                            None => response.on_hover_text(self.t(
                                "范围资料没有单一坐标，只供查阅，不会在地图上高亮",
                                view.chinese_script,
                            )),
                        };
                        let scroll_selected = self.consume_gathering_scroll(&record.key);
                        if scroll_selected || map_highlighted {
                            ui.scroll_to_rect(response.rect, Some(egui::Align::Center));
                        }
                        if response.clicked() {
                            if let Some(cell) = record.cell {
                                self.select_marker(
                                    &record.key,
                                    pos2(cell.east as f32 + 0.5, cell.south as f32 + 0.5),
                                );
                            }
                        }
                        // Keep the authored range visible under points derived
                        // from its passable center, as well as under range-only rows.
                        let show_place = !record.place.is_empty()
                            && (record.cell.is_none()
                                || record.place.contains('~')
                                || record.place.contains('～'));
                        if show_place {
                            ui.label(secondary_text(
                                theme,
                                format!(
                                    "  {}：{}",
                                    self.t("位置", view.chinese_script),
                                    record.place
                                ),
                            ));
                        }
                        if !record.note.is_empty() {
                            ui.label(secondary_text(
                                theme,
                                format!(
                                    "  {}：{}",
                                    self.t("备注", view.chinese_script),
                                    record.note
                                ),
                            ));
                        }
                        ui.add_space(2.0);
                    }
                });
        });
    }

    fn map(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let ctx = ui.ctx().clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme.surface))
            .show(ui, |ui| {
                let Some(selected) = &view.library.selected else {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new(
                                self.t("按名称搜索并选择一张固定地图", view.chinese_script),
                            )
                            .size(17.0)
                            .color(secondary_color(theme)),
                        );
                    });
                    return;
                };
                let scene = &selected.scene;
                self.synchronize(scene);
                if self.apply_pending_search_focus(selected, view, actions) {
                    ctx.request_repaint();
                }
                if self.selected_marker.as_deref().is_some_and(|key| {
                    !scene.gathering.iter().any(|point| point.key == key)
                        && !selected
                            .gathering_records
                            .iter()
                            .any(|record| record.key == key && record.cell.is_none())
                }) {
                    self.selected_marker = None;
                    self.scroll_to_gathering = None;
                }
                if self.selected_annotation.as_deref().is_some_and(|id| {
                    !selected
                        .all_annotations
                        .iter()
                        .any(|annotation| annotation.id == id)
                }) {
                    self.selected_annotation = None;
                    self.scroll_to_annotation = None;
                    self.annotation_confirm_delete = None;
                }
                ui.add_space(6.0);
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(6.0);
                    if ui.button("−").clicked() {
                        self.zoom = (self.zoom / 1.25).max(1.0);
                    }
                    ui.label(format!("{:.0}%", self.zoom * 100.0));
                    if ui.button("+").clicked() {
                        self.zoom = (self.zoom * 1.25).min(16.0);
                    }
                    if ui.button("100%").clicked() {
                        self.zoom = 1.0;
                        self.center = pos2(
                            scene.pixels.width as f32 * 0.5,
                            scene.pixels.height as f32 * 0.5,
                        );
                    }
                    ui.label(
                        RichText::new(self.t(
                            if ui.available_width() < 135.0 {
                                "滚轮缩放 · 拖动"
                            } else {
                                "滚轮缩放 · 拖动平移"
                            },
                            view.chinese_script,
                        ))
                        .size(14.5)
                        .color(secondary_color(theme)),
                    );
                });
                if !view.gathering_visible {
                    egui::Frame::new()
                        .fill(theme.panel)
                        .stroke(Stroke::new(1.0, theme.muted))
                        .inner_margin(7.0)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(self.t(
                                        "“显示采集坐标”已关闭，地图暂不绘制采集图标。",
                                        view.chinese_script,
                                    ))
                                    .color(theme.route_unknown),
                                );
                                if ui
                                    .button(self.t("开启并显示", view.chinese_script))
                                    .clicked()
                                {
                                    actions.push(UiAction::SetGatheringVisible(true));
                                }
                            });
                        });
                }
                let (canvas, response) = ui.allocate_exact_size(
                    ui.available_size().max(vec2(320.0, 240.0)),
                    Sense::click_and_drag(),
                );
                let painter = ui.painter_at(canvas);
                painter.rect_filled(canvas, 0.0, theme.wall_interior);
                let navigation_overlay_status =
                    self.navigation_overlay_status(view.chinese_script, theme);
                let navigation_overlay =
                    navigation_overlay_layout(canvas, navigation_overlay_status.is_some());
                let navigation_overlay_rects: Vec<Rect> = navigation_overlay.rects().collect();
                let pointer_on_navigation_overlay = response
                    .hover_pos()
                    .is_some_and(|pointer| navigation_overlay.contains(pointer));
                if (self.annotation_mode
                    || self.route_draft.is_some()
                    || self.library_navigation.is_some())
                    && response.hovered()
                    && !pointer_on_navigation_overlay
                {
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                self.ensure_texture(&ctx, scene, &selected.id);
                let map_size = vec2(scene.pixels.width as f32, scene.pixels.height as f32);
                let map_center = pos2(map_size.x * 0.5, map_size.y * 0.5);
                let (base_cw, base_ch) = fit_isometric_cells(map_size, canvas.size());
                let mut cw = base_cw * self.zoom;
                let mut ch = base_ch * self.zoom;
                if response.hovered() && !pointer_on_navigation_overlay {
                    let wheel = ui.input(|input| {
                        input
                            .events
                            .iter()
                            .filter_map(|event| match event {
                                egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                                    egui::MouseWheelUnit::Line => delta.y,
                                    egui::MouseWheelUnit::Point => delta.y / 40.0,
                                    egui::MouseWheelUnit::Page => delta.y * 10.0,
                                }),
                                _ => None,
                            })
                            .sum::<f32>()
                    });
                    if wheel.abs() > f32::EPSILON {
                        let new_zoom = (self.zoom * 1.25_f32.powf(wheel)).clamp(1.0, 16.0);
                        if let Some(cursor) = response.hover_pos() {
                            self.center = center_after_cursor_zoom(
                                self.center,
                                canvas.center(),
                                cursor,
                                base_cw,
                                base_ch,
                                self.zoom,
                                new_zoom,
                            );
                        }
                        self.zoom = new_zoom;
                        cw = base_cw * new_zoom;
                        ch = base_ch * new_zoom;
                        if new_zoom <= 1.001 {
                            self.center = map_center;
                        }
                    }
                }
                if response.dragged() && !pointer_on_navigation_overlay {
                    self.center -= isometric_inverse(response.drag_delta(), cw, ch);
                }
                let origin = canvas.center() - isometric_raw(self.center.x, self.center.y, cw, ch);
                let to_screen_world =
                    |east: f32, south: f32| origin + isometric_raw(east, south, cw, ch);
                if let Some((_, texture)) = &self.texture {
                    paint_isometric_map(&painter, texture, map_size, to_screen_world, theme);
                }
                let to_screen =
                    |east: i32, south: i32| to_screen_world(east as f32 + 0.5, south as f32 + 0.5);
                let marker_centers =
                    overlapping_marker_centers(&scene.gathering, &selected.annotations, |cell| {
                        to_screen(cell.east, cell.south)
                    });
                let teleport_centers: Vec<Pos2> = scene
                    .teleports
                    .iter()
                    .map(|teleport| to_screen_world(teleport.center[0], teleport.center[1]))
                    .collect();
                let mut route_action_rect = None;
                let mut route_action_requested = false;
                if let Some(route) = self.library_route.as_ref() {
                    let points: Vec<Pos2> = route
                        .path
                        .iter()
                        .map(|cell| to_screen(cell.east, cell.south))
                        .collect();
                    if points.len() >= 2 {
                        let color = if route.uses_unknown || route.approximate {
                            theme.route_unknown
                        } else {
                            theme.route
                        };
                        let midpoint = route_polyline_midpoint(&points);
                        let button_rect =
                            route_action_button_rect(&points, canvas, &navigation_overlay_rects);
                        paint_navigation_path(
                            &painter,
                            &points,
                            theme,
                            route.uses_unknown || route.approximate,
                        );
                        if let (Some(midpoint), Some(rect)) = (midpoint, button_rect) {
                            let anchor = pos2(
                                midpoint
                                    .x
                                    .clamp(canvas.left() + 12.0, canvas.right() - 12.0),
                                midpoint
                                    .y
                                    .clamp(canvas.top() + 12.0, canvas.bottom() - 12.0),
                            );
                            painter.line_segment(
                                [anchor, pos2(rect.center().x, rect.bottom())],
                                Stroke::new(1.5, color),
                            );
                            painter.circle_filled(anchor, 3.5, color);
                            let can_convert = !route.approximate && route.path.len() >= 2;
                            let label = self.t("转为路线标记", view.chinese_script);
                            let button = if can_convert {
                                egui::Button::new(
                                    RichText::new(label).strong().color(Color32::WHITE),
                                )
                                .fill(theme.accent)
                                .stroke(Stroke::new(1.0, theme.surface))
                            } else {
                                egui::Button::new(RichText::new(label).color(theme.muted))
                                    .fill(theme.panel)
                                    .stroke(Stroke::new(1.0, theme.muted))
                            };
                            let response = ui
                                .scope_builder(
                                    egui::UiBuilder::new().max_rect(rect).layout(
                                        egui::Layout::centered_and_justified(
                                            egui::Direction::TopDown,
                                        ),
                                    ),
                                    |ui| ui.add_enabled(can_convert, button),
                                )
                                .inner;
                            let response = if !can_convert {
                                response.on_disabled_hover_text(self.t(
                                    "没有完整的起终点路径，方向示意不能保存为路线标记",
                                    view.chinese_script,
                                ))
                            } else if route.uses_unknown {
                                response.on_hover_text(self.t(
                                    "立即保存为“备选”路线标记并添加风险备注，随后自动选中",
                                    view.chinese_script,
                                ))
                            } else {
                                response.on_hover_text(self.t(
                                    "立即保存为路线标记，自动选中并在主地图显示",
                                    view.chinese_script,
                                ))
                            };
                            if response.clicked() {
                                route_action_requested = true;
                            }
                            route_action_rect = Some(rect);
                        }
                    }
                }
                if route_action_requested
                    && self.save_library_route_as_marker(
                        &selected.map_key,
                        &view.library.selected_annotation_scheme,
                        view.chinese_script,
                        view.library.route_save_revision,
                        actions,
                    )
                {
                    ctx.request_repaint();
                }
                let pointer_on_route_action = route_action_rect.is_some_and(|rect| {
                    response
                        .interact_pointer_pos()
                        .or_else(|| response.hover_pos())
                        .is_some_and(|pointer| rect.contains(pointer))
                });
                let pointer_on_navigation_controls = response
                    .interact_pointer_pos()
                    .or_else(|| response.hover_pos())
                    .is_some_and(|pointer| navigation_overlay.contains(pointer));
                let pointer_on_map_overlay =
                    pointer_on_route_action || pointer_on_navigation_controls;
                let clicked_cell = if response.clicked() && !pointer_on_map_overlay {
                    response.interact_pointer_pos().and_then(|pointer| {
                        let map_position = isometric_inverse(pointer - origin, cw, ch);
                        let east = map_position.x.floor() as i32;
                        let south = map_position.y.floor() as i32;
                        (east >= 0
                            && south >= 0
                            && east < scene.pixels.width as i32
                            && south < scene.pixels.height as i32)
                            .then_some(Cell::new(east, south))
                    })
                } else {
                    None
                };
                let clicked_teleport_index = if response.clicked()
                    && !pointer_on_map_overlay
                    && self.route_draft.is_none()
                    && !self.annotation_mode
                    && self.library_navigation.is_none()
                {
                    response.interact_pointer_pos().and_then(|pointer| {
                        hovered_teleport_over_map(
                            pointer,
                            &teleport_centers,
                            &marker_centers.annotations,
                            &scene.gathering,
                            &marker_centers.gathering,
                        )
                    })
                } else {
                    None
                };
                if let Some(draft) = self.route_draft.as_mut() {
                    if let Some(cell) = clicked_cell {
                        draft.append(view, cell);
                        self.selected_marker = None;
                        self.selected_annotation = None;
                        self.selected_route = None;
                    }
                } else if self.annotation_mode {
                    if let Some(cell) = clicked_cell {
                        self.annotation_draft = Some(AnnotationDraft {
                            id: None,
                            scheme_id: view.library.selected_annotation_scheme.clone(),
                            map_key: selected.map_key.clone(),
                            kind: AnnotationKind::Npc,
                            cell,
                            name: String::new(),
                            note: String::new(),
                        });
                        self.annotation_mode = false;
                        self.selected_marker = None;
                        self.selected_annotation = None;
                    }
                } else if self.library_navigation.is_some() {
                    if let Some(cell) = clicked_cell {
                        self.pick_navigation_cell(cell, scene.terrain.as_ref());
                    }
                } else if let Some(index) = clicked_teleport_index {
                    match teleport_activation(
                        &scene.teleports[index],
                        selected.static_exits.as_deref(),
                    ) {
                        Some(TeleportActivation::Open { catalog_id }) => {
                            self.teleport_choice_notice = None;
                            self.request_switch(view, LibrarySwitch::map(&catalog_id), actions);
                        }
                        Some(TeleportActivation::NeedsChoice) => {
                            self.reveal_exits = true;
                            self.teleport_choice_notice = Some((
                                self.t(
                                    "该传送点有多个可能目的地，请从右侧“跨图传送”选择",
                                    view.chinese_script,
                                ),
                                Instant::now(),
                            ));
                            ctx.request_repaint();
                        }
                        None => {}
                    }
                }
                let route_animation_elapsed = self.blink_epoch.elapsed().as_secs_f32();
                for route in &selected.routes {
                    if !route.visible {
                        continue;
                    }
                    let points: Vec<Pos2> = route
                        .waypoints
                        .iter()
                        .map(|cell| to_screen(cell.east, cell.south))
                        .collect();
                    let color = route_style_color(route.style, route.accent);
                    let selected_now = self.selected_route.as_deref() == Some(route.id.as_str());
                    paint_saved_route(
                        &painter,
                        &points,
                        color,
                        route.direction == RouteDirection::Forward,
                        route.style != RouteStyle::Recommended,
                        selected_now,
                    );
                    if selected_now {
                        paint_route_flow(
                            &painter,
                            &points,
                            color,
                            route.direction == RouteDirection::Forward,
                            route_animation_elapsed,
                        );
                    }
                }
                if let Some(draft) = self
                    .route_draft
                    .as_ref()
                    .filter(|draft| draft.belongs_to(view))
                {
                    let points: Vec<Pos2> = draft
                        .waypoints
                        .iter()
                        .map(|cell| to_screen(cell.east, cell.south))
                        .collect();
                    paint_saved_route(
                        &painter,
                        &points,
                        route_style_color(
                            draft.style,
                            view.library
                                .annotation_schemes
                                .iter()
                                .find(|scheme| scheme.id == draft.scheme_id)
                                .map(|scheme| scheme.color)
                                .unwrap_or([47, 143, 112]),
                        ),
                        draft.direction == RouteDirection::Forward,
                        draft.style != RouteStyle::Recommended,
                        true,
                    );
                    for (index, point) in points.iter().enumerate() {
                        painter.text(
                            *point + vec2(0.0, -10.0),
                            egui::Align2::CENTER_CENTER,
                            (index + 1).to_string(),
                            egui::FontId::proportional(10.5),
                            Color32::WHITE,
                        );
                    }
                }
                for point in &scene.stairs {
                    let center = to_screen(point.cell.east, point.cell.south);
                    painter.circle_filled(center, 5.0, theme.selection);
                    painter.circle_stroke(center, 5.5, Stroke::new(1.5, theme.surface));
                }
                for center in &teleport_centers {
                    paint_teleport(&painter, *center, theme);
                }
                for (index, point) in scene.gathering.iter().enumerate() {
                    let icon_texture = point.icon_path.as_deref().and_then(|path| {
                        self.gathering_icons
                            .texture(&ctx, path)
                            .map(|texture| texture.id())
                    });
                    paint_gathering_icon(
                        &painter,
                        marker_centers.gathering[index],
                        point,
                        self.selected_marker.as_deref() == Some(point.key.as_str()),
                        self.blink_epoch.elapsed().as_millis() / 420,
                        icon_texture,
                    );
                }
                if let Some(index) = self
                    .selected_marker
                    .as_deref()
                    .and_then(|key| scene.gathering.iter().position(|point| point.key == key))
                {
                    let center = marker_centers.gathering[index];
                    let phase = self.blink_epoch.elapsed().as_secs_f32() % 1.0;
                    let radius = 14.0 + phase * 8.0;
                    let alpha = (230.0 * (1.0 - phase) + 45.0) as u8;
                    let pulse = Color32::from_rgba_unmultiplied(255, 210, 48, alpha);
                    painter.circle_stroke(center, radius, Stroke::new(3.0, pulse));
                    painter.circle_stroke(
                        center,
                        radius + 3.0,
                        Stroke::new(1.2, Color32::from_black_alpha(145)),
                    );
                }
                for (annotation, center) in
                    selected.annotations.iter().zip(&marker_centers.annotations)
                {
                    paint_annotation_marker(
                        &painter,
                        *center,
                        annotation,
                        self.selected_annotation.as_deref() == Some(annotation.id.as_str()),
                    );
                }
                if let Some(index) = self
                    .selected_annotation
                    .as_deref()
                    .and_then(|id| selected.annotations.iter().position(|item| item.id == id))
                {
                    let annotation = &selected.annotations[index];
                    let center = marker_centers.annotations[index];
                    let phase = self.blink_epoch.elapsed().as_secs_f32() % 1.0;
                    let radius = 15.0 + phase * 8.0;
                    let alpha = (235.0 * (1.0 - phase) + 45.0) as u8;
                    let color = annotation_color(annotation.kind);
                    let pulse =
                        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha);
                    painter.circle_stroke(center, radius, Stroke::new(3.0, pulse));
                    painter.circle_stroke(
                        center,
                        radius + 3.0,
                        Stroke::new(1.2, Color32::from_black_alpha(150)),
                    );
                }
                let navigation_endpoints = match self.library_navigation {
                    Some(LibraryNavigation::PickEnd { start }) => Some((start, None)),
                    Some(LibraryNavigation::PickStart) | None => self
                        .library_route
                        .as_ref()
                        .and_then(|route| Some((*route.path.first()?, Some(*route.path.last()?)))),
                };
                if let Some((start, end)) = navigation_endpoints {
                    paint_route_endpoint(
                        &painter,
                        to_screen(start.east, start.south),
                        "S",
                        Color32::from_rgb(37, 155, 105),
                    );
                    if let Some(end) = end {
                        paint_route_endpoint(
                            &painter,
                            to_screen(end.east, end.south),
                            "E",
                            Color32::from_rgb(224, 83, 72),
                        );
                    }
                }
                let navigation_was_active = navigation_overlay_status.is_some();
                if let Some((status, status_color)) = navigation_overlay_status.as_ref() {
                    if let Some(status_rect) = navigation_overlay.status {
                        painter.rect_filled(
                            status_rect.translate(vec2(0.0, 1.0)),
                            9.0,
                            Color32::from_black_alpha(35),
                        );
                        painter.rect_filled(status_rect, 9.0, theme.surface);
                        painter.rect_stroke(
                            status_rect,
                            9.0,
                            Stroke::new(1.5, status_color.gamma_multiply(0.65)),
                            egui::StrokeKind::Inside,
                        );
                        let galley = painter.layout(
                            status.clone(),
                            egui::FontId::proportional(14.0),
                            *status_color,
                            (status_rect.width() - 20.0).max(40.0),
                        );
                        painter.galley(
                            pos2(
                                status_rect.left() + 10.0,
                                status_rect.center().y - galley.size().y * 0.5,
                            ),
                            galley,
                            *status_color,
                        );
                    }
                }
                let navigation_action_label = if navigation_was_active {
                    self.t("取消导航", view.chinese_script)
                } else {
                    self.t("开始导航", view.chinese_script)
                };
                let navigation_action_fill = if navigation_was_active {
                    theme.route_unknown
                } else if self.route_draft.is_some() {
                    theme.muted
                } else {
                    theme.accent
                };
                let navigation_action = egui::Button::new(
                    RichText::new(navigation_action_label)
                        .strong()
                        .color(Color32::WHITE),
                )
                .fill(navigation_action_fill)
                .stroke(Stroke::new(1.0, Color32::WHITE.gamma_multiply(0.45)));
                let navigation_action_response = ui
                    .scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(navigation_overlay.action)
                            .layout(egui::Layout::centered_and_justified(
                                egui::Direction::TopDown,
                            )),
                        |ui| {
                            ui.add_enabled(
                                navigation_was_active || self.route_draft.is_none(),
                                navigation_action,
                            )
                        },
                    )
                    .inner
                    .on_hover_text(self.t(
                        if !navigation_was_active && self.route_draft.is_some() {
                            "请先保存或取消当前路线草稿"
                        } else if navigation_was_active {
                            "取消当前导航并清除临时路线"
                        } else {
                            "点击后在地图上依次选择导航起点和终点"
                        },
                        view.chinese_script,
                    ));
                if navigation_action_response.clicked()
                    && (navigation_was_active || self.route_draft.is_none())
                {
                    if navigation_was_active {
                        self.clear_library_navigation();
                    } else {
                        self.start_library_navigation();
                    }
                    ctx.request_repaint();
                }
                if self
                    .teleport_choice_notice
                    .as_ref()
                    .is_some_and(|(_, started)| started.elapsed() >= Duration::from_secs(3))
                {
                    self.teleport_choice_notice = None;
                }
                if let Some((notice, _)) = self.teleport_choice_notice.as_ref() {
                    let galley = painter.layout(
                        notice.clone(),
                        egui::FontId::proportional(13.5),
                        theme.text,
                        (canvas.width() - 80.0).clamp(180.0, 420.0),
                    );
                    let size = galley.size() + vec2(24.0, 14.0);
                    let rect = Rect::from_center_size(
                        pos2(canvas.center().x, canvas.bottom() - 22.0 - size.y * 0.5),
                        size,
                    );
                    painter.rect_filled(
                        rect.translate(vec2(0.0, 2.0)),
                        9.0,
                        Color32::from_black_alpha(55),
                    );
                    painter.rect_filled(rect, 9.0, theme.panel);
                    painter.rect_stroke(
                        rect,
                        9.0,
                        Stroke::new(1.4, theme.route_unknown.gamma_multiply(0.7)),
                        egui::StrokeKind::Inside,
                    );
                    painter.galley(rect.min + vec2(12.0, 7.0), galley, theme.text);
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
                let cursor = response.hover_pos().filter(|pointer| {
                    !route_action_rect.is_some_and(|rect| rect.contains(*pointer))
                        && !navigation_overlay.contains(*pointer)
                });
                let hovering_annotation = cursor.and_then(|cursor| {
                    selected
                        .annotations
                        .iter()
                        .zip(&marker_centers.annotations)
                        .find(|(_, center)| center.distance(cursor) <= 18.0)
                        .map(|(annotation, _)| annotation)
                });
                let mut hovering_gathering = if hovering_annotation.is_none() {
                    cursor.and_then(|cursor| {
                        hovered_gathering_point(&scene.gathering, &marker_centers.gathering, cursor)
                    })
                } else {
                    None
                };
                let mut hovering_teleport = None;
                if hovering_annotation.is_none() {
                    hovering_teleport = cursor.and_then(|cursor| {
                        hovered_teleport_over_map(
                            cursor,
                            &teleport_centers,
                            &marker_centers.annotations,
                            &scene.gathering,
                            &marker_centers.gathering,
                        )
                    });
                    if hovering_teleport.is_some() {
                        hovering_gathering = None;
                    }
                }
                let idle_map_browsing = !self.annotation_mode
                    && self.route_draft.is_none()
                    && self.library_navigation.is_none();
                let hovering_route = if idle_map_browsing
                    && hovering_annotation.is_none()
                    && hovering_gathering.is_none()
                    && hovering_teleport.is_none()
                {
                    cursor.and_then(|cursor| {
                        hovered_saved_route(&selected.routes, cursor, |cell| {
                            to_screen(cell.east, cell.south)
                        })
                    })
                } else {
                    None
                };
                let hovered_item = if idle_map_browsing {
                    hovering_annotation
                        .map(|annotation| LibraryMapHover::Annotation(annotation.id.clone()))
                        .or_else(|| {
                            hovering_gathering
                                .map(|point| LibraryMapHover::Gathering(point.key.clone()))
                        })
                        .or_else(|| {
                            hovering_teleport.map(|index| {
                                LibraryMapHover::Teleport(scene.teleports[index].anchor)
                            })
                        })
                        .or_else(|| {
                            hovering_route.map(|route| LibraryMapHover::Route(route.id.clone()))
                        })
                } else {
                    None
                };
                if self.hovered_map_item != hovered_item {
                    self.hovered_map_item = hovered_item;
                    ctx.request_repaint();
                }
                if idle_map_browsing {
                    if let Some(index) = hovering_teleport {
                        if teleport_activation(
                            &scene.teleports[index],
                            selected.static_exits.as_deref(),
                        )
                        .is_some()
                        {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    }
                }
                if let Some(cursor) = cursor {
                    let map_position = isometric_inverse(cursor - origin, cw, ch);
                    let east = map_position.x.floor() as i32;
                    let south = map_position.y.floor() as i32;
                    if east >= 0
                        && south >= 0
                        && east < scene.pixels.width as i32
                        && south < scene.pixels.height as i32
                    {
                        let text = if let Some(annotation) = hovering_annotation {
                            format!(
                                "{} · {}\n{}：{}\n东 {}, 南 {}\n{}：{}",
                                annotation_kind_label(annotation.kind, view.chinese_script),
                                annotation.name,
                                self.t("方案", view.chinese_script),
                                annotation.scheme_name,
                                annotation.cell.east,
                                annotation.cell.south,
                                self.t("备注", view.chinese_script),
                                if annotation.note.is_empty() {
                                    self.t("无", view.chinese_script)
                                } else {
                                    annotation.note.clone()
                                }
                            )
                        } else if let Some(point) = hovering_gathering {
                            gathering_tooltip_text(point, view.chinese_script)
                        } else if let Some(index) = hovering_teleport {
                            let mut text =
                                teleport_tooltip_text(&scene.teleports[index], view.chinese_script);
                            if let Some(activation) = teleport_activation(
                                &scene.teleports[index],
                                selected.static_exits.as_deref(),
                            ) {
                                text.push('\n');
                                text.push_str(&self.t(
                                    match activation {
                                        TeleportActivation::Open { .. } => "点击打开目标地图",
                                        TeleportActivation::NeedsChoice => {
                                            "对应多个目的地，请从右侧“跨图传送”选择"
                                        }
                                    },
                                    view.chinese_script,
                                ));
                            }
                            text
                        } else if let Some(route) = hovering_route {
                            saved_route_tooltip_text(route, view.chinese_script)
                        } else {
                            self.t(&format!("东 {}, 南 {}", east, south), view.chinese_script)
                        };
                        let galley = painter.layout(
                            text,
                            egui::FontId::proportional(13.0),
                            theme.text,
                            if hovering_gathering.is_some() {
                                300.0
                            } else {
                                280.0
                            },
                        );
                        let tooltip =
                            hover_tooltip_rect(cursor, galley.size() + vec2(14.0, 8.0), canvas);
                        painter.rect_filled(tooltip, 5.0, theme.surface);
                        painter.rect_stroke(
                            tooltip,
                            5.0,
                            Stroke::new(1.0, theme.muted),
                            egui::StrokeKind::Inside,
                        );
                        painter.galley(tooltip.min + vec2(7.0, 4.0), galley, theme.text);
                    }
                }
            });
    }

    fn synchronize(&mut self, scene: &MapScene) {
        if self.scene_key.as_deref() != Some(scene.key.as_str()) {
            self.scene_key = Some(scene.key.clone());
            self.texture = None;
            self.zoom = 1.0;
            self.center = pos2(
                scene.pixels.width as f32 * 0.5,
                scene.pixels.height as f32 * 0.5,
            );
            self.selected_marker = None;
            self.scroll_to_gathering = None;
            self.selected_annotation = None;
            self.scroll_to_annotation = None;
            self.hovered_map_item = None;
            self.annotation_mode = false;
            self.annotation_draft = None;
            self.annotation_confirm_delete = None;
            self.library_navigation = None;
            self.library_route = None;
            if self.route_draft.is_none() {
                self.pending_route_save_revision = None;
            }
            self.pending_route_scroll = None;
            self.route_confirm_delete = None;
            self.teleport_choice_notice = None;
            self.reveal_exits = false;
        }
    }

    fn ensure_texture(&mut self, ctx: &egui::Context, scene: &MapScene, key: &str) {
        if self
            .texture
            .as_ref()
            .is_some_and(|(revision, _)| *revision == scene.revision)
        {
            return;
        }
        let image = egui::ColorImage::from_rgba_unmultiplied(
            [scene.pixels.width, scene.pixels.height],
            &scene.pixels.rgba,
        );
        let texture = ctx.load_texture(
            format!("library-{key}-{}", scene.revision).replace(['/', ':', '.'], "-"),
            image,
            TextureOptions::NEAREST,
        );
        self.texture = Some((scene.revision, texture));
    }

    fn show_annotation_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        viewport_rect: egui::Rect,
    ) -> Option<AnnotationDialogLayout> {
        let editing = self.annotation_draft.as_ref()?.id.is_some();
        let mut pending_action = None;
        let mut cancel = false;
        let title = self.t(
            if editing {
                "编辑地图标记"
            } else {
                "添加地图标记"
            },
            view.chinese_script,
        );
        let coordinate_label = self.t("标注坐标", view.chinese_script);
        let kind_heading = self.t("标注类型", view.chinese_script);
        let name_heading = self.t("名称", view.chinese_script);
        let name_hint = self.t(
            "例如：任务 NPC、铁矿、怪物 / 战斗点、隐藏入口",
            view.chinese_script,
        );
        let note_heading = self.t("备注", view.chinese_script);
        let note_hint = self.t(
            "可选：出现条件、携带物品、对话选项、注意事项",
            view.chinese_script,
        );
        let cancel_label = self.t("取消", view.chinese_script);
        let save_label = self.t("保存标注", view.chinese_script);
        let active_scheme_name = view
            .library
            .annotation_schemes
            .iter()
            .find(|scheme| scheme.id == view.library.selected_annotation_scheme)
            .map(|scheme| scheme.name.as_str())
            .unwrap_or("—");
        let scheme_label = format!(
            "{}：{}",
            self.t("保存到方案", view.chinese_script),
            active_scheme_name
        );
        let privacy_label = self.t(
            "标记只保存在本机，不会上传；只有点击“导出”才会生成分享文件。",
            view.chinese_script,
        );
        let dialog_width = (viewport_rect.width() - 48.0).clamp(380.0, 480.0);
        let dialog_height = (viewport_rect.height() - 80.0).clamp(360.0, 440.0);
        let dialog_rect =
            egui::Rect::from_center_size(viewport_rect.center(), vec2(dialog_width, dialog_height));
        let inner_rect = dialog_rect.shrink(12.0);
        let content_rect = inner_rect.shrink2(vec2(2.0, 0.0));
        let mut layout_result = None;
        egui::Area::new(Id::new("map-annotation-dialog-fixed"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog_rect.min)
            .default_size(dialog_rect.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.painter().rect(
                    dialog_rect,
                    7.0,
                    theme.panel,
                    Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                let content = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(content_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog_rect);
                        let text_width = content_rect.width();
                        let title_rect = paint_text_block(
                            ui,
                            &title,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(6.0);
                        let draft = self
                            .annotation_draft
                            .as_mut()
                            .expect("annotation draft exists");
                        paint_text_block(
                            ui,
                            &format!(
                                "{} ({},{})",
                                coordinate_label, draft.cell.east, draft.cell.south
                            ),
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        paint_text_block(
                            ui,
                            &scheme_label,
                            egui::FontId::proportional(14.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(5.0);
                        paint_text_block(
                            ui,
                            &kind_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            for kind in AnnotationKind::ALL {
                                if ui
                                    .selectable_label(
                                        draft.kind == kind,
                                        annotation_kind_label(kind, view.chinese_script),
                                    )
                                    .clicked()
                                {
                                    draft.kind = kind;
                                }
                            }
                        });
                        ui.add_space(4.0);
                        paint_text_block(
                            ui,
                            &name_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        ui.add(
                            egui::TextEdit::singleline(&mut draft.name)
                                .hint_text(&name_hint)
                                .desired_width(text_width),
                        );
                        ui.add_space(5.0);
                        paint_text_block(
                            ui,
                            &note_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        let note_height = (ui.available_height() - 63.0).clamp(64.0, 190.0);
                        let note = egui::ScrollArea::vertical()
                            .id_salt("map-annotation-note-scroll")
                            .min_scrolled_height(note_height)
                            .max_height(note_height)
                            .max_width(text_width)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut draft.note)
                                        .hint_text(&note_hint)
                                        .desired_rows(3)
                                        .desired_width((text_width - 16.0).max(200.0)),
                                );
                            });
                        ui.add_space(4.0);
                        let footer = ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(&cancel_label).clicked() {
                                    cancel = true;
                                }
                                let can_save = !draft.name.trim().is_empty();
                                if ui
                                    .add_enabled(can_save, egui::Button::new(&save_label))
                                    .clicked()
                                {
                                    pending_action = Some(if let Some(id) = &draft.id {
                                        UiAction::UpdateAnnotation {
                                            id: id.clone(),
                                            kind: draft.kind,
                                            name: draft.name.trim().to_owned(),
                                            note: draft.note.trim().to_owned(),
                                        }
                                    } else {
                                        UiAction::AddAnnotation {
                                            scheme_id: draft.scheme_id.clone(),
                                            map_key: draft.map_key.clone(),
                                            kind: draft.kind,
                                            cell: draft.cell,
                                            name: draft.name.trim().to_owned(),
                                            note: draft.note.trim().to_owned(),
                                        }
                                    });
                                }
                            },
                        );
                        let privacy = paint_text_block(
                            ui,
                            &privacy_label,
                            egui::FontId::proportional(13.0),
                            secondary_color(theme),
                            text_width,
                        );
                        (
                            ui.min_rect(),
                            title_rect,
                            note.inner_rect,
                            footer.response.rect,
                            privacy,
                        )
                    },
                );
                let (content, title, note, footer, privacy) = content.inner;
                layout_result = Some(AnnotationDialogLayout {
                    dialog: dialog_rect,
                    content,
                    title,
                    note,
                    footer,
                    privacy,
                });
            });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if let Some(action) = pending_action {
            actions.push(action);
            self.annotation_draft = None;
        } else if cancel {
            self.annotation_draft = None;
        }
        layout_result
    }
    fn show_scheme_editor_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        viewport_rect: egui::Rect,
    ) -> Option<SchemeEditorLayout> {
        let editor = self.scheme_editor.as_ref()?;
        let (editing_id, title, hint, initial_name) = match editor {
            SchemeEditor::Create { name } => (
                None,
                self.t("新建标记方案", view.chinese_script),
                self.t("例如：任务 A、供货路线、每晚活动", view.chinese_script),
                name.clone(),
            ),
            SchemeEditor::Rename { id, name } => (
                Some(id.clone()),
                self.t("重命名标记方案", view.chinese_script),
                self.t("输入新的方案名称", view.chinese_script),
                name.clone(),
            ),
        };
        let mut name = initial_name;
        let mut pending_action = None;
        let mut cancel = false;
        let explanation = self.t(
            "方案是命名的标记层，可以包含多张地图的标记。导入和已有方案不会被覆盖。",
            view.chinese_script,
        );
        let cancel_label = self.t("取消", view.chinese_script);
        let save_label = self.t(
            if editing_id.is_some() {
                "保存名称"
            } else {
                "创建方案"
            },
            view.chinese_script,
        );
        let dialog_width = (viewport_rect.width() - 32.0).clamp(340.0, 410.0);
        let dialog_height = 176.0_f32.min((viewport_rect.height() - 24.0).max(140.0));
        let dialog_rect =
            egui::Rect::from_center_size(viewport_rect.center(), vec2(dialog_width, dialog_height));
        let inner_rect = dialog_rect.shrink(12.0);
        let mut layout_result = None;
        egui::Area::new(Id::new("annotation-scheme-editor-fixed"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog_rect.min)
            .default_size(dialog_rect.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    dialog_rect.translate(vec2(0.0, 2.0)),
                    8.0,
                    Color32::from_black_alpha(45),
                );
                ui.painter().rect(
                    dialog_rect,
                    8.0,
                    theme.panel,
                    Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                let layout = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog_rect);
                        let text_width = inner_rect.width();
                        let title_rect = paint_text_block(
                            ui,
                            &title,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(4.0);
                        let explanation_rect = paint_text_block(
                            ui,
                            &explanation,
                            egui::FontId::proportional(14.0),
                            secondary_color(theme),
                            text_width,
                        );
                        ui.add_space(6.0);
                        let response = ui.add_sized(
                            [text_width, 30.0],
                            egui::TextEdit::singleline(&mut name)
                                .id_salt("scheme-name")
                                .return_key(None)
                                .hint_text(hint)
                                .desired_width(text_width),
                        );
                        let submitted =
                            crate::popup_input_entered(&response, &mut self.scheme_focus_pending);
                        ui.add_space(6.0);
                        let footer = ui.allocate_ui_with_layout(
                            vec2(text_width, 28.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                let can_save = !name.trim().is_empty();
                                if ui
                                    .add_enabled(can_save, egui::Button::new(save_label))
                                    .clicked()
                                    || (submitted && can_save)
                                {
                                    pending_action = Some(match &editing_id {
                                        Some(id) => UiAction::RenameAnnotationScheme {
                                            id: id.clone(),
                                            name: name.trim().to_owned(),
                                        },
                                        None => UiAction::CreateAnnotationScheme {
                                            name: name.trim().to_owned(),
                                        },
                                    });
                                }
                                if ui.button(cancel_label).clicked() {
                                    cancel = true;
                                }
                            },
                        );
                        (
                            ui.min_rect(),
                            title_rect,
                            explanation_rect,
                            response.rect,
                            footer.response.rect,
                        )
                    },
                );
                let (content, title, explanation, input, footer) = layout.inner;
                layout_result = Some(SchemeEditorLayout {
                    dialog: dialog_rect,
                    content,
                    title,
                    explanation,
                    input,
                    footer,
                });
            });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if let Some(action) = pending_action {
            if matches!(action, UiAction::CreateAnnotationScheme { .. }) {
                self.request_switch(view, LibrarySwitch::Action(action), actions);
            } else {
                actions.push(action);
            }
            self.scheme_editor = None;
        } else if cancel {
            self.scheme_editor = None;
        } else if let Some(editor) = self.scheme_editor.as_mut() {
            // The TextEdit works on a frame-local buffer. Persist it back into the dialog
            // state or every frame starts again from the original empty/old name.
            match editor {
                SchemeEditor::Create { name: stored }
                | SchemeEditor::Rename { name: stored, .. } => {
                    *stored = name;
                }
            }
        }
        layout_result
    }

    fn show_marker_import_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        viewport_rect: egui::Rect,
    ) -> Option<MarkerImportLayout> {
        self.scheme_import.as_ref()?;
        let title = self.t("导入标记方案", view.chinese_script);
        let explanation = self.t(
            "可直接粘贴论坛里的 JSON 明文（包括 Markdown 代码块），也可以选择 .hmmark 或 .json 文件。",
            view.chinese_script,
        );
        let hint = self.t("在这里粘贴“我的标记方案”的完整明文…", view.chinese_script);
        let privacy = self.t(
            "导入会新增一个方案并在包含的地图上启用，不会覆盖同名方案或修改对方原文。",
            view.chinese_script,
        );
        let file_label = self.t("选择明文文件…", view.chinese_script);
        let paste_label = self.t("导入这段明文", view.chinese_script);
        let cancel_label = self.t("取消", view.chinese_script);
        let mut import_text = None;
        let mut choose_file = false;
        let mut cancel = false;
        let dialog_width = 560.0_f32.min((viewport_rect.width() - 32.0).max(420.0));
        let dialog_height = 370.0_f32.min((viewport_rect.height() - 32.0).max(280.0));
        let dialog_rect =
            egui::Rect::from_center_size(viewport_rect.center(), vec2(dialog_width, dialog_height));
        let inner_rect = dialog_rect.shrink(12.0);
        let mut layout_result = None;
        egui::Area::new(Id::new("annotation-marker-import-fixed"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog_rect.min)
            .default_size(dialog_rect.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    dialog_rect.translate(vec2(0.0, 2.0)),
                    8.0,
                    Color32::from_black_alpha(45),
                );
                ui.painter().rect(
                    dialog_rect,
                    8.0,
                    theme.panel,
                    Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                let layout = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog_rect);
                        let text_width = inner_rect.width();
                        let title_rect = paint_text_block(
                            ui,
                            &title,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(4.0);
                        let explanation_rect = paint_text_block(
                            ui,
                            &explanation,
                            egui::FontId::proportional(14.0),
                            secondary_color(theme),
                            text_width,
                        );
                        ui.add_space(6.0);
                        let dialog = self
                            .scheme_import
                            .as_mut()
                            .expect("marker import dialog remains open while rendering");
                        let error_reserve = if dialog.error.is_some() { 22.0 } else { 0.0 };
                        let input_height =
                            (ui.available_height() - 84.0 - error_reserve).clamp(110.0, 190.0);
                        let desired_rows = (input_height / 18.0).ceil().max(4.0) as usize;
                        let input = egui::ScrollArea::vertical()
                            .id_salt("marker-import-text-scroll")
                            .min_scrolled_height(input_height)
                            .max_height(input_height)
                            .max_width(text_width)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut dialog.text)
                                        .code_editor()
                                        .hint_text(hint)
                                        .desired_rows(desired_rows)
                                        .desired_width((text_width - 16.0).max(240.0)),
                                );
                            });
                        if let Some(error) = &dialog.error {
                            ui.add_space(2.0);
                            ui.label(RichText::new(error).color(theme.route_unknown));
                        }
                        let footer = ui.allocate_ui_with_layout(
                            vec2(text_width, 28.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(cancel_label).clicked() {
                                    cancel = true;
                                }
                                if ui.button(file_label).clicked() {
                                    choose_file = true;
                                }
                                let can_import = !dialog.text.trim().is_empty();
                                if ui
                                    .add_enabled(can_import, egui::Button::new(paste_label))
                                    .clicked()
                                {
                                    import_text = Some(dialog.text.clone());
                                }
                            },
                        );
                        ui.add_space(6.0);
                        let privacy_rect = ui
                            .label(
                                RichText::new(privacy)
                                    .size(13.0)
                                    .color(secondary_color(theme)),
                            )
                            .rect;
                        (
                            ui.min_rect(),
                            title_rect,
                            explanation_rect,
                            input.inner_rect,
                            footer.response.rect,
                            privacy_rect,
                        )
                    },
                );
                let (content, title, explanation, input, footer, privacy) = layout.inner;
                layout_result = Some(MarkerImportLayout {
                    dialog: dialog_rect,
                    content,
                    title,
                    explanation,
                    input,
                    footer,
                    privacy,
                });
            });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if let Some(text) = import_text {
            match cg_guide::MarkerPackage::parse(&text) {
                Ok(_) => {
                    self.request_switch(
                        view,
                        LibrarySwitch::Action(UiAction::ImportMarkerSchemeText(text)),
                        actions,
                    );
                    self.scheme_import = None;
                }
                Err(error) => {
                    let message = self.t(error, view.chinese_script);
                    if let Some(dialog) = self.scheme_import.as_mut() {
                        dialog.error = Some(message);
                    }
                }
            }
        } else if choose_file {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(self.t("选择标记方案明文", view.chinese_script))
                .add_filter(
                    self.t("标记方案明文", view.chinese_script),
                    &[MARKER_PACKAGE_EXTENSION, "json"],
                )
                .pick_file()
            {
                self.request_switch(
                    view,
                    LibrarySwitch::Action(UiAction::ImportMarkerScheme(path.display().to_string())),
                    actions,
                );
                self.scheme_import = None;
            }
        } else if cancel {
            self.scheme_import = None;
        }
        layout_result
    }

    fn show_plain_marker_export_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        viewport_rect: egui::Rect,
    ) -> Option<MarkerExportLayout> {
        let dialog_snapshot = self.scheme_export.as_ref()?;
        let Some(scheme) = view
            .library
            .annotation_schemes
            .iter()
            .find(|scheme| scheme.id == dialog_snapshot.scheme_id)
        else {
            self.scheme_export = None;
            return None;
        };
        let Some(plaintext) = view
            .library
            .marker_export_plaintext
            .as_ref()
            .filter(|plaintext| plaintext.scheme_id == scheme.id)
        else {
            self.scheme_export = None;
            return None;
        };
        let total_count = scheme.total_count;
        let map_count = scheme.current_map_count;
        let total_routes = scheme.total_routes;
        let map_routes = scheme.current_map_routes;
        let has_current_map = plaintext.current_text.is_some() && (map_count > 0 || map_routes > 0);
        let title = self.t("分享标记方案（明文）", view.chinese_script);
        let explanation = self.t(
            "这是可直接阅读和搜索的 UTF-8 JSON 明文。复制到论坛代码块即可分享；保存文件不会打包地形或其他方案。",
            view.chinese_script,
        );
        let scheme_heading = format!(
            "{}：{}",
            self.t("方案名称", view.chinese_script),
            scheme.name
        );
        let scope_heading = self.t("分享范围", view.chinese_script);
        let all_scope = format!(
            "{}（{}）",
            self.t("方案内全部地图", view.chinese_script),
            self.t(
                &format!("{} 个标记、{} 条路线", total_count, total_routes),
                view.chinese_script,
            )
        );
        let current_scope = format!(
            "{}（{}）",
            self.t("仅当前地图", view.chinese_script),
            self.t(
                &format!("{} 个标记、{} 条路线", map_count, map_routes),
                view.chinese_script,
            )
        );
        let privacy = self.t(
            "只包含标记、路线、坐标、名称和备注。所有内容都保留为明文，请自行检查是否适合公开。",
            view.chinese_script,
        );
        let cancel_label = self.t("取消", view.chinese_script);
        let export_label = self.t("保存为明文文件…", view.chinese_script);
        let copy_label = self.t("复制明文", view.chinese_script);
        let copied_label = self.t(
            "已复制。可在论坛代码块中直接粘贴分享。",
            view.chinese_script,
        );
        let unavailable_hint = self.t("当前方案在这张地图没有标记或路线", view.chinese_script);
        let (dialog_width, dialog_height) =
            marker_export_dialog_geometry(viewport_rect.width(), viewport_rect.height());
        let dialog_rect =
            egui::Rect::from_center_size(viewport_rect.center(), vec2(dialog_width, dialog_height));
        let preview_heading = self.t("明文预览（可直接复制）", view.chinese_script);
        let mut export_request = None;
        let mut cancel = false;
        let mut layout_result = None;
        egui::Area::new(Id::new("annotation-marker-export-fixed"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog_rect.min)
            .default_size(vec2(dialog_width, dialog_height))
            .constrain(false)
            .show(ctx, |ui| {
                // Do not use `Window` or `Frame::show` for this overlay. Both auto-size
                // to the Ui's full max rect in an auto-sized Area, which was the source
                // of the huge blank region and off-screen bottom edge. Paint an exact
                // rect and render into a clipped child Ui with the same inner bounds.
                ui.painter().rect(
                    dialog_rect,
                    7.0,
                    theme.panel,
                    Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                let inner_rect = dialog_rect.shrink(12.0);
                let content = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog_rect);
                        let text_width = inner_rect.width();
                        let title_rect = paint_text_block(
                            ui,
                            &title,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(6.0);
                        let dialog = self
                            .scheme_export
                            .as_mut()
                            .expect("export dialog snapshot exists");
                        if dialog.current_map_only && !has_current_map {
                            dialog.current_map_only = false;
                        }
                        let explanation_rect = paint_text_block(
                            ui,
                            &explanation,
                            egui::FontId::proportional(14.0),
                            secondary_color(theme),
                            text_width,
                        );
                        ui.add_space(5.0);
                        paint_text_block(
                            ui,
                            &scheme_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(3.0);
                        paint_text_block(
                            ui,
                            &scope_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .radio_value(&mut dialog.current_map_only, false, all_scope)
                                .changed()
                            {
                                dialog.copied = false;
                            }
                            ui.add_enabled_ui(has_current_map, |ui| {
                                if ui
                                    .radio_value(&mut dialog.current_map_only, true, current_scope)
                                    .on_disabled_hover_text(&unavailable_hint)
                                    .changed()
                                {
                                    dialog.copied = false;
                                }
                            });
                        });
                        ui.add_space(4.0);
                        paint_text_block(
                            ui,
                            &preview_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(3.0);
                        let selected_text = if dialog.current_map_only {
                            plaintext.current_text.as_deref()
                        } else {
                            Some(plaintext.all_text.as_str())
                        };
                        let preview = selected_text.unwrap_or("").to_owned();
                        let preview_width = (dialog_width - 58.0).max(280.0);
                        // The child Ui has an exact finite max rect. Fill the space between
                        // header and the pinned action/privacy footer so no bottom void remains.
                        let preview_height = (ui.available_height() - 80.0).clamp(96.0, 320.0);
                        egui::Frame::new()
                            .fill(theme.surface)
                            .stroke(Stroke::new(1.0, theme.muted))
                            .corner_radius(5.0)
                            .inner_margin(7.0)
                            .show(ui, |ui| {
                                ui.set_min_width(preview_width);
                                egui::ScrollArea::both()
                                    .id_salt("marker-plaintext-preview")
                                    .min_scrolled_height(preview_height)
                                    .max_height(preview_height)
                                    .max_width(preview_width)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&preview).monospace().size(12.5),
                                            )
                                            .wrap_mode(egui::TextWrapMode::Extend)
                                            .selectable(true),
                                        );
                                    });
                            });
                        ui.add_space(5.0);
                        if dialog.copied {
                            ui.label(RichText::new(&copied_label).color(theme.accent));
                        }
                        ui.allocate_ui_with_layout(
                            vec2(ui.available_width(), 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(cancel_label).clicked() {
                                    cancel = true;
                                }
                                if ui
                                    .add_enabled(
                                        selected_text.is_some(),
                                        egui::Button::new(export_label),
                                    )
                                    .clicked()
                                {
                                    export_request = Some((
                                        dialog.scheme_id.clone(),
                                        scheme.name.clone(),
                                        dialog.current_map_only,
                                    ));
                                }
                                if ui
                                    .add_enabled(
                                        selected_text.is_some(),
                                        egui::Button::new(copy_label),
                                    )
                                    .clicked()
                                {
                                    if let Some(text) = selected_text {
                                        ui.ctx().copy_text(text.to_owned());
                                        dialog.copied = true;
                                    }
                                }
                            },
                        );
                        let privacy_rect = paint_text_block(
                            ui,
                            &privacy,
                            egui::FontId::proportional(13.0),
                            secondary_color(theme),
                            inner_rect.width(),
                        );
                        (ui.min_rect(), title_rect, explanation_rect, privacy_rect)
                    },
                );
                let (content, title, explanation, privacy) = content.inner;
                layout_result = Some(MarkerExportLayout {
                    dialog: dialog_rect,
                    content,
                    title,
                    explanation,
                    privacy,
                });
            });
        if ctx.input(|input| input.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if let Some((scheme_id, package_name, current_map_only)) = export_request {
            let mut file_dialog = rfd::FileDialog::new()
                .set_title(title)
                .add_filter(
                    self.t("黑魔丸标记方案明文", view.chinese_script),
                    &[MARKER_PACKAGE_EXTENSION, "json"],
                )
                .set_file_name(marker_file_name(&package_name));
            if let Some(directory) = default_export_directory() {
                file_dialog = file_dialog.set_directory(directory);
            }
            if let Some(path) = file_dialog.save_file() {
                let path = path.with_extension(MARKER_PACKAGE_EXTENSION);
                actions.push(UiAction::ExportMarkerScheme {
                    path: path.display().to_string(),
                    scheme_id,
                    current_map_only,
                    package_name,
                });
                self.scheme_export = None;
            }
        } else if cancel {
            self.scheme_export = None;
        }
        layout_result
    }
}

fn default_export_directory() -> Option<std::path::PathBuf> {
    let profile = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let documents = profile.join("Documents");
    if documents.is_dir() {
        Some(documents)
    } else {
        std::env::current_dir().ok()
    }
}

fn default_export_name() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!("heimowan-maps-{seconds}.{MAP_PACKAGE_EXTENSION}")
}

fn marker_file_name(package_name: &str) -> String {
    let stem: String = package_name
        .trim()
        .chars()
        .map(|character| {
            if matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            ) || character.is_control()
            {
                '_'
            } else {
                character
            }
        })
        .take(64)
        .collect();
    let stem = stem.trim_matches([' ', '.']);
    let stem = if stem.is_empty() {
        "marker-scheme"
    } else {
        stem
    };
    format!("{stem}.{MARKER_PACKAGE_EXTENSION}")
}

fn truncate_for_shelf(text: &str, max_chars: usize) -> String {
    let mut characters = text.chars();
    let shortened: String = characters.by_ref().take(max_chars).collect();
    if characters.next().is_some() {
        format!("{shortened}…")
    } else {
        shortened
    }
}

fn pending_library_reveal(
    handled_request: &mut Option<u64>,
    requested: u64,
) -> Option<[egui::ViewportCommand; 3]> {
    if *handled_request == Some(requested) {
        return None;
    }
    *handled_request = Some(requested);
    Some([
        egui::ViewportCommand::Visible(true),
        egui::ViewportCommand::Minimized(false),
        egui::ViewportCommand::Focus,
    ])
}

fn scheme_expand_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    expanded: bool,
    id: Id,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    let progress = ui.ctx().animate_bool_with_time_and_easing(
        id,
        expanded,
        0.16,
        egui::emath::easing::cubic_out,
    );
    let background = if response.is_pointer_button_down_on() {
        theme.accent.gamma_multiply(0.24)
    } else if response.hovered() {
        theme.accent.gamma_multiply(0.16)
    } else if expanded {
        theme.accent.gamma_multiply(0.10)
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, background);

    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            7.0,
            Stroke::new(1.0, theme.accent.gamma_multiply(0.8)),
            egui::StrokeKind::Inside,
        );
    }

    let icon_color = if response.hovered() || response.is_pointer_button_down_on() || expanded {
        theme.accent
    } else {
        theme.muted
    };
    let [start, tip, end] = expand_chevron_points(rect.center(), progress);
    let stroke_width = 2.0;
    let stroke = Stroke::new(stroke_width, icon_color);
    painter.line_segment([start, tip], stroke);
    painter.line_segment([tip, end], stroke);
    for point in [start, tip, end] {
        painter.circle_filled(point, stroke_width / 2.0, icon_color);
    }
    response
}

fn expand_chevron_points(center: Pos2, progress: f32) -> [Pos2; 3] {
    let angle = progress.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    let (sin, cos) = angle.sin_cos();
    [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)].map(|offset| {
        center
            + vec2(
                offset.x * cos - offset.y * sin,
                offset.x * sin + offset.y * cos,
            )
    })
}

pub(crate) fn paint_text_block(
    ui: &mut egui::Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    wrap_width: f32,
) -> egui::Rect {
    let galley = ui
        .painter()
        .layout(text.to_owned(), font, color, wrap_width.max(1.0));
    let position = ui.cursor().min;
    let rect = egui::Rect::from_min_size(position, galley.size());
    ui.allocate_rect(rect, Sense::hover());
    ui.painter().galley(position, galley, color);
    rect
}

fn marker_export_dialog_geometry(viewport_width: f32, viewport_height: f32) -> (f32, f32) {
    let width = (viewport_width - 48.0).clamp(480.0, 620.0);
    let height = (viewport_height - 48.0).clamp(420.0, 560.0);
    (width, height)
}

fn library_sidebar(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    ui.visuals_mut().collapsing_header_frame = true;
    ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
    ui.spacing_mut().icon_width = 16.0;
    ui.spacing_mut().button_padding = vec2(8.0, 6.0);
    egui::ScrollArea::vertical()
        .id_salt("library-sidebar")
        .auto_shrink([false, false])
        .show(ui, contents);
}

fn library_section(
    ui: &mut egui::Ui,
    theme: &Theme,
    id: &'static str,
    title: String,
    reveal: bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    // Titles change with the result count and language. Keep the collapse ID independent.
    let response = ui
        .scope(|ui| {
            let normal = ui.visuals().widgets.inactive;
            let header = &mut ui.visuals_mut().widgets.inactive;
            header.weak_bg_fill = theme
                .accent
                .gamma_multiply(if theme.dark { 0.16 } else { 0.10 });
            header.bg_stroke = Stroke::NONE;
            header.fg_stroke.color = theme.accent;
            header.corner_radius = egui::CornerRadius::same(5);
            ui.spacing_mut().indent = 24.0;
            egui::CollapsingHeader::new(RichText::new(title).strong().size(16.0).color(theme.text))
                .id_salt(id)
                .default_open(true)
                .open(reveal.then_some(true))
                .show_unindented(ui, |ui| {
                    ui.visuals_mut().widgets.inactive = normal;
                    body(ui);
                })
        })
        .inner;
    let header = response.header_response;
    let opening = response.openness < 1.0
        && response.openness > 0.0
        && egui::collapsing_header::CollapsingState::load(ui.ctx(), header.id)
            .is_some_and(|state| state.is_open());
    if reveal || opening {
        // The nested list scrolls to the row. Also expose the section in the outer sidebar.
        let rect = response
            .body_response
            .map_or(header.rect, |body| header.rect.union(body.rect));
        ui.scroll_to_rect(rect, None);
    }
    header.on_hover_cursor(egui::CursorIcon::PointingHand);
}

fn scheme_shelf_height(
    top_level_schemes: usize,
    expanded_maps: Option<usize>,
    available_height: f32,
) -> f32 {
    let mut required = 16.0 + top_level_schemes as f32 * 31.0;
    if let Some(map_count) = expanded_maps {
        required += 34.0; // package action line
        required += if map_count == 0 {
            34.0
        } else {
            map_count as f32 * 29.0
        };
    }
    required.min((available_height - 205.0).max(150.0))
}

pub(crate) fn annotation_kind_label(kind: AnnotationKind, script: ChineseScript) -> String {
    ui_text(
        match kind {
            AnnotationKind::Npc => "NPC 标注",
            AnnotationKind::Gathering => "采集标注",
            AnnotationKind::LevelOneMonster => "怪物 / 战斗",
            AnnotationKind::SpecialEvent => "特殊事件",
            AnnotationKind::Location => "地点 / 入口",
        },
        script,
    )
}

pub(crate) fn annotation_color(kind: AnnotationKind) -> Color32 {
    match kind {
        AnnotationKind::Npc => Color32::from_rgb(53, 148, 210),
        AnnotationKind::Gathering => Color32::from_rgb(225, 166, 53),
        AnnotationKind::LevelOneMonster => Color32::from_rgb(220, 82, 96),
        AnnotationKind::SpecialEvent => Color32::from_rgb(157, 101, 214),
        AnnotationKind::Location => Color32::from_rgb(46, 158, 143),
    }
}

fn secondary_color(theme: &Theme) -> Color32 {
    theme
        .text
        .gamma_multiply(if theme.dark { 0.80 } else { 0.78 })
}

fn secondary_text(theme: &Theme, text: impl Into<String>) -> RichText {
    RichText::new(text).size(14.0).color(secondary_color(theme))
}

fn library_map_id<'a>(relative_path: &'a str, stable_id: &'a str) -> Option<&'a str> {
    map_file_stem_id(relative_path).or_else(|| map_file_stem_id(stable_id))
}

fn library_map_title(name: &str, map_id: Option<&str>) -> String {
    match map_id {
        Some(map_id) => format!("{name} · ID {map_id}"),
        None => name.to_owned(),
    }
}

fn annotation_list_height(available_height: f32) -> f32 {
    let preferred = (available_height * 0.40).max(170.0);
    let ceiling = (available_height - 220.0).max(160.0);
    preferred.min(ceiling)
}

fn paint_route_endpoint(painter: &egui::Painter, center: Pos2, label: &str, color: Color32) {
    painter.circle_filled(center + vec2(0.0, 1.5), 12.5, Color32::from_black_alpha(95));
    painter.circle_filled(center, 11.5, color);
    painter.circle_stroke(center, 12.5, Stroke::new(1.8, Color32::WHITE));
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(13.0),
        Color32::WHITE,
    );
}

pub(crate) fn route_style_color(style: RouteStyle, accent: [u8; 3]) -> Color32 {
    match style {
        RouteStyle::Recommended => Color32::from_rgb(accent[0], accent[1], accent[2]),
        RouteStyle::Alternative => Color32::from_rgb(224, 153, 42),
        RouteStyle::Danger => Color32::from_rgb(220, 70, 76),
    }
}

pub(crate) fn paint_saved_route(
    painter: &egui::Painter,
    points: &[Pos2],
    color: Color32,
    directed: bool,
    dashed: bool,
    selected: bool,
) {
    if points.is_empty() {
        return;
    }
    let width = if selected { 5.0 } else { 3.5 };
    if points.len() >= 2 {
        painter.add(Shape::line(
            points.to_vec(),
            Stroke::new(width + 2.0, Color32::from_black_alpha(115)),
        ));
        if dashed {
            for shape in Shape::dashed_line(points, Stroke::new(width, color), 10.0, 6.0) {
                painter.add(shape);
            }
        } else {
            painter.add(Shape::line(points.to_vec(), Stroke::new(width, color)));
        }
        if directed {
            for segment in points.windows(2) {
                let vector = segment[1] - segment[0];
                if vector.length_sq() < 196.0 {
                    continue;
                }
                let direction = vector.normalized();
                let perpendicular = vec2(-direction.y, direction.x);
                let tip = segment[0] + vector * 0.56;
                painter.add(Shape::convex_polygon(
                    vec![
                        tip + direction * 7.0,
                        tip - direction * 5.0 + perpendicular * 5.0,
                        tip - direction * 5.0 - perpendicular * 5.0,
                    ],
                    color,
                    Stroke::new(1.0, Color32::WHITE),
                ));
            }
        }
    }
    for point in points {
        let radius = if selected { 5.0 } else { 4.0 };
        painter.circle_filled(*point, radius + 1.5, Color32::from_black_alpha(115));
        painter.circle_filled(*point, radius, color);
        painter.circle_stroke(*point, radius, Stroke::new(1.2, Color32::WHITE));
    }
}

const ROUTE_FLOW_SPACING: f32 = 76.0;
const ROUTE_FLOW_SPEED: f32 = 58.0;

fn route_flow_dot_distances(total_length: f32, directed: bool, elapsed: f32) -> Vec<f32> {
    if !total_length.is_finite() || total_length <= f32::EPSILON || !elapsed.is_finite() {
        return Vec::new();
    }
    if directed {
        let spacing = total_length.clamp(24.0, ROUTE_FLOW_SPACING);
        let phase = (elapsed.max(0.0) * ROUTE_FLOW_SPEED).rem_euclid(spacing);
        let mut distances = Vec::new();
        let mut distance = phase;
        while distance <= total_length + 0.01 {
            distances.push(distance.min(total_length));
            distance += spacing;
        }
        distances
    } else {
        let cycle = total_length * 2.0;
        let phase = (elapsed.max(0.0) * ROUTE_FLOW_SPEED).rem_euclid(cycle);
        vec![if phase <= total_length {
            phase
        } else {
            cycle - phase
        }]
    }
}

fn polyline_point_at_distance(points: &[Pos2], distance: f32) -> Option<Pos2> {
    let first = *points.first()?;
    if points.len() == 1 {
        return Some(first);
    }
    let mut remaining = distance.max(0.0);
    for pair in points.windows(2) {
        let segment = pair[0].distance(pair[1]);
        if segment <= f32::EPSILON {
            continue;
        }
        if remaining <= segment {
            return Some(pair[0] + (pair[1] - pair[0]) * (remaining / segment));
        }
        remaining -= segment;
    }
    points.last().copied()
}

fn paint_route_flow(
    painter: &egui::Painter,
    points: &[Pos2],
    color: Color32,
    directed: bool,
    elapsed: f32,
) {
    if points.len() < 2 {
        return;
    }
    let total_length: f32 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    for distance in route_flow_dot_distances(total_length, directed, elapsed) {
        let Some(position) = polyline_point_at_distance(points, distance) else {
            continue;
        };
        painter.circle_filled(position, 8.0, Color32::from_black_alpha(50));
        painter.circle_filled(position, 6.5, Color32::from_white_alpha(115));
        painter.circle_filled(position, 4.0, Color32::WHITE);
        painter.circle_stroke(position, 4.5, Stroke::new(1.3, color));
    }
}

pub(crate) fn annotation_glyph(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Npc => "N",
        AnnotationKind::Gathering => "G",
        AnnotationKind::LevelOneMonster => "1",
        AnnotationKind::SpecialEvent => "!",
        AnnotationKind::Location => "L",
    }
}

pub(crate) fn hovered_saved_route(
    routes: &[MapRouteView],
    cursor: Pos2,
    to_screen: impl Fn(Cell) -> Pos2,
) -> Option<&MapRouteView> {
    const HOVER_DISTANCE: f32 = 9.0;
    let mut closest: Option<(&MapRouteView, f32)> = None;
    // Later routes are painted above earlier routes, so a tie keeps the one
    // that is visibly on top.
    for route in routes.iter().rev().filter(|route| route.visible) {
        let points: Vec<Pos2> = route.waypoints.iter().copied().map(&to_screen).collect();
        let Some(first) = points.first().copied() else {
            continue;
        };
        let distance = if points.len() == 1 {
            cursor.distance(first)
        } else {
            points
                .windows(2)
                .map(|segment| point_to_segment_distance(cursor, segment[0], segment[1]))
                .fold(f32::INFINITY, f32::min)
        };
        if distance <= HOVER_DISTANCE
            && closest.is_none_or(|(_, closest_distance)| distance < closest_distance)
        {
            closest = Some((route, distance));
        }
    }
    closest.map(|(route, _)| route)
}

pub(crate) fn saved_route_tooltip_text(route: &MapRouteView, script: ChineseScript) -> String {
    format!(
        "{} · {}\n{}：{}\n{}：{} {}\n{}：{}",
        ui_text("路线", script),
        compact_route_name(&route.name),
        ui_text("方案", script),
        route.scheme_name,
        ui_text("路径点", script),
        route.waypoints.len(),
        ui_text("个路径点", script),
        ui_text("备注", script),
        if route.note.is_empty() {
            ui_text("无", script)
        } else {
            route.note.clone()
        }
    )
}

fn point_to_segment_distance(point: Pos2, start: Pos2, end: Pos2) -> f32 {
    let segment = end - start;
    let length_squared = segment.length_sq();
    if length_squared <= f32::EPSILON {
        return point.distance(start);
    }
    let along = ((point - start).dot(segment) / length_squared).clamp(0.0, 1.0);
    point.distance(start + segment * along)
}

fn hovered_gathering_point<'a>(
    points: &'a [GatheringPointView],
    centers: &[Pos2],
    cursor: Pos2,
) -> Option<&'a GatheringPointView> {
    const HOVER_RADIUS: f32 = 16.0;
    debug_assert_eq!(points.len(), centers.len());
    let mut closest: Option<(&GatheringPointView, f32)> = None;
    // Later rows are painted above earlier rows, so equal-distance overlaps
    // resolve to the icon the player can actually see on top.
    for (point, center) in points.iter().zip(centers).rev() {
        let distance = center.distance(cursor);
        if distance <= HOVER_RADIUS
            && closest.is_none_or(|(_, closest_distance)| distance < closest_distance)
        {
            closest = Some((point, distance));
        }
    }
    closest.map(|(point, _)| point)
}

fn route_polyline_midpoint(points: &[Pos2]) -> Option<Pos2> {
    let first = *points.first()?;
    if points.len() == 1 {
        return Some(first);
    }
    let total: f32 = points
        .windows(2)
        .map(|pair| pair[0].distance(pair[1]))
        .sum();
    if total <= f32::EPSILON {
        return Some(points[points.len() / 2]);
    }
    let halfway = total * 0.5;
    let mut traveled = 0.0;
    for pair in points.windows(2) {
        let segment = pair[0].distance(pair[1]);
        if segment <= f32::EPSILON {
            continue;
        }
        if traveled + segment >= halfway {
            let t = ((halfway - traveled) / segment).clamp(0.0, 1.0);
            return Some(pair[0] + (pair[1] - pair[0]) * t);
        }
        traveled += segment;
    }
    points.last().copied()
}

fn route_action_button_rect(points: &[Pos2], canvas: Rect, avoid: &[Rect]) -> Option<Rect> {
    let midpoint = route_polyline_midpoint(points)?;
    let size = vec2(136.0, 30.0);
    let margin = 8.0;
    if canvas.width() < size.x + margin * 2.0 || canvas.height() < size.y + margin * 2.0 {
        return None;
    }
    let half = size * 0.5;
    let min_x = canvas.left() + margin + half.x;
    let max_x = canvas.right() - margin - half.x;
    let min_y = canvas.top() + margin + half.y;
    let max_y = canvas.bottom() - margin - half.y;
    let desired = midpoint + vec2(0.0, -28.0);
    let center = pos2(desired.x.clamp(min_x, max_x), desired.y.clamp(min_y, max_y));
    let mut rect = Rect::from_center_size(center, size);
    let overlapping: Vec<Rect> = avoid
        .iter()
        .copied()
        .filter(|obstacle| {
            rect.left() < obstacle.right()
                && rect.right() > obstacle.left()
                && rect.top() < obstacle.bottom()
                && rect.bottom() > obstacle.top()
        })
        .collect();
    if !overlapping.is_empty() {
        let below = overlapping
            .iter()
            .map(|obstacle| obstacle.bottom() + 8.0 + half.y)
            .fold(min_y, f32::max);
        if below <= max_y {
            rect = Rect::from_center_size(pos2(rect.center().x, below), size);
        } else {
            let above = overlapping
                .iter()
                .map(|obstacle| obstacle.top() - 8.0 - half.y)
                .fold(max_y, f32::min);
            if above >= min_y {
                rect = Rect::from_center_size(pos2(rect.center().x, above), size);
            }
        }
    }
    Some(rect)
}

fn navigation_overlay_layout(canvas: Rect, active: bool) -> NavigationOverlayLayout {
    let margin = 12.0;
    let action_size = vec2(132.0, 36.0);
    let action = Rect::from_min_size(canvas.left_top() + vec2(margin, margin), action_size);
    if !active {
        return NavigationOverlayLayout {
            action,
            status: None,
        };
    }
    let gap = 8.0;
    let (status_pos, status_width) = if canvas.width() >= 520.0 {
        (
            pos2(action.right() + gap, action.top()),
            (canvas.right() - margin - action.right() - gap).min(380.0),
        )
    } else {
        (
            pos2(action.left(), action.bottom() + gap),
            (canvas.width() - margin * 2.0).min(360.0),
        )
    };
    NavigationOverlayLayout {
        action,
        status: Some(Rect::from_min_size(
            status_pos,
            vec2(status_width, action_size.y),
        )),
    }
}

fn simplify_navigation_route(path: &[Cell]) -> Vec<Cell> {
    if path.len() <= 2 {
        return path.to_vec();
    }
    let direction = |from: Cell, to: Cell| {
        (
            (to.east - from.east).signum(),
            (to.south - from.south).signum(),
        )
    };
    let mut simplified = vec![path[0]];
    for index in 1..path.len() - 1 {
        if direction(path[index - 1], path[index]) != direction(path[index], path[index + 1]) {
            simplified.push(path[index]);
        }
    }
    simplified.push(*path.last().expect("path has at least two cells"));
    simplified
}

fn compact_route_name(name: &str) -> Cow<'_, str> {
    for (start_label, end_label) in [("起点", "终点"), ("起點", "終點")] {
        let prefix = format!("{start_label}(");
        let separator = format!(") → {end_label}(");
        let Some(rest) = name.strip_prefix(&prefix) else {
            continue;
        };
        let Some((start, end)) = rest.split_once(&separator) else {
            continue;
        };
        let Some(end) = end.strip_suffix(')') else {
            continue;
        };
        if coordinate_pair(start) && coordinate_pair(end) {
            return Cow::Owned(format!("{start}→{end}"));
        }
    }
    Cow::Borrowed(name)
}

fn coordinate_pair(value: &str) -> bool {
    value
        .split_once(',')
        .is_some_and(|(east, south)| east.parse::<i32>().is_ok() && south.parse::<i32>().is_ok())
}

fn prepare_navigation_route_marker(
    route: &LibraryRoute,
    script: ChineseScript,
) -> Option<PreparedNavigationRoute> {
    if route.approximate || route.path.len() < 2 {
        return None;
    }
    let start = *route.path.first()?;
    let end = *route.path.last()?;
    let name = format!("{},{}→{},{}", start.east, start.south, end.east, end.south);
    let (style, note) = if route.uses_unknown {
        (
            RouteStyle::Alternative,
            ui_text(
                "由地图库离线导航生成；路线经过未知区域，请以游戏内实际通行情况为准。",
                script,
            ),
        )
    } else {
        (RouteStyle::Recommended, String::new())
    };
    Some(PreparedNavigationRoute {
        name,
        note,
        waypoints: simplify_navigation_route(&route.path),
        direction: RouteDirection::Forward,
        style,
    })
}

fn hovered_teleport_index(centers: &[Pos2], cursor: Pos2) -> Option<(usize, f32)> {
    let mut closest = None;
    // Teleports are painted in order, so later entries cover earlier entries.
    for (index, center) in centers.iter().enumerate().rev() {
        let distance = center.distance(cursor);
        if distance <= TELEPORT_HOVER_RADIUS
            && closest.is_none_or(|(_, closest_distance)| distance < closest_distance)
        {
            closest = Some((index, distance));
        }
    }
    closest
}

fn exit_index_for_teleport(exits: &[MapExitView], teleport: &TeleportGroup) -> Option<usize> {
    let anchor_matches: Vec<usize> = exits
        .iter()
        .enumerate()
        .filter_map(|(index, exit)| exit.cells.contains(&teleport.anchor).then_some(index))
        .collect();
    let overlaps: Vec<usize> = exits
        .iter()
        .enumerate()
        .filter_map(|(index, exit)| {
            teleport
                .cells
                .iter()
                .any(|cell| exit.cells.contains(cell))
                .then_some(index)
        })
        .collect();
    let matches_destination = |index: &usize| {
        exits[*index]
            .target_id
            .is_some_and(|target| teleport.destination_maps.contains(&target))
    };
    anchor_matches
        .iter()
        .copied()
        .find(matches_destination)
        .or_else(|| anchor_matches.first().copied())
        .or_else(|| overlaps.iter().copied().find(matches_destination))
        .or_else(|| overlaps.first().copied())
        .or_else(|| {
            teleport.destination_maps.iter().find_map(|target| {
                exits
                    .iter()
                    .position(|exit| exit.target_id == Some(*target))
            })
        })
}

fn hovered_teleport_over_map(
    pointer: Pos2,
    teleport_centers: &[Pos2],
    annotation_centers: &[Pos2],
    gathering: &[GatheringPointView],
    gathering_centers: &[Pos2],
) -> Option<usize> {
    if annotation_centers
        .iter()
        .any(|center| center.distance(pointer) <= 18.0)
    {
        return None;
    }
    let (index, distance) = hovered_teleport_index(teleport_centers, pointer)?;
    let teleport_distance = distance / TELEPORT_HOVER_RADIUS;
    let gathering_distance = hovered_gathering_point(gathering, gathering_centers, pointer)
        .and_then(|point| {
            gathering
                .iter()
                .position(|candidate| candidate.key == point.key)
        })
        .map(|gathering_index| gathering_centers[gathering_index].distance(pointer) / 16.0);
    gathering_distance
        .is_none_or(|gathering| teleport_distance < gathering)
        .then_some(index)
}

fn teleport_activation(
    teleport: &TeleportGroup,
    exits: Option<&[MapExitView]>,
) -> Option<TeleportActivation> {
    let exits = exits?;
    let activate_exit = |exit: &MapExitView| {
        exit.target_catalog_id
            .clone()
            .map(|catalog_id| TeleportActivation::Open { catalog_id })
            .unwrap_or(TeleportActivation::NeedsChoice)
    };
    let matched: Vec<&MapExitView> = exits
        .iter()
        .filter(|exit| teleport.cells.iter().any(|cell| exit.cells.contains(cell)))
        .collect();
    if matched.is_empty() {
        return match teleport.destination_maps.as_slice() {
            [target] => Some(TeleportActivation::Open {
                catalog_id: format!("bluecg:map/0/{target}.dat"),
            }),
            _ if teleport.name.is_some() => Some(TeleportActivation::NeedsChoice),
            _ => None,
        };
    }
    let anchor_matches: Vec<&MapExitView> = matched
        .iter()
        .copied()
        .filter(|exit| exit.cells.contains(&teleport.anchor))
        .collect();
    if let [exit] = anchor_matches.as_slice() {
        return Some(activate_exit(exit));
    }
    if let [target] = teleport.destination_maps.as_slice() {
        if let Some(exit) = matched
            .iter()
            .copied()
            .find(|exit| exit.target_id == Some(*target))
        {
            return Some(activate_exit(exit));
        }
    }
    if let [exit] = matched.as_slice() {
        return Some(activate_exit(exit));
    }
    Some(TeleportActivation::NeedsChoice)
}

pub(crate) fn teleport_tooltip_text(teleport: &TeleportGroup, script: ChineseScript) -> String {
    let name = teleport
        .name
        .as_deref()
        .map(|name| ui_text(name, script))
        .unwrap_or_else(|| ui_text("传送点", script));
    format!(
        "{name} · {} {}, {} {}",
        ui_text("东", script),
        teleport.anchor.east,
        ui_text("南", script),
        teleport.anchor.south
    )
}

pub(crate) fn gathering_tooltip_text(point: &GatheringPointView, script: ChineseScript) -> String {
    let mut lines = vec![
        format!(
            "{} · {} Lv.{}",
            ui_text("采集物", script),
            point.name,
            point.level
        ),
        format!(
            "{} {}, {} {}",
            ui_text("东", script),
            point.cell.east,
            ui_text("南", script),
            point.cell.south
        ),
    ];
    if point.precision == CoordinatePrecision::Nearby {
        lines.push(format!(
            "{}：{}",
            ui_text("位置精度", script),
            ui_text("附近参照，仅供查阅，不可导航", script)
        ));
    } else if point.precision == CoordinatePrecision::Area {
        lines.push(format!(
            "{}：{}",
            ui_text("位置精度", script),
            ui_text("范围中心仅供查阅，不可直接导航", script)
        ));
    }
    if !point.place.is_empty() {
        lines.push(format!("{}：{}", ui_text("位置", script), point.place));
    }
    lines.push(format!(
        "{}：{}",
        ui_text("备注", script),
        if point.note.is_empty() {
            ui_text("无", script)
        } else {
            point.note.clone()
        }
    ));
    lines.join("\n")
}

pub(crate) struct MarkerScreenCenters {
    pub gathering: Vec<Pos2>,
    pub annotations: Vec<Pos2>,
}

const OVERLAP_MARKER_PITCH: f32 = 28.0;

fn compact_marker_offset(count: usize, index: usize) -> egui::Vec2 {
    if count <= 1 {
        return egui::Vec2::ZERO;
    }
    let columns = (count as f32).sqrt().ceil() as usize;
    let rows = count.div_ceil(columns);
    let row = index / columns;
    let column = index % columns;
    let columns_in_row = if row + 1 == rows {
        count - row * columns
    } else {
        columns
    };
    let x =
        (column as f32 - (columns_in_row.saturating_sub(1)) as f32 * 0.5) * OVERLAP_MARKER_PITCH;
    let y = (row as f32 - (rows.saturating_sub(1)) as f32 * 0.5) * OVERLAP_MARKER_PITCH;
    vec2(x, y)
}

/// Arranges gathering points and user annotations from the same cell as one
/// compact, centered cluster. The same centers drive painting and hit testing.
pub(crate) fn overlapping_marker_centers(
    gatherings: &[GatheringPointView],
    annotations: &[AnnotationView],
    to_screen: impl Fn(Cell) -> Pos2,
) -> MarkerScreenCenters {
    let mut counts = BTreeMap::<Cell, usize>::new();
    for point in gatherings {
        *counts.entry(point.cell).or_default() += 1;
    }
    for annotation in annotations {
        *counts.entry(annotation.cell).or_default() += 1;
    }
    let mut next_slot = BTreeMap::<Cell, usize>::new();
    let mut position = |cell: Cell| {
        let slot = next_slot.entry(cell).or_default();
        let offset = compact_marker_offset(counts[&cell], *slot);
        *slot += 1;
        to_screen(cell) + offset
    };
    let gathering_centers = gatherings
        .iter()
        .map(|point| position(point.cell))
        .collect();
    let annotation_centers = annotations
        .iter()
        .map(|annotation| position(annotation.cell))
        .collect();
    MarkerScreenCenters {
        gathering: gathering_centers,
        annotations: annotation_centers,
    }
}

pub(crate) fn paint_annotation_marker(
    painter: &egui::Painter,
    center: Pos2,
    annotation: &AnnotationView,
    selected: bool,
) {
    let color = annotation_color(annotation.kind);
    let rect = egui::Rect::from_center_size(center, vec2(24.0, 24.0));
    painter.rect_filled(
        rect.translate(vec2(0.0, 1.5)),
        8.0,
        Color32::from_black_alpha(90),
    );
    painter.rect_filled(rect, 8.0, color);
    painter.rect_stroke(
        rect,
        8.0,
        Stroke::new(
            if selected { 2.5 } else { 1.3 },
            if selected {
                Color32::from_rgb(255, 230, 92)
            } else {
                Color32::WHITE
            },
        ),
        egui::StrokeKind::Inside,
    );
    painter.text(
        center,
        egui::Align2::CENTER_CENTER,
        annotation_glyph(annotation.kind),
        egui::FontId::proportional(14.0),
        Color32::WHITE,
    );
    // The square color means marker type; the corner dot identifies its scheme layer.
    // This stays visible even when two schemes use the same kind at the same cell.
    let scheme_color = Color32::from_rgb(
        annotation.scheme_color[0],
        annotation.scheme_color[1],
        annotation.scheme_color[2],
    );
    let dot = center + vec2(9.5, -9.5);
    painter.circle_filled(dot, 4.6, scheme_color);
    painter.circle_stroke(dot, 4.6, Stroke::new(1.2, Color32::WHITE));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn default_package_name_uses_our_compressed_extension() {
        let name = default_export_name();
        assert!(name.ends_with(".hmmap"));
        assert_eq!(
            std::path::Path::new(&name)
                .extension()
                .and_then(|value| value.to_str()),
            Some(MAP_PACKAGE_EXTENSION)
        );
    }

    #[test]
    fn library_titles_use_the_short_game_map_id() {
        let map_id = library_map_id(r"map\0\1170.dat", "bluecg:map/0/1170.dat");
        assert_eq!(map_id, Some("1170"));
        assert_eq!(library_map_title("测试地图", map_id), "测试地图 · ID 1170");
        assert_eq!(
            library_map_id("", "learned:map\\1\\2\\1170.dat"),
            Some("1170")
        );
        assert_eq!(library_map_title("无编号地图", None), "无编号地图");
    }

    #[test]
    fn marker_export_uses_a_safe_share_extension() {
        assert_eq!(
            marker_file_name(r" 每晚活动: A/B?  "),
            "每晚活动_ A_B_.hmmark"
        );
        assert_eq!(marker_file_name(" ... "), "marker-scheme.hmmark");
    }

    #[test]
    fn expanded_scheme_shelf_allocates_room_for_every_child_map() {
        let collapsed = scheme_shelf_height(1, None, 650.0);
        let expanded = scheme_shelf_height(1, Some(4), 650.0);
        assert_eq!(collapsed, 47.0);
        assert_eq!(expanded, 197.0);
        assert!(expanded > collapsed + 100.0);
        // Very short windows still leave space for map search instead of hiding the list.
        assert_eq!(scheme_shelf_height(1, Some(20), 300.0), 150.0);
    }

    #[test]
    fn scheme_chevron_rotates_clockwise_from_collapsed_to_expanded() {
        let center = pos2(40.0, 30.0);
        assert_eq!(
            expand_chevron_points(center, 0.0),
            [pos2(38.0, 26.0), pos2(42.0, 30.0), pos2(38.0, 34.0)]
        );

        let expanded = expand_chevron_points(center, 1.0);
        let expected = [pos2(44.0, 28.0), pos2(40.0, 32.0), pos2(36.0, 28.0)];
        for (actual, expected) in expanded.into_iter().zip(expected) {
            assert!((actual.x - expected.x).abs() < 0.001);
            assert!((actual.y - expected.y).abs() < 0.001);
        }
    }

    #[test]
    fn library_reveal_restores_focus_once_per_open_request() {
        let mut handled = None;
        assert_eq!(
            pending_library_reveal(&mut handled, 1),
            Some([
                egui::ViewportCommand::Visible(true),
                egui::ViewportCommand::Minimized(false),
                egui::ViewportCommand::Focus,
            ])
        );
        assert_eq!(pending_library_reveal(&mut handled, 1), None);

        // A second click on the main window creates a new request even if the ID
        // currently has no viewport, so the existing minimized window is restored.
        assert_eq!(
            pending_library_reveal(&mut handled, 2),
            Some([
                egui::ViewportCommand::Visible(true),
                egui::ViewportCommand::Minimized(false),
                egui::ViewportCommand::Focus,
            ])
        );
    }

    #[test]
    fn marker_export_dialog_stays_inside_every_supported_library_size() {
        for (viewport_width, viewport_height) in [(840.0, 540.0), (1180.0, 760.0)] {
            let (width, height) = marker_export_dialog_geometry(viewport_width, viewport_height);
            assert!(width <= viewport_width - 48.0);
            assert!(height <= viewport_height - 48.0);
        }
        assert_eq!(marker_export_dialog_geometry(1180.0, 760.0), (620.0, 560.0));
        assert_eq!(marker_export_dialog_geometry(840.0, 540.0), (620.0, 492.0));
    }

    #[test]
    fn long_marker_plaintext_cannot_grow_the_dialog_beyond_the_library_viewport() {
        use crate::view_model::{AnnotationSchemeView, MarkerExportPlaintext};
        use cg_guide::AnnotationSchemeOrigin;

        let context = egui::Context::default();
        let viewport = egui::Rect::from_min_size(Pos2::ZERO, vec2(840.0, 540.0));
        let mut view = ViewModel::default();
        view.library.annotation_schemes = vec![AnnotationSchemeView {
            id: "scheme:test".into(),
            name: "测试方案".into(),
            origin: AnnotationSchemeOrigin::Local,
            active: true,
            total_count: 2_500,
            total_routes: 0,
            map_count: 12,
            current_map_count: 2_500,
            current_map_routes: 0,
            maps: Vec::new(),
            color: [40, 120, 180],
        }];
        let long_plaintext = format!("{{\n{}\n}}", "\"很长的明文行\"\n".repeat(400));
        view.library.marker_export_plaintext = Some(MarkerExportPlaintext {
            scheme_id: "scheme:test".into(),
            all_text: long_plaintext.clone(),
            current_text: Some(long_plaintext),
        });
        let mut state = MapLibraryUi {
            scheme_export: Some(MarkerExportDialog {
                scheme_id: "scheme:test".into(),
                current_map_only: false,
                copied: false,
            }),
            ..MapLibraryUi::default()
        };
        let theme = Theme::for_dark_mode(false);
        let mut dialog_rect = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                viewports: [(
                    ViewportId::ROOT,
                    egui::ViewportInfo {
                        inner_rect: Some(viewport),
                        outer_rect: Some(viewport),
                        native_pixels_per_point: Some(1.0),
                        focused: Some(true),
                        ..Default::default()
                    },
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            };
            let _ = context.run_ui(input, |root_ui| {
                let ctx = root_ui.ctx().clone();
                dialog_rect = state.show_plain_marker_export_dialog(
                    &ctx,
                    &view,
                    &theme,
                    &mut Vec::new(),
                    root_ui.max_rect(),
                );
            });
        }
        let layout = dialog_rect.expect("export dialog must be visible");
        let rect = layout.dialog;
        let content = layout.content;
        assert_eq!(rect.width(), 620.0, "{rect:?}");
        assert_eq!(rect.height(), 492.0, "{rect:?}");
        assert!(rect.min.x >= -0.5 && rect.min.y >= -0.5, "{rect:?}");
        assert!(rect.max.x <= 840.5 && rect.max.y <= 540.5, "{rect:?}");
        let inner = rect.shrink(12.0);
        assert!(content.min.x >= inner.min.x - 0.5, "{content:?} {inner:?}");
        assert!(content.min.y >= inner.min.y - 0.5, "{content:?} {inner:?}");
        assert!(content.max.x <= inner.max.x + 0.5, "{content:?} {inner:?}");
        assert!(content.max.y <= inner.max.y + 0.5, "{content:?} {inner:?}");
        assert!(layout.title.max.y <= layout.explanation.min.y, "{layout:?}");
        assert!(
            layout.explanation.max.y <= layout.privacy.min.y,
            "{layout:?}"
        );
        assert!(inner.max.y - layout.privacy.max.y <= 12.0, "{layout:?}");
    }

    #[test]
    fn long_annotation_note_cannot_grow_marker_dialog_beyond_small_library() {
        let context = egui::Context::default();
        let viewport = egui::Rect::from_min_size(Pos2::ZERO, vec2(840.0, 540.0));
        let theme = Theme::for_dark_mode(false);
        let view = ViewModel::default();
        let mut state = MapLibraryUi {
            annotation_draft: Some(AnnotationDraft {
                id: None,
                scheme_id: "personal".into(),
                map_key: r"map\0\59500.dat".into(),
                kind: AnnotationKind::Npc,
                cell: Cell::new(12, 34),
                name: "测试标记".into(),
                note: "很长的备注\n".repeat(300),
            }),
            ..MapLibraryUi::default()
        };
        let mut layout = None;
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                viewports: [(
                    ViewportId::ROOT,
                    egui::ViewportInfo {
                        inner_rect: Some(viewport),
                        outer_rect: Some(viewport),
                        native_pixels_per_point: Some(1.0),
                        focused: Some(true),
                        ..Default::default()
                    },
                )]
                .into_iter()
                .collect(),
                ..Default::default()
            };
            let _ = context.run_ui(input, |root_ui| {
                let ctx = root_ui.ctx().clone();
                layout = state.show_annotation_dialog(
                    &ctx,
                    &view,
                    &theme,
                    &mut Vec::new(),
                    root_ui.max_rect(),
                );
            });
        }
        let layout = layout.expect("marker dialog must be visible");
        assert!(
            viewport.contains_rect(layout.dialog.expand(0.5)),
            "{layout:?}"
        );
        let inner = layout.dialog.shrink(12.0);
        assert!(
            inner.expand(0.5).contains_rect(layout.content),
            "{layout:?}"
        );
        assert!(layout.title.max.y <= layout.note.min.y, "{layout:?}");
        assert!(layout.note.max.y <= layout.footer.min.y, "{layout:?}");
        assert!(layout.footer.max.y <= inner.max.y, "{layout:?}");
        assert!(layout.privacy.max.y <= inner.max.y + 0.5, "{layout:?}");
        assert!(inner.max.y - layout.privacy.max.y <= 12.0, "{layout:?}");
    }

    #[test]
    fn scheme_name_keeps_ime_commit_separate_from_save() {
        let ctx = egui::Context::default();
        let theme = Theme::for_dark_mode(false);
        let view = ViewModel::default();
        let mut state = MapLibraryUi {
            scheme_editor: Some(SchemeEditor::Create {
                name: String::new(),
            }),
            scheme_focus_pending: true,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut frame = |events| {
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                state.show_scheme_editor_dialog(
                    ui.ctx(),
                    &view,
                    &theme,
                    &mut actions,
                    ui.max_rect(),
                );
            })
        };
        for _ in 0..3 {
            frame(vec![]);
        }
        let output = frame(vec![egui::Event::Ime(egui::ImeEvent::Preedit {
            text: "lu".into(),
            active_range_chars: None,
        })]);
        assert!(
            !output
                .platform_output
                .ime
                .unwrap()
                .should_interrupt_composition
        );
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(vec![
            egui::Event::Ime(egui::ImeEvent::Commit("路线".into())),
            enter,
        ]);
        assert!(actions.is_empty());
        assert!(
            matches!(state.scheme_editor, Some(SchemeEditor::Create { name }) if name == "路线")
        );
    }

    #[test]
    fn scheme_editor_dialogs_use_compact_content_sized_rectangles() {
        for viewport in [
            egui::Rect::from_min_size(Pos2::ZERO, vec2(840.0, 540.0)),
            egui::Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 760.0)),
        ] {
            for editor in [
                SchemeEditor::Create {
                    name: String::new(),
                },
                SchemeEditor::Rename {
                    id: "personal".to_owned(),
                    name: "我的标注".to_owned(),
                },
            ] {
                let context = egui::Context::default();
                let theme = Theme::for_dark_mode(false);
                let view = ViewModel::default();
                let mut state = MapLibraryUi {
                    scheme_editor: Some(editor),
                    ..MapLibraryUi::default()
                };
                let mut layout = None;
                for _ in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(viewport),
                        viewports: [(
                            ViewportId::ROOT,
                            egui::ViewportInfo {
                                inner_rect: Some(viewport),
                                outer_rect: Some(viewport),
                                native_pixels_per_point: Some(1.0),
                                focused: Some(true),
                                ..Default::default()
                            },
                        )]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    };
                    let _ = context.run_ui(input, |root_ui| {
                        layout = state.show_scheme_editor_dialog(
                            &root_ui.ctx().clone(),
                            &view,
                            &theme,
                            &mut Vec::new(),
                            root_ui.max_rect(),
                        );
                    });
                }
                let layout = layout.expect("scheme editor must render");
                assert!(
                    viewport.contains_rect(layout.dialog.expand(0.5)),
                    "{layout:?}"
                );
                assert!(layout.dialog.width() <= 410.5, "{layout:?}");
                assert!(layout.dialog.height() <= 176.5, "{layout:?}");
                let inner = layout.dialog.shrink(12.0);
                assert!(
                    inner.expand(0.5).contains_rect(layout.content),
                    "{layout:?}"
                );
                assert!(layout.title.max.y <= layout.explanation.min.y, "{layout:?}");
                assert!(layout.explanation.max.y < layout.input.min.y, "{layout:?}");
                assert!(layout.input.max.y <= layout.footer.min.y, "{layout:?}");
                assert!(
                    layout.input.min.y - layout.explanation.max.y <= 20.0,
                    "{layout:?}"
                );
                assert!(
                    layout.footer.min.y - layout.input.max.y <= 20.0,
                    "{layout:?}"
                );
                assert!(inner.max.y - layout.footer.max.y <= 28.0, "{layout:?}");
            }
        }
    }

    #[test]
    fn marker_import_dialog_fits_small_library_without_large_vertical_gaps() {
        for viewport in [
            egui::Rect::from_min_size(Pos2::ZERO, vec2(840.0, 540.0)),
            egui::Rect::from_min_size(Pos2::ZERO, vec2(1180.0, 760.0)),
        ] {
            for error in [
                None,
                Some("导入内容不是有效的标记方案，请检查 JSON 格式".to_owned()),
            ] {
                let has_error = error.is_some();
                let context = egui::Context::default();
                let theme = Theme::for_dark_mode(true);
                let view = ViewModel::default();
                let mut state = MapLibraryUi {
                    scheme_import: Some(MarkerImportDialog {
                        text: "很长的标记方案明文\n".repeat(400),
                        error,
                    }),
                    ..MapLibraryUi::default()
                };
                let mut layout = None;
                for _ in 0..2 {
                    let input = egui::RawInput {
                        screen_rect: Some(viewport),
                        viewports: [(
                            ViewportId::ROOT,
                            egui::ViewportInfo {
                                inner_rect: Some(viewport),
                                outer_rect: Some(viewport),
                                native_pixels_per_point: Some(1.0),
                                focused: Some(true),
                                ..Default::default()
                            },
                        )]
                        .into_iter()
                        .collect(),
                        ..Default::default()
                    };
                    let _ = context.run_ui(input, |root_ui| {
                        layout = state.show_marker_import_dialog(
                            &root_ui.ctx().clone(),
                            &view,
                            &theme,
                            &mut Vec::new(),
                            root_ui.max_rect(),
                        );
                    });
                }
                let layout = layout.expect("marker import dialog must render");
                assert!(
                    viewport.contains_rect(layout.dialog.expand(0.5)),
                    "{layout:?}"
                );
                assert!(layout.dialog.width() <= 560.5, "{layout:?}");
                assert!(layout.dialog.height() <= 370.5, "{layout:?}");
                let inner = layout.dialog.shrink(12.0);
                assert!(
                    inner.expand(0.5).contains_rect(layout.content),
                    "{layout:?}"
                );
                assert!(layout.title.max.y <= layout.explanation.min.y, "{layout:?}");
                assert!(layout.explanation.max.y < layout.input.min.y, "{layout:?}");
                assert!(layout.input.height() >= 109.5, "{layout:?}");
                let input_to_footer = layout.footer.min.y - layout.input.max.y;
                assert!(
                    input_to_footer <= if has_error { 54.0 } else { 24.0 },
                    "input-to-button gap must stay compact: {layout:?}"
                );
                assert!(layout.footer.max.y <= layout.privacy.min.y, "{layout:?}");
                assert!(inner.bottom() >= layout.privacy.max.y - 0.5, "{layout:?}");
            }
        }
    }

    #[test]
    fn markers_from_different_schemes_do_not_fully_cover_each_other() {
        let annotation = |id: &str, cell| AnnotationView {
            id: id.into(),
            scheme_id: id.into(),
            scheme_name: id.into(),
            scheme_color: [1, 2, 3],
            kind: AnnotationKind::SpecialEvent,
            cell,
            name: id.into(),
            note: String::new(),
        };
        let annotations = vec![
            annotation("a", Cell::new(3, 4)),
            annotation("b", Cell::new(3, 4)),
            annotation("c", Cell::new(3, 4)),
            annotation("nearby", Cell::new(4, 4)),
        ];
        let centers = overlapping_marker_centers(&[], &annotations, |cell| {
            pos2(cell.east as f32, cell.south as f32)
        })
        .annotations;
        assert!(centers[0].distance(centers[1]) > 18.0);
        assert!(centers[0].distance(centers[2]) > 18.0);
        assert!(centers[1].distance(centers[2]) > 18.0);
        assert_eq!(centers[3], pos2(4.0, 4.0));
    }

    #[test]
    fn compact_marker_grid_keeps_every_overlapping_icon_separate() {
        for count in 1..=12 {
            let offsets: Vec<_> = (0..count)
                .map(|index| compact_marker_offset(count, index))
                .collect();
            for left in 0..count {
                for right in left + 1..count {
                    assert!(
                        (offsets[left] - offsets[right]).length() >= OVERLAP_MARKER_PITCH - 0.01,
                        "count={count}, left={left}, right={right}, offsets={offsets:?}"
                    );
                }
            }
        }
        assert_eq!(compact_marker_offset(2, 0), vec2(-14.0, 0.0));
        assert_eq!(compact_marker_offset(2, 1), vec2(14.0, 0.0));
        assert_eq!(compact_marker_offset(3, 2), vec2(0.0, 14.0));
        assert_eq!(compact_marker_offset(4, 0), vec2(-14.0, -14.0));
        assert_eq!(compact_marker_offset(4, 3), vec2(14.0, 14.0));
    }

    #[test]
    fn gathering_points_and_user_annotations_share_one_centered_cluster() {
        let point = |key: &str, cell| GatheringPointView {
            key: key.to_owned(),
            item_id: format!("item:{key}"),
            name: key.to_owned(),
            level: 1,
            cell,
            precision: CoordinatePrecision::Exact,
            origin: cg_guide::MarkerOrigin::BuiltIn,
            place: String::new(),
            note: String::new(),
            color: [224, 74, 70],
            icon_key: None,
            icon_path: None,
        };
        let annotation = AnnotationView {
            id: "user-marker".to_owned(),
            scheme_id: "personal".to_owned(),
            scheme_name: "我的标注".to_owned(),
            scheme_color: [30, 120, 190],
            kind: AnnotationKind::Location,
            cell: Cell::new(3, 4),
            name: "入口".to_owned(),
            note: String::new(),
        };
        let gatherings = vec![
            point("same-a", Cell::new(3, 4)),
            point("same-b", Cell::new(3, 4)),
            point("neighbor", Cell::new(4, 4)),
        ];
        let annotations = vec![annotation];
        let to_screen = |cell: Cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0);
        let centers = overlapping_marker_centers(&gatherings, &annotations, to_screen);

        assert_eq!(centers.gathering[0], pos2(16.0, 26.0));
        assert_eq!(centers.gathering[1], pos2(44.0, 26.0));
        assert_eq!(centers.gathering[2], pos2(40.0, 40.0));
        assert_eq!(centers.annotations[0], pos2(30.0, 54.0));
        assert!(centers.gathering[0].distance(centers.gathering[1]) >= 28.0);
        assert!(centers.gathering[0].distance(centers.annotations[0]) >= 28.0);
        assert!(centers.gathering[1].distance(centers.annotations[0]) >= 28.0);
    }

    #[test]
    fn hovering_gathering_point_shows_name_coordinates_place_and_multiline_note() {
        let point = |key: &str, name: &str, cell| GatheringPointView {
            key: key.to_owned(),
            item_id: format!("item:{key}"),
            name: name.to_owned(),
            level: 1,
            cell,
            precision: CoordinatePrecision::Nearby,
            origin: cg_guide::MarkerOrigin::BuiltIn,
            place: String::new(),
            note: "酸甜\n可多吃".to_owned(),
            color: [224, 74, 70],
            icon_key: None,
            icon_path: None,
        };
        let mut points = vec![
            point("back", "后排", Cell::new(42, 17)),
            point("tomato", "番茄", Cell::new(42, 17)),
            point("neighbor", "邻近采集点", Cell::new(43, 17)),
        ];
        points[1].place = "索奇亚 (100,200 ~ 120,220)".to_owned();
        let to_screen = |cell: Cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0);
        let centers = overlapping_marker_centers(&points, &[], to_screen).gathering;
        let hit = hovered_gathering_point(&points, &centers, pos2(434.0, 174.0)).unwrap();
        assert_eq!(hit.key, "tomato");

        assert_eq!(
            gathering_tooltip_text(hit, ChineseScript::Simplified),
            "采集物 · 番茄 Lv.1\n东 42, 南 17\n位置精度：附近参照，仅供查阅，不可导航\n位置：索奇亚 (100,200 ~ 120,220)\n备注：酸甜\n可多吃"
        );
    }

    fn teleport_fixture(
        anchor: Cell,
        cells: Vec<Cell>,
        name: Option<&str>,
        destinations: Vec<i32>,
    ) -> TeleportGroup {
        TeleportGroup {
            anchor,
            cells,
            center: [anchor.east as f32, anchor.south as f32],
            name: name.map(str::to_owned),
            destination_maps: destinations,
        }
    }

    #[test]
    fn hovering_teleport_uses_the_topmost_marker_and_shares_main_map_tooltip() {
        let centers = vec![pos2(50.0, 50.0), pos2(50.0, 50.0), pos2(100.0, 80.0)];
        assert_eq!(
            hovered_teleport_index(&centers, pos2(53.0, 50.0)),
            Some((1, 3.0))
        );
        assert_eq!(
            hovered_teleport_index(&centers, pos2(100.0, 87.0)),
            Some((2, 7.0))
        );
        assert!(hovered_teleport_index(&centers, pos2(70.0, 80.0)).is_none());

        let named = teleport_fixture(
            Cell::new(2, 3),
            vec![Cell::new(2, 3)],
            Some("芙蕾雅"),
            vec![100],
        );
        assert_eq!(
            teleport_tooltip_text(&named, ChineseScript::Simplified),
            "芙蕾雅 · 东 2, 南 3"
        );
        let unnamed = teleport_fixture(Cell::new(6, 7), vec![Cell::new(6, 7)], None, Vec::new());
        assert_eq!(
            teleport_tooltip_text(&unnamed, ChineseScript::Simplified),
            "传送点 · 东 6, 南 7"
        );
    }

    #[test]
    fn hovered_teleport_finds_the_matching_right_side_exit_row() {
        let exit = |target_id: Option<i32>, name: &str, cells: Vec<Cell>| MapExitView {
            target_id,
            target_catalog_id: target_id.map(|id| format!("bluecg:map/0/{id}.dat")),
            target_name: name.to_owned(),
            cells,
            caution: false,
        };
        let exits = vec![
            exit(
                Some(100),
                "芙蕾雅",
                vec![Cell::new(10, 10), Cell::new(11, 10)],
            ),
            exit(Some(200), "维诺亚村", vec![Cell::new(20, 20)]),
            exit(None, "名称歧义", vec![Cell::new(30, 30)]),
        ];

        let overlapping = teleport_fixture(
            Cell::new(20, 20),
            vec![Cell::new(20, 20), Cell::new(11, 10)],
            Some("维诺亚村 / 芙蕾雅"),
            vec![100, 200],
        );
        assert_eq!(exit_index_for_teleport(&exits, &overlapping), Some(1));

        let by_destination = teleport_fixture(
            Cell::new(50, 50),
            vec![Cell::new(50, 50)],
            Some("芙蕾雅"),
            vec![100],
        );
        assert_eq!(exit_index_for_teleport(&exits, &by_destination), Some(0));

        let unrelated =
            teleport_fixture(Cell::new(60, 60), vec![Cell::new(60, 60)], None, Vec::new());
        assert_eq!(exit_index_for_teleport(&exits, &unrelated), None);
    }

    #[test]
    fn map_click_opens_only_unambiguous_cross_map_teleports() {
        let exit = |target_id: Option<i32>, name: &str, cells: Vec<Cell>| MapExitView {
            target_id,
            target_catalog_id: target_id.map(|id| format!("bluecg:map/0/{id}.dat")),
            target_name: name.to_owned(),
            cells,
            caution: false,
        };
        let exits = vec![
            exit(Some(100), "芙蕾雅", vec![Cell::new(10, 10)]),
            exit(Some(200), "维诺亚村", vec![Cell::new(20, 20)]),
            exit(None, "名称歧义", vec![Cell::new(30, 30)]),
        ];
        let single = teleport_fixture(
            Cell::new(10, 10),
            vec![Cell::new(10, 10)],
            Some("芙蕾雅"),
            vec![100],
        );
        assert!(matches!(
            teleport_activation(&single, Some(&exits)),
            Some(TeleportActivation::Open { catalog_id })
                if catalog_id == "bluecg:map/0/100.dat"
        ));

        let anchor_choice = teleport_fixture(
            Cell::new(20, 20),
            vec![Cell::new(10, 10), Cell::new(20, 20)],
            Some("芙蕾雅 / 维诺亚村"),
            vec![100, 200],
        );
        assert!(matches!(
            teleport_activation(&anchor_choice, Some(&exits)),
            Some(TeleportActivation::Open { catalog_id })
                if catalog_id == "bluecg:map/0/200.dat"
        ));

        let ambiguous = teleport_fixture(
            Cell::new(5, 5),
            vec![Cell::new(5, 5), Cell::new(10, 10), Cell::new(20, 20)],
            Some("芙蕾雅 / 维诺亚村"),
            vec![100, 200],
        );
        assert!(matches!(
            teleport_activation(&ambiguous, Some(&exits)),
            Some(TeleportActivation::NeedsChoice)
        ));
        let unresolved_name = teleport_fixture(
            Cell::new(30, 30),
            vec![Cell::new(30, 30)],
            Some("名称歧义"),
            Vec::new(),
        );
        assert!(matches!(
            teleport_activation(&unresolved_name, Some(&exits)),
            Some(TeleportActivation::NeedsChoice)
        ));

        let graph_only = teleport_fixture(
            Cell::new(50, 50),
            vec![Cell::new(50, 50)],
            Some("地图 300"),
            vec![300],
        );
        assert!(matches!(
            teleport_activation(&graph_only, Some(&exits)),
            Some(TeleportActivation::Open { catalog_id })
                if catalog_id == "bluecg:map/0/300.dat"
        ));
        assert!(teleport_activation(&single, None).is_none());
    }

    fn route_fixture(id: &str, waypoints: Vec<Cell>, visible: bool) -> MapRouteView {
        MapRouteView {
            id: id.to_owned(),
            scheme_id: "scheme".to_owned(),
            scheme_name: "方案".to_owned(),
            name: id.to_owned(),
            note: String::new(),
            waypoints,
            direction: RouteDirection::None,
            style: RouteStyle::Recommended,
            visible,
            accent: [47, 143, 112],
            editing: false,
        }
    }

    #[test]
    fn hovering_saved_route_hits_its_line_and_waypoints_but_not_hidden_routes() {
        let to_screen = |cell: Cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0);
        let visible = route_fixture("visible", vec![Cell::new(0, 0), Cell::new(4, 4)], true);
        let hidden = route_fixture("hidden", vec![Cell::new(0, 0), Cell::new(4, 0)], false);
        let routes = vec![visible, hidden];

        assert_eq!(
            hovered_saved_route(&routes, pos2(20.0, 23.0), to_screen)
                .map(|route| route.id.as_str()),
            Some("visible")
        );
        assert_eq!(
            hovered_saved_route(&routes, pos2(43.0, 42.0), to_screen)
                .map(|route| route.id.as_str()),
            Some("visible")
        );
        assert!(hovered_saved_route(&routes, pos2(20.0, 3.0), to_screen).is_none());
        assert!(hovered_saved_route(&routes, pos2(20.0, 34.0), to_screen).is_none());
    }

    #[test]
    fn hovering_overlapping_routes_prefers_the_route_painted_on_top() {
        let to_screen = |cell: Cell| pos2(cell.east as f32 * 10.0, cell.south as f32 * 10.0);
        let routes = vec![
            route_fixture("under", vec![Cell::new(0, 0), Cell::new(4, 0)], true),
            route_fixture("top", vec![Cell::new(0, 0), Cell::new(4, 0)], true),
        ];

        assert_eq!(
            hovered_saved_route(&routes, pos2(20.0, 4.0), to_screen).map(|route| route.id.as_str()),
            Some("top")
        );
    }

    #[test]
    fn selecting_a_marker_keeps_fit_view_and_centers_when_zoomed() {
        let mut ui = MapLibraryUi {
            center: pos2(50.0, 50.0),
            ..MapLibraryUi::default()
        };
        ui.select_marker("iron", pos2(16.5, 12.5));
        assert_eq!(ui.selected_marker.as_deref(), Some("iron"));
        assert_eq!(ui.center, pos2(50.0, 50.0));

        ui.zoom = 2.0;
        ui.select_marker("gold", pos2(53.5, 9.5));
        assert_eq!(ui.selected_marker.as_deref(), Some("gold"));
        assert_eq!(ui.center, pos2(53.5, 9.5));
    }

    #[test]
    fn selected_list_scroll_requests_are_consumed_only_once() {
        let mut ui = MapLibraryUi::default();

        ui.select_marker("iron", pos2(16.5, 12.5));
        assert!(ui.consume_gathering_scroll("iron"));
        assert!(!ui.consume_gathering_scroll("iron"));
        assert_eq!(ui.selected_marker.as_deref(), Some("iron"));

        ui.select_annotation("npc:1", pos2(20.5, 8.5));
        assert!(ui.consume_annotation_scroll("npc:1"));
        assert!(!ui.consume_annotation_scroll("npc:1"));
        assert_eq!(ui.selected_annotation.as_deref(), Some("npc:1"));
    }

    fn library_fixture() -> ViewModel {
        use crate::view_model::{
            AnnotationSchemeMapView, AnnotationSchemeView, GatheringRecordView, OfflineMapView,
        };
        use cg_guide::AnnotationSchemeOrigin;

        let map = cg_map::MapData {
            width: 4,
            height: 4,
            ground: vec![1; 16],
            objects: vec![0; 16],
            flags: vec![0xC000; 16],
        };
        let terrain = Arc::new(cg_map::TerrainMap::classify(
            &map,
            &cg_map::GraphicCatalog::new(),
        ));
        let scene = Arc::new(MapScene {
            revision: 1,
            key: "library:bluecg:map/0/59500.dat".to_owned(),
            pixels: Arc::new(cg_map::MapPixels {
                width: 4,
                height: 4,
                rgba: vec![220; 4 * 4 * 4],
            }),
            terrain,
            stairs: Vec::new(),
            teleports: Vec::new(),
            npcs: Vec::new(),
            ground_items: Vec::new(),
            clues: Vec::new(),
            gathering: Vec::new(),
        });
        let annotation = AnnotationView {
            id: "annotation:target".to_owned(),
            scheme_id: "scheme:task".to_owned(),
            scheme_name: "任务标注".to_owned(),
            scheme_color: [40, 120, 190],
            kind: AnnotationKind::Npc,
            cell: Cell::new(3, 1),
            name: "目标 NPC".to_owned(),
            note: String::new(),
        };
        let selected = OfflineMapView {
            id: "bluecg:map/0/59500.dat".to_owned(),
            map_key: r"map\0\59500.dat".to_owned(),
            name: "测试地图".to_owned(),
            category: "城镇".to_owned(),
            scene,
            gathering_records: vec![GatheringRecordView {
                key: "gather:target".to_owned(),
                item_id: "mining:target".to_owned(),
                name: "目标矿点".to_owned(),
                level: 4,
                cell: Some(Cell::new(1, 2)),
                precision: CoordinatePrecision::Exact,
                origin: cg_guide::MarkerOrigin::BuiltIn,
                place: "测试地图".to_owned(),
                note: String::new(),
                color: [180, 120, 40],
                icon_key: None,
                icon_path: None,
            }],
            annotations: Vec::new(),
            routes: Vec::new(),
            all_annotations: vec![annotation],
            static_exits: None,
        };
        let mut view = ViewModel::default();
        view.library.selected = Some(selected);
        view.library.selected_annotation_scheme = "personal".to_owned();
        view.library.annotation_schemes = vec![AnnotationSchemeView {
            id: "scheme:task".to_owned(),
            name: "任务标注".to_owned(),
            origin: AnnotationSchemeOrigin::Local,
            active: false,
            total_count: 1,
            total_routes: 0,
            map_count: 1,
            current_map_count: 1,
            current_map_routes: 0,
            maps: vec![AnnotationSchemeMapView {
                map_key: r"map\0\59500.dat".to_owned(),
                map_id: Some("bluecg:map/0/59500.dat".to_owned()),
                name: "测试地图".to_owned(),
                marker_count: 1,
                route_count: 0,
                active: false,
                is_current_map: true,
            }],
            color: [40, 120, 190],
        }];
        view.chinese_script = ChineseScript::Simplified;
        view.library.server_content_available = true;
        view.gathering_visible = true;
        view.library.selected.as_mut().unwrap().static_exits = Some(Vec::new());
        view
    }

    #[test]
    fn library_map_border_tracks_the_texture_when_zoomed_and_panned() {
        let view = library_fixture();
        let mut state = MapLibraryUi::default();
        let ctx = egui::Context::default();
        let theme = Theme::dark();
        state.synchronize(&view.library.selected.as_ref().unwrap().scene);
        for (zoom, center) in [(1.0, pos2(2.0, 2.0)), (4.0, pos2(0.5, 1.5))] {
            state.zoom = zoom;
            state.center = center;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420.0, 300.0))),
                ..Default::default()
            };
            let output = ctx.run_ui(input, |ui| state.map(ui, &view, &theme, &mut Vec::new()));
            let id = state.texture.as_ref().unwrap().1.id();
            let mesh = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Mesh(mesh) if mesh.texture_id == id => Some(mesh),
                    _ => None,
                })
                .expect("library map texture");
            let border = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Path(path)
                        if path.closed && path.stroke.kind == egui::StrokeKind::Outside =>
                    {
                        Some(path)
                    }
                    _ => None,
                })
                .expect("library map border");
            assert_eq!(
                border.stroke,
                egui::epaint::PathStroke::new(1.5, theme.map_border()).outside()
            );
            assert_eq!(border.points.len(), 4);
            assert!(border
                .points
                .iter()
                .copied()
                .eq(mesh.vertices.iter().map(|v| v.pos)));
        }
    }

    fn sidebar_frame(
        ctx: &egui::Context,
        state: &mut MapLibraryUi,
        view: &ViewModel,
        size: egui::Vec2,
        click: Option<Pos2>,
    ) -> (f32, Vec<(String, Pos2)>) {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
            ..Default::default()
        };
        if let Some(pos) = click {
            input.events.push(egui::Event::PointerMoved(pos));
            for pressed in [true, false] {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let mut canvas_width = 0.0;
        let theme = Theme::for_dark_mode(view.dark_mode);
        let output = ctx.run_ui(input, |ui| {
            let mut actions = Vec::new();
            state.top(ui, view, &theme, &mut actions);
            state.results(ui, view, &theme, &mut actions);
            state.marker_panel(ui, view, &theme, &mut actions);
            canvas_width = ui.available_width();
        });
        let mut labels = Vec::new();
        for item in output.shapes {
            if let Shape::Text(text) = item.shape {
                let pos = text.pos + vec2(0.0, text.galley.size().y / 2.0);
                if item.clip_rect.contains(pos) {
                    labels.push((text.galley.text().to_owned(), pos));
                }
            }
        }
        (canvas_width, labels)
    }

    #[test]
    fn library_sidebar_keeps_two_lines_for_search_results_on_narrow_screens() {
        let ctx = egui::Context::default();
        crate::app::MapperUi::install_fonts(&ctx);
        let theme = Theme::light();
        theme.apply(&ctx);
        let mut view = library_fixture();
        view.library.results = Arc::new(vec![crate::view_model::LibraryMapView {
            id: "map:123".into(),
            name: "盖雷布伦森林".into(),
            category: "野外".into(),
            region: "法兰王国".into(),
            relative_path: "map/0/123.dat".into(),
            available: true,
            gathering_count: 4,
            gathering_pins: 2,
            gathering_ranges: 2,
            annotation_matches: vec!["神秘商人".into()],
            search_target: None,
        }]);
        let mut state = MapLibraryUi::default();
        let output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(840.0, 540.0))),
                ..Default::default()
            },
            |ui| state.results(ui, &view, &theme, &mut vec![]),
        );
        let result = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(t)
                    if t.galley.text().contains("神秘商人") && t.galley.text().contains("野外") =>
                {
                    Some(t)
                }
                _ => None,
            })
            .expect("map search result");
        assert_eq!(result.galley.rows.len(), 2);
        assert!(result.galley.size().y <= 48.0);
    }

    #[test]
    fn library_sidebar_sections_toggle_independently_and_preserve_state() {
        let ctx = egui::Context::default();
        Theme::light().apply(&ctx);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        let mut view = library_fixture();
        view.library.selected_annotation_scheme = "scheme:task".into();
        let mut state = MapLibraryUi {
            query: "铁矿".into(),
            expanded_scheme: Some("scheme:task".into()),
            selected_annotation: Some("annotation:target".into()),
            ..Default::default()
        };
        let mut frame =
            |click| sidebar_frame(&ctx, &mut state, &view, vec2(1180.0, 1600.0), click).1;
        let sections = [
            ("标记方案", "新建"),
            ("查找地图", "铁矿"),
            ("路线", "画路线"),
            ("跨图传送", "静态"),
            ("当前方案标记", "目标 NPC"),
            ("采集物", "目标矿点"),
        ];
        let mut labels = frame(None);
        for closing in [true, false] {
            for (index, (title, _)) in sections.iter().enumerate() {
                let pos = labels
                    .iter()
                    .find(|(s, _)| s.starts_with(title))
                    .unwrap_or_else(|| panic!("missing {title}: {labels:?}"))
                    .1;
                // Click the empty space near the right edge, not just the disclosure triangle.
                frame(Some(pos + vec2(208.0, 0.0)));
                labels = frame(None);
                for (i, (_, body)) in sections.iter().enumerate() {
                    assert_eq!(
                        labels.iter().any(|(s, _)| s.contains(body)),
                        (i > index) == closing,
                        "{title} / {body}: {labels:?}"
                    );
                }
            }
        }
        assert_eq!(state.query, "铁矿");
        assert_eq!(state.expanded_scheme.as_deref(), Some("scheme:task"));
        assert_eq!(
            state.selected_annotation.as_deref(),
            Some("annotation:target")
        );
    }

    #[test]
    fn library_sidebar_reopens_only_the_requested_section_once() {
        let ctx = egui::Context::default();
        Theme::light().apply(&ctx);
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        let mut view = library_fixture();
        let mut state = MapLibraryUi::default();
        let size = vec2(1180.0, 1050.0);
        let mut fold = |title: &str| {
            let (_, labels) = sidebar_frame(&ctx, &mut state, &view, size, None);
            let pos = labels.iter().find(|(s, _)| s.starts_with(title)).unwrap().1;
            sidebar_frame(&ctx, &mut state, &view, size, Some(pos + vec2(20.0, 0.0)));
        };
        fold("路线");
        fold("跨图传送");
        fold("当前方案标记");
        let mut route = route_fixture("短路线", vec![Cell::new(0, 0), Cell::new(3, 3)], true);
        route.scheme_id = "scheme:task".into();
        view.library.selected.as_mut().unwrap().routes.push(route);
        state.select_annotation("annotation:target", pos2(3.5, 1.5));
        sidebar_frame(&ctx, &mut state, &view, size, None);
        assert!(state.scroll_to_annotation.is_some());
        view.library.selected_annotation_scheme = "scheme:task".into();
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, size, None);
        assert!(labels.iter().any(|(s, _)| s.contains("目标 NPC")));
        assert!(!labels
            .iter()
            .any(|(s, _)| s.contains("短路线") || s.contains("静态")));
        assert!(state.scroll_to_annotation.is_none());

        let pos = labels
            .iter()
            .find(|(s, _)| s.starts_with("当前方案标记"))
            .unwrap()
            .1;
        sidebar_frame(&ctx, &mut state, &view, size, Some(pos + vec2(20.0, 0.0)));
        state.pending_route_scroll = Some("短路线".into());
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, size, None);
        assert!(labels.iter().any(|(s, _)| s.contains("短路线")));
        assert!(!labels.iter().any(|(s, _)| s.contains("目标 NPC")));
        assert!(state.pending_route_scroll.is_none());
        state.reveal_exits = true;
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, size, None);
        assert!(labels.iter().any(|(s, _)| s.contains("静态")));
        assert!(!state.reveal_exits);
    }

    #[test]
    fn library_sidebar_leaves_room_for_the_map_and_reveals_a_search_hit() {
        let ctx = egui::Context::default();
        Theme::dark().apply(&ctx);
        crate::app::MapperUi::install_fonts(&ctx);
        let mut view = library_fixture();
        view.dark_mode = true;
        use cg_guide::GatheringSkill;
        view.gathering.available_skills = vec![
            GatheringSkill::Mining,
            GatheringSkill::Hunting,
            GatheringSkill::Logging,
            GatheringSkill::Cutting,
        ];
        view.library.selected_annotation_scheme = "scheme:task".into();
        let mut state = MapLibraryUi::default();
        let large = vec2(1180.0, 1600.0);
        let small = vec2(840.0, 540.0);
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, large, None);
        let pos = labels
            .iter()
            .find(|(s, _)| s.starts_with("采集物"))
            .unwrap()
            .1;
        sidebar_frame(&ctx, &mut state, &view, large, Some(pos + vec2(10.0, 0.0)));
        for _ in 0..20 {
            sidebar_frame(&ctx, &mut state, &view, large, None);
        }
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, large, None);
        assert!(!labels.iter().any(|(s, _)| s.contains("目标矿点")));
        let (width, toolbar) = sidebar_frame(&ctx, &mut state, &view, small, None);
        let x = |label: &str| toolbar.iter().find(|(s, _)| s == label).unwrap().1.x;
        assert!(
            x("剪取") + 48.0 < x("导入地图包"),
            "filter overlaps import: {toolbar:?}"
        );
        assert!(width >= 320.0, "map has only {width} points");
        state.select_marker("gather:target", pos2(1.5, 2.5));
        for _ in 0..40 {
            sidebar_frame(&ctx, &mut state, &view, small, None);
        }
        let (_, labels) = sidebar_frame(&ctx, &mut state, &view, small, None);
        assert!(
            labels.iter().any(|(s, _)| s.contains("目标矿点")),
            "{labels:?}"
        );
        assert_eq!(state.scroll_to_gathering, None);
    }

    #[test]
    fn pending_search_focus_centers_and_selects_gathering_and_annotation_targets() {
        let view = library_fixture();
        let selected = view.library.selected.clone().unwrap();
        let mut ui = MapLibraryUi {
            pending_search_focus: Some(PendingSearchFocus {
                map_id: selected.id.clone(),
                target: LibrarySearchTarget::GatheringRecord("gather:target".to_owned()),
            }),
            ..MapLibraryUi::default()
        };
        let mut actions = Vec::new();
        assert!(ui.apply_pending_search_focus(&selected, &view, &mut actions));
        assert_eq!(ui.selected_marker.as_deref(), Some("gather:target"));
        assert_eq!(ui.zoom, 2.0);
        assert_eq!(ui.center, pos2(1.5, 2.5));
        assert!(actions.is_empty());

        ui.zoom = 1.0;
        ui.center = pos2(2.0, 2.0);
        ui.selected_marker = None;
        ui.pending_search_focus = Some(PendingSearchFocus {
            map_id: selected.id.clone(),
            target: LibrarySearchTarget::Annotation("annotation:target".to_owned()),
        });
        assert!(ui.apply_pending_search_focus(&selected, &view, &mut actions));
        assert_eq!(ui.selected_annotation.as_deref(), Some("annotation:target"));
        assert_eq!(ui.zoom, 2.0);
        assert_eq!(ui.center, pos2(3.5, 1.5));
        assert!(actions.iter().any(|action| matches!(
            action,
            UiAction::SelectAnnotationScheme(id) if id == "scheme:task"
        )));
        assert!(actions.iter().any(|action| matches!(
            action,
            UiAction::SetAnnotationSchemeActive { scheme_id, active: true }
                if scheme_id == "scheme:task"
        )));
        assert!(actions.iter().any(|action| matches!(
            action,
            UiAction::SetAnnotationMapActive { scheme_id, map_key, active: true }
                if scheme_id == "scheme:task" && map_key == r"map\0\59500.dat"
        )));
        assert!(ui.pending_search_focus.is_none());
    }

    #[test]
    fn annotation_list_height_grows_with_the_library_window() {
        let compact = annotation_list_height(380.0);
        let normal = annotation_list_height(600.0);
        let tall = annotation_list_height(1000.0);
        assert!(compact >= 160.0);
        assert!(normal > compact);
        assert!(tall > normal);
        assert!(tall <= 780.0);
    }

    #[test]
    fn library_navigation_uses_two_clicks_to_plan_a_route() {
        let map = cg_map::MapData {
            width: 4,
            height: 4,
            ground: vec![1; 16],
            objects: vec![0; 16],
            flags: vec![0xC000; 16],
        };
        let terrain = cg_map::TerrainMap::classify(&map, &cg_map::GraphicCatalog::new());
        let mut ui = MapLibraryUi::default();
        ui.start_library_navigation();
        assert!(matches!(
            ui.library_navigation,
            Some(LibraryNavigation::PickStart)
        ));
        ui.pick_navigation_cell(Cell::new(0, 0), &terrain);
        assert!(matches!(
            ui.library_navigation,
            Some(LibraryNavigation::PickEnd {
                start: Cell { east: 0, south: 0 }
            })
        ));
        assert!(ui.library_route.is_none());
        ui.pick_navigation_cell(Cell::new(3, 3), &terrain);
        let route = ui.library_route.as_ref().unwrap();
        assert_eq!(route.path.first(), Some(&Cell::new(0, 0)));
        assert_eq!(route.path.last(), Some(&Cell::new(3, 3)));
        assert!(ui.library_navigation.is_none());
    }

    #[test]
    fn navigation_route_simplification_removes_only_collinear_cells() {
        let path = vec![
            Cell::new(0, 0),
            Cell::new(1, 0),
            Cell::new(2, 0),
            Cell::new(2, 1),
            Cell::new(2, 2),
            Cell::new(1, 3),
            Cell::new(0, 4),
        ];
        assert_eq!(
            simplify_navigation_route(&path),
            vec![
                Cell::new(0, 0),
                Cell::new(2, 0),
                Cell::new(2, 2),
                Cell::new(0, 4),
            ]
        );
    }

    #[test]
    fn legacy_auto_route_names_display_in_compact_coordinate_form() {
        assert_eq!(
            compact_route_name("起点(40,36) → 终点(67,47)"),
            "40,36→67,47"
        );
        assert_eq!(
            compact_route_name("起點(40,36) → 終點(67,47)"),
            "40,36→67,47"
        );
        assert_eq!(compact_route_name("沿左侧路线"), "沿左侧路线");
        assert_eq!(
            compact_route_name("起点(不是坐标) → 终点(67,47)"),
            "起点(不是坐标) → 终点(67,47)"
        );
    }

    #[test]
    fn selected_route_flow_moves_in_direction_or_ping_pongs_when_undirected() {
        assert_eq!(route_flow_dot_distances(100.0, true, 0.0), vec![0.0, 76.0]);
        let directed = route_flow_dot_distances(100.0, true, 0.5);
        assert_eq!(directed.len(), 1);
        assert!((directed[0] - 29.0).abs() < 0.01);
        let later = route_flow_dot_distances(100.0, true, 1.0);
        assert!((later[0] - 58.0).abs() < 0.01);
        assert!(later[0] > directed[0]);

        assert_eq!(route_flow_dot_distances(100.0, false, 0.0), vec![0.0]);
        let outbound = route_flow_dot_distances(100.0, false, 1.0);
        assert!((outbound[0] - 58.0).abs() < 0.01);
        let returning = route_flow_dot_distances(100.0, false, 2.5);
        assert!((returning[0] - 55.0).abs() < 0.01);
        assert!(returning[0] < outbound[0]);
        assert!(route_flow_dot_distances(0.0, true, 1.0).is_empty());
    }

    #[test]
    fn route_flow_point_follows_polyline_turns_and_ignores_zero_segments() {
        let points = vec![
            pos2(0.0, 0.0),
            pos2(10.0, 0.0),
            pos2(10.0, 10.0),
            pos2(10.0, 10.0),
        ];
        assert_eq!(
            polyline_point_at_distance(&points, 5.0),
            Some(pos2(5.0, 0.0))
        );
        assert_eq!(
            polyline_point_at_distance(&points, 10.0),
            Some(pos2(10.0, 0.0))
        );
        assert_eq!(
            polyline_point_at_distance(&points, 15.0),
            Some(pos2(10.0, 5.0))
        );
        assert_eq!(
            polyline_point_at_distance(&points, 50.0),
            Some(pos2(10.0, 10.0))
        );
    }

    #[test]
    fn route_action_overlay_tracks_the_route_midpoint_and_stays_inside_the_canvas() {
        let points = vec![pos2(0.0, 0.0), pos2(100.0, 0.0), pos2(100.0, 100.0)];
        assert_eq!(route_polyline_midpoint(&points), Some(pos2(100.0, 0.0)));

        let canvas = egui::Rect::from_min_size(pos2(20.0, 30.0), vec2(320.0, 240.0));
        let on_screen = vec![pos2(100.0, 100.0), pos2(200.0, 100.0), pos2(200.0, 200.0)];
        let rect = route_action_button_rect(&on_screen, canvas, &[]).unwrap();
        assert!(canvas.contains_rect(rect));
        assert!((rect.center().x - 200.0).abs() < 0.01);
        assert!((rect.center().y - 72.0).abs() < 0.01);

        let offscreen = vec![pos2(5000.0, 5000.0), pos2(5100.0, 5000.0)];
        let clamped = route_action_button_rect(&offscreen, canvas, &[]).unwrap();
        assert!(canvas.contains_rect(clamped));
        assert_eq!(clamped.right(), canvas.right() - 8.0);
        assert_eq!(clamped.bottom(), canvas.bottom() - 8.0);

        let navigation = navigation_overlay_layout(canvas, false);
        let avoiding = route_action_button_rect(
            &[pos2(100.0, 55.0), pos2(120.0, 55.0)],
            canvas,
            &[navigation.action],
        )
        .unwrap();
        assert!(!avoiding.intersects(navigation.action));
        assert!(canvas.contains_rect(avoiding));
    }

    #[test]
    fn navigation_overlay_keeps_primary_and_cancel_controls_inside_the_canvas() {
        let wide = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 500.0));
        let idle = navigation_overlay_layout(wide, false);
        assert!(wide.contains_rect(idle.action));
        assert!(idle.status.is_none());
        assert_eq!(idle.action.left(), 12.0);
        assert_eq!(idle.action.top(), 12.0);

        let active = navigation_overlay_layout(wide, true);
        let status = active.status.unwrap();
        assert!(wide.contains_rect(active.action));
        assert!(wide.contains_rect(status));
        assert!(!active.action.intersects(status));
        assert_eq!(status.left(), active.action.right() + 8.0);

        let narrow = Rect::from_min_size(pos2(20.0, 30.0), vec2(320.0, 240.0));
        let active_narrow = navigation_overlay_layout(narrow, true);
        let status = active_narrow.status.unwrap();
        assert!(narrow.contains_rect(active_narrow.action));
        assert!(narrow.contains_rect(status));
        assert!(!active_narrow.action.intersects(status));
        assert_eq!(status.top(), active_narrow.action.bottom() + 8.0);
    }

    #[test]
    fn navigation_route_marker_uses_safe_defaults() {
        let complete = LibraryRoute {
            path: vec![
                Cell::new(0, 0),
                Cell::new(1, 0),
                Cell::new(2, 0),
                Cell::new(2, 1),
                Cell::new(3, 2),
            ],
            uses_unknown: false,
            approximate: false,
        };
        let marker = prepare_navigation_route_marker(&complete, ChineseScript::Simplified).unwrap();
        assert_eq!(marker.name, "0,0→3,2");
        assert_eq!(marker.direction, RouteDirection::Forward);
        assert_eq!(marker.style, RouteStyle::Recommended);
        assert!(marker.note.is_empty());
        assert_eq!(
            marker.waypoints,
            vec![
                Cell::new(0, 0),
                Cell::new(2, 0),
                Cell::new(2, 1),
                Cell::new(3, 2),
            ]
        );

        let unknown = LibraryRoute {
            uses_unknown: true,
            ..complete.clone()
        };
        let unknown_marker =
            prepare_navigation_route_marker(&unknown, ChineseScript::Simplified).unwrap();
        assert_eq!(unknown_marker.style, RouteStyle::Alternative);
        assert!(unknown_marker.note.contains("经过未知区域"));

        let approximate = LibraryRoute {
            path: vec![Cell::new(0, 0), Cell::new(3, 3)],
            uses_unknown: false,
            approximate: true,
        };
        assert!(prepare_navigation_route_marker(&approximate, ChineseScript::Simplified).is_none());
        let same_cell = LibraryRoute {
            path: vec![Cell::new(0, 0)],
            uses_unknown: false,
            approximate: false,
        };
        assert!(prepare_navigation_route_marker(&same_cell, ChineseScript::Simplified).is_none());
    }

    #[test]
    fn route_action_queues_an_immediate_save_and_clears_the_temporary_route() {
        let mut ui = MapLibraryUi {
            library_route: Some(LibraryRoute {
                path: vec![Cell::new(0, 0), Cell::new(1, 0), Cell::new(2, 1)],
                uses_unknown: false,
                approximate: false,
            }),
            selected_annotation: Some("annotation".to_owned()),
            selected_route: Some("old-route".to_owned()),
            ..MapLibraryUi::default()
        };
        let mut actions = Vec::new();
        assert!(ui.save_library_route_as_marker(
            r"map\0\2100.dat",
            "personal",
            ChineseScript::Simplified,
            7,
            &mut actions,
        ));
        assert!(ui.library_navigation.is_none());
        assert!(ui.library_route.is_none());
        assert!(ui.route_draft.is_none());
        assert!(ui.selected_annotation.is_none());
        assert!(ui.selected_route.is_none());
        assert_eq!(ui.pending_route_save_revision, Some(7));
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            UiAction::SaveMapRoute {
                id,
                scheme_id,
                map_key,
                name,
                waypoints,
                direction,
                style,
                ..
            } => {
                assert_eq!(id, &None);
                assert_eq!(scheme_id, "personal");
                assert_eq!(map_key, r"map\0\2100.dat");
                assert_eq!(name, "0,0→2,1");
                assert_eq!(
                    waypoints,
                    &vec![Cell::new(0, 0), Cell::new(1, 0), Cell::new(2, 1)]
                );
                assert_eq!(*direction, RouteDirection::Forward);
                assert_eq!(*style, RouteStyle::Recommended);
            }
            other => panic!("unexpected action: {other:?}"),
        }
    }

    fn drawing_route(id: Option<&str>) -> MapLibraryUi {
        MapLibraryUi {
            route_draft: Some(RouteDraft {
                id: id.map(str::to_owned),
                scheme_id: "personal".into(),
                map_key: r"map\0\59500.dat".into(),
                name: "路线草稿".into(),
                note: "保留备注".into(),
                waypoints: vec![Cell::new(0, 0), Cell::new(1, 1)],
                direction: RouteDirection::Forward,
                style: RouteStyle::Recommended,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn route_draft_blocks_search_exit_and_scheme_clicks_until_confirmed() {
        let mut view = library_fixture();
        view.library.results = Arc::new(vec![crate::view_model::LibraryMapView {
            id: "map:1000".into(),
            name: "搜索目的地".into(),
            category: "城镇".into(),
            region: String::new(),
            relative_path: "map/0/1000.dat".into(),
            available: true,
            gathering_count: 1,
            gathering_pins: 1,
            gathering_ranges: 0,
            annotation_matches: vec![],
            search_target: Some(LibrarySearchTarget::GatheringRecord("ore".into())),
        }]);
        view.library.selected.as_mut().unwrap().static_exits = Some(vec![MapExitView {
            target_id: Some(1000),
            target_catalog_id: Some("map:1000".into()),
            target_name: "出口目的地".into(),
            cells: vec![Cell::new(3, 3)],
            caution: false,
        }]);
        for label in ["搜索目的地", "出口目的地", "任务标注"] {
            let ctx = egui::Context::default();
            Theme::light().apply(&ctx);
            let mut state = drawing_route(None);
            let size = vec2(1180.0, 1600.0);
            let (_, labels) = sidebar_frame(&ctx, &mut state, &view, size, None);
            let pos = labels
                .iter()
                .find(|(text, _)| text.contains(label))
                .unwrap_or_else(|| panic!("missing {label}: {labels:?}"))
                .1;
            sidebar_frame(&ctx, &mut state, &view, size, Some(pos + vec2(4.0, 0.0)));
            assert!(state.pending_switch.is_some(), "{label}");
            assert!(state.pending_search_focus.is_none());
            let mut actions = Vec::new();
            state.resolve_draft(DraftChoice::Discard, &view, &mut actions);
            assert!(state.route_draft.is_none());
            match label {
                "搜索目的地" => {
                    assert!(
                        matches!(actions.as_slice(), [UiAction::SetLibraryGatheringFilter(None), UiAction::OpenLibraryMap(id)] if id == "map:1000")
                    );
                    assert!(
                        matches!(state.pending_search_focus.unwrap().target, LibrarySearchTarget::GatheringRecord(key) if key == "ore")
                    );
                }
                "出口目的地" => assert!(
                    matches!(actions.as_slice(), [UiAction::OpenLibraryMap(id)] if id == "map:1000")
                ),
                _ => assert!(
                    matches!(actions.as_slice(), [UiAction::SelectAnnotationScheme(id)] if id == "scheme:task")
                ),
            }
        }
    }

    #[test]
    fn route_draft_waits_for_success_before_switching_scheme_and_map_once() {
        let mut view = library_fixture();
        let mut ui = drawing_route(Some("route:existing"));
        let mut actions = Vec::new();
        ui.request_switch(
            &view,
            LibrarySwitch::Map {
                id: "map:1000".into(),
                scheme_id: Some("scheme:task".into()),
                target: None,
            },
            &mut actions,
        );
        assert!(actions.is_empty());
        ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
        assert!(
            matches!(actions.as_slice(), [UiAction::SaveMapRoute { id: Some(id), scheme_id, map_key, waypoints, .. }]
            if id == "route:existing" && scheme_id == "personal" && map_key == r"map\0\59500.dat" && waypoints.len() == 2)
        );
        assert!(ui.route_draft.is_some());
        actions.clear();
        view.library.route_save_revision += 1;
        view.library.last_saved_route_id = Some("route:existing".into());
        ui.apply_route_save_result(&view, &mut actions);
        ui.apply_route_save_result(&view, &mut actions);
        assert!(ui.route_draft.is_none());
        assert!(
            matches!(actions.as_slice(), [UiAction::SelectAnnotationScheme(scheme), UiAction::OpenLibraryMap(id)]
            if scheme == "scheme:task" && id == "map:1000")
        );
    }

    #[test]
    fn same_map_hidden_annotation_can_cancel_implicit_scheme_switch() {
        let view = library_fixture();
        let mut ui = drawing_route(None);
        let mut actions = Vec::new();
        let id = &view.library.selected.as_ref().unwrap().id;
        ui.request_switch(
            &view,
            LibrarySwitch::Map {
                id: id.clone(),
                scheme_id: None,
                target: Some(LibrarySearchTarget::Annotation("annotation:target".into())),
            },
            &mut actions,
        );
        assert!(ui.pending_switch.is_some());
        ui.resolve_draft(DraftChoice::Cancel, &view, &mut actions);
        assert!(ui.pending_search_focus.is_none());
        assert!(actions.is_empty());
        ui.request_switch(&view, LibrarySwitch::map(id), &mut actions);
        assert!(matches!(actions.as_slice(), [UiAction::OpenLibraryMap(_)]));
        assert!(ui.route_draft.is_some());
    }

    #[test]
    fn invalid_or_failed_route_saves_preserve_draft_and_prevent_switch() {
        let mut view = library_fixture();
        let mut ui = drawing_route(None);
        let mut actions = Vec::new();
        ui.request_switch(&view, LibrarySwitch::map("map:1000"), &mut actions);
        ui.route_draft.as_mut().unwrap().waypoints.pop();
        ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
        assert!(actions.is_empty());
        ui.route_draft
            .as_mut()
            .unwrap()
            .append(&view, Cell::new(2, 2));
        ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
        assert!(matches!(
            actions.as_slice(),
            [UiAction::SaveMapRoute { id: None, .. }]
        ));
        actions.clear();
        view.library.route_save_revision += 1;
        view.library.last_saved_route_id = None;
        ui.apply_route_save_result(&view, &mut actions);
        assert!(actions.is_empty());
        assert!(ui.pending_switch.is_none());
        assert_eq!(ui.route_draft.as_ref().unwrap().note, "保留备注");

        // A synchronous rejection before disk I/O leaves the previous receipt intact.
        view.library.last_saved_route_id = Some("route:old".into());
        ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
        ui.apply_route_save_result(&view, &mut actions);
        assert!(ui.route_draft.is_some());
        assert!(ui.pending_route_save_revision.is_none());
        assert!(ui.selected_route.is_none());

        // Retrying from the editor must not replay the abandoned map switch.
        actions.clear();
        ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
        view.library.route_save_revision += 1;
        view.library.last_saved_route_id = Some("route:new".into());
        ui.apply_route_save_result(&view, &mut actions);
        assert!(matches!(
            actions.as_slice(),
            [UiAction::SaveMapRoute { id: None, .. }]
        ));
        assert!(ui.route_draft.is_none());
        assert_eq!(ui.pending_route_scroll.as_deref(), Some("route:new"));
    }

    #[test]
    fn wrong_map_or_scheme_never_appends_or_saves_new_or_existing_route() {
        for id in [None, Some("route:existing")] {
            for wrong_map in [true, false] {
                let mut ui = drawing_route(id);
                let mut view = library_fixture();
                if wrong_map {
                    view.library.selected.as_mut().unwrap().map_key = r"map\0\1000.dat".into();
                } else {
                    view.library.selected_annotation_scheme = "scheme:task".into();
                }
                ui.route_draft
                    .as_mut()
                    .unwrap()
                    .append(&view, Cell::new(2, 2));
                let mut actions = Vec::new();
                ui.resolve_draft(DraftChoice::Save, &view, &mut actions);
                assert!(actions.is_empty());
                assert_eq!(ui.route_draft.unwrap().waypoints.len(), 2);
            }
        }
    }

    #[test]
    fn saved_route_revision_selects_and_requests_one_scroll_to_the_new_route() {
        let mut ui = MapLibraryUi::default();
        let mut view = ViewModel::default();
        view.library.route_save_revision = 4;
        ui.pending_route_save_revision = Some(4);
        ui.apply_route_save_result(&view, &mut Vec::new());
        assert_eq!(ui.pending_route_save_revision, Some(4));

        view.library.route_save_revision = 5;
        view.library.last_saved_route_id = Some("route:new".to_owned());
        ui.apply_route_save_result(&view, &mut Vec::new());
        assert_eq!(ui.pending_route_save_revision, None);
        assert_eq!(ui.selected_route.as_deref(), Some("route:new"));
        assert_eq!(ui.pending_route_scroll.as_deref(), Some("route:new"));

        ui.pending_route_save_revision = Some(5);
        view.library.route_save_revision = 6;
        view.library.last_saved_route_id = None;
        ui.apply_route_save_result(&view, &mut Vec::new());
        assert_eq!(ui.pending_route_save_revision, None);
        assert_eq!(ui.pending_route_scroll.as_deref(), Some("route:new"));
    }

    #[test]
    fn route_delete_requires_confirmation_and_can_be_cancelled() {
        let mut ui = MapLibraryUi {
            selected_route: Some("route:1".to_owned()),
            pending_route_scroll: Some("route:1".to_owned()),
            route_draft: Some(RouteDraft {
                id: Some("route:1".to_owned()),
                scheme_id: "personal".to_owned(),
                map_key: r"map\0\2100.dat".to_owned(),
                name: "测试路线".to_owned(),
                note: String::new(),
                waypoints: vec![Cell::new(0, 0), Cell::new(1, 1)],
                direction: RouteDirection::None,
                style: RouteStyle::Recommended,
            }),
            ..MapLibraryUi::default()
        };
        let mut actions = Vec::new();

        ui.request_or_confirm_route_delete("route:1", &mut actions);
        assert_eq!(ui.route_confirm_delete.as_deref(), Some("route:1"));
        assert!(actions.is_empty());
        assert_eq!(ui.selected_route.as_deref(), Some("route:1"));

        ui.cancel_route_delete();
        assert_eq!(ui.route_confirm_delete, None);
        assert!(actions.is_empty());
        assert_eq!(ui.selected_route.as_deref(), Some("route:1"));
        assert!(ui.route_draft.is_some());

        ui.request_or_confirm_route_delete("route:1", &mut actions);
        ui.request_or_confirm_route_delete("route:2", &mut actions);
        assert_eq!(ui.route_confirm_delete.as_deref(), Some("route:2"));
        assert!(actions.is_empty());

        ui.request_or_confirm_route_delete("route:1", &mut actions);
        ui.request_or_confirm_route_delete("route:1", &mut actions);
        assert_eq!(ui.route_confirm_delete, None);
        assert_eq!(ui.selected_route, None);
        assert_eq!(ui.pending_route_scroll, None);
        assert!(ui.route_draft.is_none());
        assert!(matches!(
            actions.as_slice(),
            [UiAction::DeleteMapRoute(id)] if id == "route:1"
        ));
    }

    #[test]
    fn annotation_delete_requires_confirmation_and_can_be_cancelled() {
        let mut ui = MapLibraryUi {
            selected_annotation: Some("annotation:1".to_owned()),
            scroll_to_annotation: Some("annotation:1".to_owned()),
            annotation_draft: Some(AnnotationDraft {
                id: Some("annotation:1".to_owned()),
                scheme_id: "personal".to_owned(),
                map_key: r"map\0\2100.dat".to_owned(),
                kind: AnnotationKind::Npc,
                cell: Cell::new(10, 20),
                name: "测试标注".to_owned(),
                note: String::new(),
            }),
            ..MapLibraryUi::default()
        };
        let mut actions = Vec::new();

        ui.request_or_confirm_annotation_delete("annotation:1", &mut actions);
        assert_eq!(
            ui.annotation_confirm_delete.as_deref(),
            Some("annotation:1")
        );
        assert!(actions.is_empty());
        assert_eq!(ui.selected_annotation.as_deref(), Some("annotation:1"));

        ui.cancel_annotation_delete();
        assert_eq!(ui.annotation_confirm_delete, None);
        assert!(actions.is_empty());
        assert_eq!(ui.selected_annotation.as_deref(), Some("annotation:1"));
        assert!(ui.annotation_draft.is_some());

        ui.request_or_confirm_annotation_delete("annotation:1", &mut actions);
        ui.request_or_confirm_annotation_delete("annotation:2", &mut actions);
        assert_eq!(
            ui.annotation_confirm_delete.as_deref(),
            Some("annotation:2")
        );
        assert!(actions.is_empty());

        ui.request_or_confirm_annotation_delete("annotation:1", &mut actions);
        ui.request_or_confirm_annotation_delete("annotation:1", &mut actions);
        assert_eq!(ui.annotation_confirm_delete, None);
        assert_eq!(ui.selected_annotation, None);
        assert_eq!(ui.scroll_to_annotation, None);
        assert!(ui.annotation_draft.is_none());
        assert!(matches!(
            actions.as_slice(),
            [UiAction::DeleteAnnotation(id)] if id == "annotation:1"
        ));
    }
}
