use crate::app::{
    center_after_cursor_zoom, fit_isometric_cells, hover_tooltip_rect, isometric_inverse,
    isometric_raw, paint_gathering_icon, styled_list_button,
};
use crate::icon_cache::GatheringIconCache;
use crate::theme::Theme;
use crate::view_model::{AnnotationView, MapScene, UiAction, ViewModel};
use cg_core::chinese::{ui_text, ChineseScript};
use cg_core::Cell;
use cg_guide::{AnnotationKind, CoordinatePrecision, GatheringSkill};
use eframe::egui::{
    self, pos2, vec2, Color32, Id, Pos2, RichText, Sense, Shape, Stroke, TextureHandle,
    TextureOptions, ViewportBuilder, ViewportId,
};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageDialogMode {
    Export,
    Import,
}

struct AnnotationDraft {
    id: Option<String>,
    map_key: String,
    kind: AnnotationKind,
    cell: Cell,
    name: String,
    note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LibraryNavigation {
    PickStart,
    PickEnd { start: Cell },
}

struct LibraryRoute {
    path: Vec<Cell>,
    uses_unknown: bool,
    approximate: bool,
}

pub struct MapLibraryUi {
    query: String,
    zoom: f32,
    center: Pos2,
    scene_key: Option<String>,
    texture: Option<(u64, TextureHandle)>,
    blink_epoch: Instant,
    gathering_icons: GatheringIconCache,
    selected_marker: Option<String>,
    package_dialog: Option<PackageDialogMode>,
    package_path: String,
    annotation_mode: bool,
    selected_annotation: Option<String>,
    annotation_draft: Option<AnnotationDraft>,
    annotation_confirm_delete: Option<String>,
    library_navigation: Option<LibraryNavigation>,
    library_route: Option<LibraryRoute>,
}

impl Default for MapLibraryUi {
    fn default() -> Self {
        Self {
            query: String::new(),
            zoom: 1.0,
            center: Pos2::ZERO,
            scene_key: None,
            texture: None,
            blink_epoch: Instant::now(),
            gathering_icons: GatheringIconCache::default(),
            selected_marker: None,
            package_dialog: None,
            package_path: String::new(),
            annotation_mode: false,
            selected_annotation: None,
            annotation_draft: None,
            annotation_confirm_delete: None,
            library_navigation: None,
            library_route: None,
        }
    }
}

impl MapLibraryUi {
    pub fn show(&mut self, root_ui: &mut egui::Ui, view: &ViewModel, actions: &mut Vec<UiAction>) {
        if !view.library.open {
            return;
        }
        let ctx = root_ui.ctx().clone();
        ctx.show_viewport_immediate(
            ViewportId::from_hash_of("heimowan-map-library"),
            ViewportBuilder::default()
                .with_title(match view.chinese_script {
                    ChineseScript::Traditional => "黑魔丸地圖庫",
                    ChineseScript::Simplified => "黑魔丸地图库",
                })
                .with_inner_size([1120.0, 760.0])
                .with_min_inner_size([780.0, 540.0]),
            |ui, _class| {
                if ui.input(|input| input.viewport().close_requested()) {
                    actions.push(UiAction::CloseLibrary);
                    return;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape))
                    && self.package_dialog.is_none()
                    && self.annotation_draft.is_none()
                    && (self.library_navigation.is_some() || self.library_route.is_some())
                {
                    self.clear_library_navigation();
                }
                let theme = Theme::for_dark_mode(view.dark_mode);
                self.top(ui, view, &theme, actions);
                self.results(ui, view, &theme, actions);
                self.marker_panel(ui, view, &theme, actions);
                self.map(ui, view, &theme, actions);
                self.show_package_dialog(ui.ctx(), view, &theme, actions);
                self.show_annotation_dialog(ui.ctx(), view, &theme, actions);
                if self.selected_marker.is_some() {
                    ui.ctx().request_repaint_after(Duration::from_millis(50));
                }
            },
        );
    }

    fn t(&self, text: &str, script: ChineseScript) -> String {
        ui_text(text, script)
    }

    fn select_marker(&mut self, key: &str, cell: Pos2) {
        self.selected_marker = Some(key.to_owned());
        self.selected_annotation = None;
        if self.zoom > 1.001 {
            self.center = cell;
        }
    }

    fn select_annotation(&mut self, id: &str, cell: Pos2) {
        self.selected_annotation = Some(id.to_owned());
        self.selected_marker = None;
        if self.zoom > 1.001 {
            self.center = cell;
        }
    }

    fn start_library_navigation(&mut self) {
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
                    ui.separator();
                    ui.label(
                        RichText::new(self.t("固定地形 · 不需要连接游戏", view.chinese_script))
                            .size(14.0)
                            .color(secondary_color(theme)),
                    );
                    ui.separator();
                    ui.label(
                        RichText::new(self.t("采集图层", view.chinese_script))
                            .size(14.0)
                            .color(secondary_color(theme)),
                    );
                    for (filter, label) in [
                        (None, "全部"),
                        (Some(GatheringSkill::Mining), "挖掘"),
                        (Some(GatheringSkill::Hunting), "狩猎"),
                        (Some(GatheringSkill::Logging), "伐木"),
                        (Some(GatheringSkill::Cutting), "剪取"),
                    ] {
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
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button(self.t("关闭", view.chinese_script)).clicked() {
                            actions.push(UiAction::CloseLibrary);
                        }
                        if ui
                            .button(self.t("导出地图包", view.chinese_script))
                            .on_hover_text(self.t(
                                "一次导出本机全部非迷宫地图，包括游戏内尚未走过的固定地图",
                                view.chinese_script,
                            ))
                            .clicked()
                        {
                            self.package_path = default_export_path();
                            self.package_dialog = Some(PackageDialogMode::Export);
                        }
                        if ui
                            .button(self.t("导入地图包", view.chinese_script))
                            .on_hover_text(
                                self.t("导入其他人分享的地图绑定与地形文件", view.chinese_script),
                            )
                            .clicked()
                        {
                            self.package_path.clear();
                            self.package_dialog = Some(PackageDialogMode::Import);
                        }
                    });
                });
            });
    }

    fn results(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        egui::Panel::left("map-library-results")
            .exact_size(308.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(12.0))
            .show(ui, |ui| {
                ui.heading(self.t("查找地图", view.chinese_script));
                ui.label(secondary_text(
                    theme,
                    self.t(
                        "输入名称、别名、编号、地方、采集物或玩家标注",
                        view.chinese_script,
                    ),
                ));
                ui.add_space(4.0);
                let hint = self.t("例如：盖雷布伦森林、鐵、神秘商人", view.chinese_script);
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(hint)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    actions.push(UiAction::SearchLibrary(self.query.clone()));
                }
                ui.add_space(7.0);
                if let Some(message) = &view.library.message {
                    ui.label(RichText::new(message).color(theme.route_unknown));
                    ui.add_space(4.0);
                }
                if let Some(status) = &view.library.package_status {
                    ui.label(RichText::new(status).size(14.0).color(theme.accent));
                    ui.add_space(4.0);
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let selected_id = view
                            .library
                            .selected
                            .as_ref()
                            .map(|selected| selected.id.as_str());
                        for result in &view.library.results {
                            let selected = selected_id == Some(result.id.as_str());
                            let mut detail =
                                if result.category.is_empty() && result.region.is_empty() {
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
                                detail.push_str(&format!(
                                    " · {}",
                                    self.t("本机未找到", view.chinese_script)
                                ));
                            }
                            let label = if detail.is_empty() {
                                result.name.clone()
                            } else {
                                format!("{}\n{}", result.name, detail)
                            };
                            let response = ui.add_sized(
                                [
                                    ui.available_width(),
                                    if result.annotation_matches.is_empty() {
                                        58.0
                                    } else {
                                        70.0
                                    },
                                ],
                                egui::Button::new(RichText::new(label).color(
                                    if result.available {
                                        theme.text
                                    } else {
                                        secondary_color(theme)
                                    },
                                ))
                                .selected(selected),
                            );
                            if response.clicked() {
                                actions.push(UiAction::OpenLibraryMap(result.id.clone()));
                            }
                        }
                        if view.library.results.is_empty() {
                            ui.label(secondary_text(
                                theme,
                                self.t("没有匹配的固定地图", view.chinese_script),
                            ));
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
        egui::Panel::right("map-library-markers")
            .exact_size(258.0)
            .resizable(false)
            .frame(egui::Frame::new().fill(theme.panel).inner_margin(12.0))
            .show(ui, |ui| {
                ui.heading(self.t("地图资料", view.chinese_script));
                let Some(selected) = &view.library.selected else {
                    ui.label(secondary_text(
                        theme,
                        self.t("从左侧选择地图", view.chinese_script),
                    ));
                    return;
                };
                ui.label(RichText::new(&selected.name).strong().size(17.0));
                ui.label(secondary_text(
                    theme,
                    format!(
                        "{} · {}",
                        selected.category,
                        self.t("固定地图", view.chinese_script)
                    ),
                ));
                ui.separator();
                ui.label(secondary_text(
                    theme,
                    format!(
                        "{} {} · {} {}",
                        selected.scene.stairs.len(),
                        self.t("楼梯 / 出口", view.chinese_script),
                        selected.scene.teleports.len(),
                        self.t("传送点", view.chinese_script)
                    ),
                ));
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new(self.t("玩家标注", view.chinese_script)).strong());
                    if ui
                        .button(self.t(
                            if self.annotation_mode {
                                "取消标注"
                            } else {
                                "＋ 添加标注"
                            },
                            view.chinese_script,
                        ))
                        .clicked()
                    {
                        self.annotation_mode = !self.annotation_mode;
                        self.selected_annotation = None;
                        if self.annotation_mode {
                            self.clear_library_navigation();
                        }
                    }
                });
                if self.annotation_mode {
                    ui.label(
                        RichText::new(self.t("请在地图上点击要标注的格子", view.chinese_script))
                            .size(14.0)
                            .color(theme.accent),
                    );
                } else if selected.annotations.is_empty() {
                    ui.label(secondary_text(
                        theme,
                        self.t("这张地图还没有玩家标注", view.chinese_script),
                    ));
                }
                if !selected.annotations.is_empty() {
                    let annotation_height = annotation_list_height(ui.available_height());
                    egui::ScrollArea::vertical()
                        .id_salt("map-annotations-scroll")
                        .min_scrolled_height(annotation_height)
                        .max_height(annotation_height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for annotation in &selected.annotations {
                                let is_selected = self.selected_annotation.as_deref()
                                    == Some(annotation.id.as_str());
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
                                    theme,
                                );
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
                                            self.annotation_draft = Some(AnnotationDraft {
                                                id: Some(annotation.id.clone()),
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
                                        if ui
                                            .small_button(self.t(
                                                if confirming { "确认删除" } else { "删除" },
                                                view.chinese_script,
                                            ))
                                            .clicked()
                                        {
                                            if confirming {
                                                actions.push(UiAction::DeleteAnnotation(
                                                    annotation.id.clone(),
                                                ));
                                                self.selected_annotation = None;
                                                self.annotation_confirm_delete = None;
                                            } else {
                                                self.annotation_confirm_delete =
                                                    Some(annotation.id.clone());
                                            }
                                        }
                                    });
                                    ui.separator();
                                }
                            }
                        });
                }
                ui.separator();
                ui.label(RichText::new(self.t("采集物", view.chinese_script)).strong());
                if !view.gathering_visible {
                    ui.label(secondary_text(
                        theme,
                        self.t("设置中的“显示采集坐标”已关闭。", view.chinese_script),
                    ));
                } else if selected.scene.gathering.is_empty() {
                    ui.label(secondary_text(
                        theme,
                        self.t("这张地图当前没有匹配的采集图标。", view.chinese_script),
                    ));
                } else {
                    ui.label(secondary_text(
                        theme,
                        self.t("点击采集物，在地图上高亮对应坐标", view.chinese_script),
                    ));
                }
                ui.add_space(3.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for point in &selected.scene.gathering {
                            let precision = match point.precision {
                                CoordinatePrecision::Exact => String::new(),
                                CoordinatePrecision::Nearby => self.t("附近", view.chinese_script),
                                CoordinatePrecision::Area => self.t("范围", view.chinese_script),
                            };
                            let is_selected =
                                self.selected_marker.as_deref() == Some(point.key.as_str());
                            let color =
                                Color32::from_rgb(point.color[0], point.color[1], point.color[2]);
                            let label = format!(
                                "◆ {}  {} ({},{}) {}",
                                point.name,
                                self.t(&format!("Lv.{}", point.level), view.chinese_script),
                                point.cell.east,
                                point.cell.south,
                                precision
                            );
                            let response =
                                styled_list_button(ui, &label, color, 30.0, is_selected, theme)
                                    .on_hover_text(
                                        self.t("点击在地图上高亮这个坐标", view.chinese_script),
                                    );
                            if response.clicked() {
                                self.select_marker(
                                    &point.key,
                                    pos2(
                                        point.cell.east as f32 + 0.5,
                                        point.cell.south as f32 + 0.5,
                                    ),
                                );
                            }
                            if !point.note.is_empty() {
                                ui.label(secondary_text(theme, format!("  {}", point.note)));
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
                if self
                    .selected_marker
                    .as_deref()
                    .is_some_and(|key| !scene.gathering.iter().any(|point| point.key == key))
                {
                    self.selected_marker = None;
                }
                if self.selected_annotation.as_deref().is_some_and(|id| {
                    !selected
                        .annotations
                        .iter()
                        .any(|annotation| annotation.id == id)
                }) {
                    self.selected_annotation = None;
                    self.annotation_confirm_delete = None;
                }
                ui.horizontal(|ui| {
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
                    if ui
                        .selectable_label(
                            self.library_navigation.is_some(),
                            self.t("导航", view.chinese_script),
                        )
                        .on_hover_text(self.t(
                            "在地图上依次点击起点和终点，查看离线路线",
                            view.chinese_script,
                        ))
                        .clicked()
                    {
                        self.start_library_navigation();
                    }
                    if (self.library_navigation.is_some() || self.library_route.is_some())
                        && ui.button(self.t("清除路线", view.chinese_script)).clicked()
                    {
                        self.clear_library_navigation();
                    }
                    ui.label(
                        RichText::new(self.t("滚轮缩放 · 拖动平移", view.chinese_script))
                            .size(14.5)
                            .color(secondary_color(theme)),
                    );
                });
                if self.library_navigation.is_some() || self.library_route.is_some() {
                    let (status, color) = match &self.library_navigation {
                        Some(LibraryNavigation::PickStart) => (
                            self.t("导航：请在地图上点击起点", view.chinese_script),
                            theme.accent,
                        ),
                        Some(LibraryNavigation::PickEnd { start }) => (
                            self.t(
                                &format!("导航：起点 ({},{})，请点击终点", start.east, start.south),
                                view.chinese_script,
                            ),
                            theme.accent,
                        ),
                        None => {
                            let route = self.library_route.as_ref().unwrap();
                            if route.approximate {
                                (
                                    self.t(
                                        "未找到完整路线，红色虚线仅表示目标方向",
                                        view.chinese_script,
                                    ),
                                    theme.route_unknown,
                                )
                            } else {
                                (
                                    self.t(
                                        &format!(
                                            "离线路线：{} 步{}（仅供查看，不会控制游戏）",
                                            route.path.len().saturating_sub(1),
                                            if route.uses_unknown {
                                                " · 经过未探索区域"
                                            } else {
                                                ""
                                            }
                                        ),
                                        view.chinese_script,
                                    ),
                                    if route.uses_unknown {
                                        theme.route_unknown
                                    } else {
                                        theme.route
                                    },
                                )
                            }
                        }
                    };
                    ui.label(RichText::new(status).size(14.5).strong().color(color));
                }
                if !view.gathering_visible {
                    egui::Frame::new()
                        .fill(theme.panel)
                        .stroke(Stroke::new(1.0, theme.muted))
                        .inner_margin(7.0)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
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
                if (self.annotation_mode || self.library_navigation.is_some()) && response.hovered()
                {
                    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                }
                let painter = ui.painter_at(canvas);
                self.ensure_texture(&ctx, scene, &selected.id);
                let map_size = vec2(scene.pixels.width as f32, scene.pixels.height as f32);
                let map_center = pos2(map_size.x * 0.5, map_size.y * 0.5);
                let (base_cw, base_ch) = fit_isometric_cells(map_size, canvas.size());
                let mut cw = base_cw * self.zoom;
                let mut ch = base_ch * self.zoom;
                if response.hovered() {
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
                if response.dragged() {
                    self.center -= isometric_inverse(response.drag_delta(), cw, ch);
                }
                let origin = canvas.center() - isometric_raw(self.center.x, self.center.y, cw, ch);
                if let Some((_, texture)) = &self.texture {
                    let corners = [
                        (origin, pos2(0.0, 0.0)),
                        (
                            origin + isometric_raw(map_size.x, 0.0, cw, ch),
                            pos2(1.0, 0.0),
                        ),
                        (
                            origin + isometric_raw(map_size.x, map_size.y, cw, ch),
                            pos2(1.0, 1.0),
                        ),
                        (
                            origin + isometric_raw(0.0, map_size.y, cw, ch),
                            pos2(0.0, 1.0),
                        ),
                    ];
                    let mut mesh = egui::Mesh::with_texture(texture.id());
                    for (position, uv) in corners {
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: position,
                            uv,
                            color: Color32::WHITE,
                        });
                    }
                    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
                    painter.add(Shape::mesh(mesh));
                }
                let to_screen = |east: i32, south: i32| {
                    origin + isometric_raw(east as f32 + 0.5, south as f32 + 0.5, cw, ch)
                };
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
                        if route.uses_unknown || route.approximate {
                            for shape in
                                Shape::dashed_line(&points, Stroke::new(3.0, color), 9.0, 6.0)
                            {
                                painter.add(shape);
                            }
                        } else {
                            painter.add(Shape::line(points, Stroke::new(3.0, color)));
                        }
                    }
                }
                let clicked_cell = if response.clicked() {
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
                if self.annotation_mode {
                    if let Some(cell) = clicked_cell {
                        self.annotation_draft = Some(AnnotationDraft {
                            id: None,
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
                }
                for point in &scene.stairs {
                    let center = to_screen(point.cell.east, point.cell.south);
                    painter.circle_filled(center, 5.0, theme.selection);
                    painter.circle_stroke(center, 6.5, Stroke::new(1.5, Color32::BLACK));
                }
                for cell in &scene.teleports {
                    painter.circle_filled(to_screen(cell.east, cell.south), 5.5, theme.teleport);
                }
                for point in &scene.gathering {
                    let icon_texture = point.icon_path.as_deref().and_then(|path| {
                        self.gathering_icons
                            .texture(&ctx, path)
                            .map(|texture| texture.id())
                    });
                    paint_gathering_icon(
                        &painter,
                        to_screen(point.cell.east, point.cell.south),
                        point,
                        self.selected_marker.as_deref() == Some(point.key.as_str()),
                        self.blink_epoch.elapsed().as_millis() / 420,
                        icon_texture,
                    );
                }
                if let Some(point) = self.selected_marker.as_deref().and_then(|key| {
                    scene
                        .gathering
                        .iter()
                        .find(|point| point.key.as_str() == key)
                }) {
                    let center = to_screen(point.cell.east, point.cell.south);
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
                for annotation in &selected.annotations {
                    let center = to_screen(annotation.cell.east, annotation.cell.south);
                    paint_annotation_marker(
                        &painter,
                        center,
                        annotation,
                        self.selected_annotation.as_deref() == Some(annotation.id.as_str()),
                    );
                }
                if let Some(annotation) = self
                    .selected_annotation
                    .as_deref()
                    .and_then(|id| selected.annotations.iter().find(|item| item.id == id))
                {
                    let center = to_screen(annotation.cell.east, annotation.cell.south);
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
                if let Some(cursor) = response.hover_pos() {
                    let hovering_annotation = selected.annotations.iter().find(|annotation| {
                        to_screen(annotation.cell.east, annotation.cell.south).distance(cursor)
                            <= 18.0
                    });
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
                                "{} · {}\n东 {}, 南 {}\n{}：{}",
                                annotation_kind_label(annotation.kind, view.chinese_script),
                                annotation.name,
                                annotation.cell.east,
                                annotation.cell.south,
                                self.t("备注", view.chinese_script),
                                if annotation.note.is_empty() {
                                    self.t("无", view.chinese_script)
                                } else {
                                    annotation.note.clone()
                                }
                            )
                        } else {
                            self.t(&format!("东 {}, 南 {}", east, south), view.chinese_script)
                        };
                        let galley = painter.layout(
                            text,
                            egui::FontId::proportional(13.0),
                            theme.text,
                            280.0,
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
            self.selected_annotation = None;
            self.annotation_mode = false;
            self.annotation_draft = None;
            self.annotation_confirm_delete = None;
            self.library_navigation = None;
            self.library_route = None;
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

    fn show_package_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(mode) = self.package_dialog else {
            return;
        };
        let export = mode == PackageDialogMode::Export;
        let title = self.t(
            if export {
                "导出地图包"
            } else {
                "导入地图包"
            },
            view.chinese_script,
        );
        egui::Window::new(title)
            .id(Id::new("map-package-dialog"))
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(
                    secondary_text(
                        theme,
                        self.t(
                        if export {
                            "将创建地图包目录，内含 manifest.json 和 maps 文件夹。一次导出本机全部非迷宫地图，包括游戏 map\\0 中尚未走过的固定地图；动态迷宫全部排除。可整个文件夹复制或压缩后分享。"
                        } else {
                            "输入地图包目录，里面应有 manifest.json 和 maps 文件夹。地图只导入工具缓存，不修改游戏目录。"
                        },
                        view.chinese_script,
                        ),
                    ),
                );
                ui.add_space(6.0);
                let path_hint = self.t(
                    if export {
                        "导出目录路径"
                    } else {
                        "地图包目录路径"
                    },
                    view.chinese_script,
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.package_path)
                        .hint_text(path_hint)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(self.t("取消", view.chinese_script)).clicked() {
                        self.package_dialog = None;
                    }
                    if ui
                        .button(self.t(
                            if export {
                                "开始导出"
                            } else {
                                "开始导入"
                            },
                            view.chinese_script,
                        ))
                        .clicked()
                    {
                        let path = self.package_path.trim().to_owned();
                        if !path.is_empty() {
                            actions.push(if export {
                                UiAction::ExportMapPackage(path)
                            } else {
                                UiAction::ImportMapPackage(path)
                            });
                            self.package_dialog = None;
                        }
                    }
                });
            });
    }

    fn show_annotation_dialog(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let Some(editing) = self
            .annotation_draft
            .as_ref()
            .map(|draft| draft.id.is_some())
        else {
            return;
        };
        let mut pending_action = None;
        let mut cancel = false;
        let title = self.t(
            if editing {
                "编辑玩家标注"
            } else {
                "添加玩家标注"
            },
            view.chinese_script,
        );
        let coordinate_label = self.t("标注坐标", view.chinese_script);
        let kind_heading = self.t("标注类型", view.chinese_script);
        let name_heading = self.t("名称", view.chinese_script);
        let name_hint = self.t(
            "例如：任务 NPC、铁矿、1 等怪物、隐藏事件",
            view.chinese_script,
        );
        let note_heading = self.t("备注", view.chinese_script);
        let note_hint = self.t(
            "可选：出现条件、携带物品、对话选项、注意事项",
            view.chinese_script,
        );
        let cancel_label = self.t("取消", view.chinese_script);
        let save_label = self.t("保存标注", view.chinese_script);
        let privacy_label = self.t("标注只保存在本机，不会上传。", view.chinese_script);
        egui::Window::new(title)
            .id(Id::new("map-annotation-dialog"))
            .collapsible(false)
            .resizable(false)
            .default_width(440.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let Some(draft) = self.annotation_draft.as_mut() else {
                    return;
                };
                ui.label(format!(
                    "{} ({},{})",
                    coordinate_label, draft.cell.east, draft.cell.south
                ));
                ui.add_space(5.0);
                ui.label(RichText::new(&kind_heading).strong());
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
                ui.add_space(6.0);
                ui.label(RichText::new(&name_heading).strong());
                ui.add(
                    egui::TextEdit::singleline(&mut draft.name)
                        .hint_text(&name_hint)
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(&note_heading).strong());
                ui.add(
                    egui::TextEdit::multiline(&mut draft.note)
                        .hint_text(&note_hint)
                        .desired_width(f32::INFINITY)
                        .desired_rows(3),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
                                map_key: draft.map_key.clone(),
                                kind: draft.kind,
                                cell: draft.cell,
                                name: draft.name.trim().to_owned(),
                                note: draft.note.trim().to_owned(),
                            }
                        });
                    }
                });
                ui.label(
                    RichText::new(&privacy_label)
                        .size(13.0)
                        .color(secondary_color(theme)),
                );
            });
        if let Some(action) = pending_action {
            actions.push(action);
            self.annotation_draft = None;
        } else if cancel {
            self.annotation_draft = None;
        }
    }
}

fn default_export_path() -> String {
    let base = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .and_then(|profile| {
            let documents = profile.join("Documents");
            documents.is_dir().then_some(documents)
        })
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    base.join("HeimowanMapExports")
        .join(format!("map-pack-{seconds}.heimowan-map"))
        .display()
        .to_string()
}

pub(crate) fn annotation_kind_label(kind: AnnotationKind, script: ChineseScript) -> String {
    ui_text(
        match kind {
            AnnotationKind::Npc => "NPC 标注",
            AnnotationKind::Gathering => "采集标注",
            AnnotationKind::LevelOneMonster => "1 等怪物",
            AnnotationKind::SpecialEvent => "特殊事件",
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

pub(crate) fn annotation_glyph(kind: AnnotationKind) -> &'static str {
    match kind {
        AnnotationKind::Npc => "N",
        AnnotationKind::Gathering => "G",
        AnnotationKind::LevelOneMonster => "1",
        AnnotationKind::SpecialEvent => "!",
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
