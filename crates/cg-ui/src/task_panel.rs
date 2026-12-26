use crate::app::paint_dropdown_arrow;
use crate::map_view::paint_text_block;
use crate::theme::Theme;
use crate::view_model::{
    TaskDetailView, TaskEditorView, TaskImportConflictView, TaskStepState, TaskStepView,
    TaskTargetView, TaskView, UiAction, ViewModel,
};
use cg_core::chinese::ChineseScript;
use cg_core::Cell;
use cg_tasks::{
    TaskBranch, TaskDraft, TaskMapRef, TaskSource, TaskStep, TaskTarget, TaskTargetKind,
};
use eframe::egui::{self, Color32, Id, RichText, Stroke};

struct EditableTask {
    title: String,
    summary: String,
    url: String,
    original_source: TaskSource,
    steps: Vec<EditableStep>,
}

struct EditableStep {
    id: String,
    title: String,
    instruction: String,
    optional: bool,
    targets: Vec<EditableTarget>,
    branches: Vec<EditableBranch>,
}

struct EditableBranch {
    id: String,
    label: String,
    instruction: String,
    targets: Vec<EditableTarget>,
}

struct EditableTarget {
    id: String,
    label: String,
    note: String,
    kind: TaskTargetKind,
    map_id: String,
    map_name: String,
    coordinate: String,
}

#[derive(Clone)]
struct TargetLocator {
    step_id: String,
    branch_id: Option<String>,
    target_id: String,
}

struct MapPickerState {
    locator: TargetLocator,
    query: String,
    focus_pending: bool,
}

#[derive(Debug)]
#[allow(dead_code)]
struct TaskImportLayout {
    dialog: egui::Rect,
    content: egui::Rect,
    title: egui::Rect,
    explanation: egui::Rect,
    input: egui::Rect,
    footer: egui::Rect,
}

#[derive(Default)]
pub struct TaskPanelUi {
    import_open: bool,
    import_text: String,
    wiki_url: String,
    editor: Option<EditableTask>,
    editor_error: Option<String>,
    confirm_delete: Option<String>,
    confirm_restart: Option<String>,
    map_picker: Option<MapPickerState>,
}

impl TaskPanelUi {
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        let ctx = ui.ctx().clone();
        self.synchronize_editor(&view.tasks);
        egui::ScrollArea::vertical()
            .id_salt("task-dock-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| self.content(ui, view, theme, actions));
        let _ = self.import_window(&ctx, view, theme, actions);
    }

    fn synchronize_editor(&mut self, tasks: &TaskView) {
        if let Some(editor) = &tasks.editor {
            if self.editor.is_none() {
                self.editor = Some(EditableTask::from_view(editor));
                self.editor_error = None;
            }
        } else {
            self.editor = None;
            self.editor_error = None;
            self.map_picker = None;
        }
    }

    fn content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal(|ui| {
            ui.heading(self.t("任务攻略", view.chinese_script));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(self.t("关闭", view.chinese_script))
                    .clicked()
                {
                    actions.push(UiAction::SetTasksOpen(false));
                }
            });
        });
        ui.label(
            RichText::new(self.t(
                "任务保存在本机，进度不会进入分享明文。",
                view.chinese_script,
            ))
            .size(13.0)
            .color(theme.muted),
        );
        if let Some(message) = &view.tasks.message {
            ui.label(RichText::new(message).size(13.5).color(theme.accent));
        }
        if let Some(notice) = &view.tasks.pending_notice {
            egui::Frame::new()
                .fill(theme.surface)
                .inner_margin(7.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(notice).size(13.5).color(theme.route_unknown));
                    if ui
                        .button(self.t("前往待处理步骤", view.chinese_script))
                        .clicked()
                    {
                        actions.push(UiAction::ConfirmPendingTaskTarget);
                    }
                });
        }
        if !view.tasks.loading_issues.is_empty() {
            ui.collapsing(
                self.t("有任务文件需要检查", view.chinese_script),
                |ui| {
                    for issue in &view.tasks.loading_issues {
                        ui.label(RichText::new(issue).size(12.5).color(theme.route_unknown));
                    }
                    ui.label(
                        RichText::new(format!(
                            "{}：{}",
                            self.t("任务文件夹", view.chinese_script),
                            view.tasks.library_dir
                        ))
                        .size(12.5)
                        .color(theme.muted),
                    );
                },
            );
        }
        ui.separator();
        if let Some(editor) = view.tasks.editor.clone() {
            self.editor_content(ui, view, theme, actions, &editor);
        } else if let Some(conflict) = &view.tasks.import_conflict {
            self.conflict_content(ui, view, theme, actions, conflict);
        } else {
            self.library_content(ui, view, theme, actions);
        }
    }

    fn library_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(self.t("＋ 新建", view.chinese_script)).clicked() {
                actions.push(UiAction::NewTask);
            }
            if ui
                .add_enabled(
                    !view.tasks.wiki_loading,
                    egui::Button::new(self.t("Wiki 链接", view.chinese_script)),
                )
                .clicked()
            {
                self.import_open = true;
            }
            if ui.button(self.t("粘贴明文", view.chinese_script)).clicked() {
                self.import_text.clear();
                self.import_open = true;
            }
            if ui
                .button(self.t("打开任务文件夹", view.chinese_script))
                .on_hover_text(self.t(
                    "每个任务以任务名保存为独立文件夹，可整体备份或复制",
                    view.chinese_script,
                ))
                .clicked()
            {
                actions.push(UiAction::OpenTaskLibraryFolder);
            }
        });
        ui.add_space(5.0);
        if view.tasks.items.is_empty() {
            ui.label(
                RichText::new(self.t(
                    "还没有任务方案。复制论坛里的分享明文即可导入，也可以手动新建。",
                    view.chinese_script,
                ))
                .color(theme.muted),
            );
            return;
        }
        for item in &view.tasks.items {
            ui.horizontal(|ui| {
                if ui
                    .selectable_label(item.pinned, self.t("固定", view.chinese_script))
                    .on_hover_text(self.t("固定后在实时地图显示当前步骤标记", view.chinese_script))
                    .clicked()
                {
                    actions.push(UiAction::PinTask(item.id.clone()));
                }
                if ui
                    .selectable_label(
                        view.tasks
                            .expanded
                            .as_ref()
                            .is_some_and(|task| task.id == item.id),
                        RichText::new(&item.title).strong(),
                    )
                    .clicked()
                {
                    if !item.pinned {
                        actions.push(UiAction::PinTask(item.id.clone()));
                    } else {
                        actions.push(UiAction::ExpandTask(item.id.clone()));
                    }
                }
                ui.label(
                    RichText::new(format!("{}/{}", item.completed, item.total))
                        .size(13.0)
                        .color(theme.muted),
                );
            });
            if !item.summary.is_empty() {
                ui.label(RichText::new(&item.summary).size(13.0).color(theme.muted));
            }
            ui.add_space(3.0);
        }
        if let Some(detail) = &view.tasks.expanded {
            ui.separator();
            self.detail_content(ui, view, theme, actions, detail);
        }
    }

    fn detail_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        detail: &TaskDetailView,
    ) {
        ui.heading(RichText::new(&detail.title).size(17.0));
        if !detail.summary.is_empty() {
            ui.label(RichText::new(&detail.summary).color(theme.muted));
        }
        if let Some(url) = &detail.source_url {
            ui.hyperlink_to(self.t("打开 Wiki 来源", view.chinese_script), url);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button(self.t("编辑", view.chinese_script))
                .clicked()
            {
                actions.push(UiAction::EditTask(detail.id.clone()));
            }
            if ui
                .small_button(self.t("复制分享明文", view.chinese_script))
                .clicked()
            {
                ui.ctx().copy_text(detail.share_text.clone());
            }
            let restarting = self.confirm_restart.as_deref() == Some(detail.id.as_str());
            if ui
                .small_button(self.t(
                    if restarting {
                        "确认重新开始"
                    } else {
                        "重新开始"
                    },
                    view.chinese_script,
                ))
                .clicked()
            {
                if restarting {
                    actions.push(UiAction::RestartTask(detail.id.clone()));
                    self.confirm_restart = None;
                } else {
                    self.confirm_restart = Some(detail.id.clone());
                }
            }
            let deleting = self.confirm_delete.as_deref() == Some(detail.id.as_str());
            if ui
                .small_button(self.t(
                    if deleting { "确认删除" } else { "删除" },
                    view.chinese_script,
                ))
                .clicked()
            {
                if deleting {
                    actions.push(UiAction::DeleteTask(detail.id.clone()));
                    self.confirm_delete = None;
                } else {
                    self.confirm_delete = Some(detail.id.clone());
                }
            }
        });
        ui.separator();
        for step in &detail.steps {
            self.step_content(ui, view, theme, actions, detail, step);
            ui.separator();
        }
    }

    fn step_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        detail: &TaskDetailView,
        step: &TaskStepView,
    ) {
        let color = match step.state {
            TaskStepState::Done => Color32::from_rgb(55, 150, 105),
            TaskStepState::Skipped => theme.muted,
            TaskStepState::Pending if step.current => theme.accent,
            TaskStepState::Pending => theme.text,
        };
        let title_repeats_instruction = title_repeats_instruction(&step.title, &step.instruction);
        let heading = if title_repeats_instruction {
            format!(
                "{}.{}{}",
                step.number,
                if step.optional { " 可选步骤" } else { "" },
                if step.current { " · 当前步骤" } else { "" }
            )
        } else {
            format!(
                "{}. {}{}{}",
                step.number,
                step.title,
                if step.optional { "（可选）" } else { "" },
                if step.current { " · 当前" } else { "" }
            )
        };
        if step.state == TaskStepState::Pending {
            if ui
                .selectable_label(step.current, RichText::new(heading).strong().color(color))
                .on_hover_text(self.t(
                    "设为当前步骤；固定任务的地图标记会跟随切换",
                    view.chinese_script,
                ))
                .clicked()
            {
                actions.push(UiAction::SelectTaskStep {
                    guide_id: detail.id.clone(),
                    step_id: step.id.clone(),
                });
                self.confirm_restart = None;
            }
        } else {
            ui.label(RichText::new(heading).strong().color(color));
        }
        self.inline_instruction(
            ui,
            view,
            theme,
            actions,
            &detail.id,
            &step.id,
            &step.instruction,
            &step.targets,
        );
        if !step.branches.is_empty() {
            ui.label(
                RichText::new(self.t("多分支：根据当前情况选择以下任一路径", view.chinese_script))
                    .size(13.0)
                    .color(theme.accent),
            );
            for branch in &step.branches {
                ui.group(|ui| {
                    ui.label(
                        RichText::new(format!("↳ {}", branch.label))
                            .strong()
                            .color(theme.accent),
                    );
                    self.inline_instruction(
                        ui,
                        view,
                        theme,
                        actions,
                        &detail.id,
                        &step.id,
                        &branch.instruction,
                        &branch.targets,
                    );
                });
            }
        }
        ui.horizontal_wrapped(|ui| match step.state {
            TaskStepState::Pending => {
                if ui.button(self.t("完成此步", view.chinese_script)).clicked() {
                    actions.push(UiAction::CompleteTaskStep {
                        guide_id: detail.id.clone(),
                        step_id: step.id.clone(),
                    });
                    self.confirm_restart = None;
                }
                if step.optional && ui.button(self.t("跳过", view.chinese_script)).clicked() {
                    actions.push(UiAction::SkipTaskStep {
                        guide_id: detail.id.clone(),
                        step_id: step.id.clone(),
                    });
                }
            }
            TaskStepState::Done | TaskStepState::Skipped => {
                ui.label(
                    RichText::new(self.t(
                        if step.state == TaskStepState::Done {
                            "已完成"
                        } else {
                            "已跳过"
                        },
                        view.chinese_script,
                    ))
                    .color(color),
                );
                if ui
                    .small_button(self.t("撤销", view.chinese_script))
                    .clicked()
                {
                    actions.push(UiAction::UndoTaskStep {
                        guide_id: detail.id.clone(),
                        step_id: step.id.clone(),
                    });
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn inline_instruction(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        guide_id: &str,
        step_id: &str,
        text: &str,
        targets: &[TaskTargetView],
    ) {
        let mut matched = vec![false; targets.len()];
        if !text.trim().is_empty() {
            let used =
                self.render_inline_text(ui, view, theme, actions, guide_id, step_id, text, targets);
            for index in used {
                matched[index] = true;
            }
        }
        // Coordinates from a table/source note are still shown as rich text rather than a
        // detached button row. If no source text contains the exact pair, append it in the
        // same inline style so manually created targets remain visible.
        for (index, target) in targets.iter().enumerate() {
            if matched[index] {
                continue;
            }
            let mut rendered_note = false;
            if !target.note.trim().is_empty() {
                let note = if target.note.contains(&target.label) {
                    target.note.clone()
                } else {
                    format!("{}：{}", target.label, target.note)
                };
                rendered_note = !self
                    .render_inline_text(
                        ui,
                        view,
                        theme,
                        actions,
                        guide_id,
                        step_id,
                        &note,
                        std::slice::from_ref(target),
                    )
                    .is_empty();
            }
            if !rendered_note {
                let fallback = match target.coordinate {
                    Some((east, south)) => format!(
                        "{} · {} ({},{})",
                        target.label, target.map_name, east, south
                    ),
                    None => format!(
                        "{} · {} · {}",
                        target.label,
                        target.map_name,
                        self.t("无法精确寻路", view.chinese_script)
                    ),
                };
                let _ = self.render_inline_text(
                    ui,
                    view,
                    theme,
                    actions,
                    guide_id,
                    step_id,
                    &fallback,
                    std::slice::from_ref(target),
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_inline_text(
        &self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        guide_id: &str,
        step_id: &str,
        text: &str,
        targets: &[TaskTargetView],
    ) -> Vec<usize> {
        let body_format = egui::TextFormat {
            font_id: egui::FontId::proportional(14.5),
            color: theme.text,
            ..Default::default()
        };
        let coordinate_format = egui::TextFormat {
            font_id: egui::FontId::proportional(14.5),
            color: theme.accent,
            background: Color32::from_rgba_unmultiplied(
                theme.accent.r(),
                theme.accent.g(),
                theme.accent.b(),
                34,
            ),
            underline: Stroke::new(1.2, theme.accent),
            ..Default::default()
        };
        let mut job = egui::text::LayoutJob::default();
        job.wrap.max_width = ui.available_width().max(120.0);
        let mut cursor = 0;
        let mut marks = Vec::<(usize, usize, usize)>::new();
        for (start, end, target_index) in inline_coordinate_marks(text, targets) {
            job.append(&text[cursor..start], 0.0, body_format.clone());
            job.append(&text[start..end], 0.0, coordinate_format.clone());
            let char_start = text[..start].chars().count();
            let char_end = char_start + text[start..end].chars().count();
            marks.push((char_start, char_end, target_index));
            cursor = end;
        }
        job.append(&text[cursor..], 0.0, body_format);
        let galley = ui.painter().layout_job(job);
        let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::click());
        ui.painter().galley(rect.min, galley.clone(), theme.text);
        let hit_at = |pointer: egui::Pos2| {
            let index = galley.cursor_from_pos(pointer - rect.min).index.0;
            marks
                .iter()
                .find(|(start, end, _)| index >= *start && index <= *end)
                .map(|(_, _, target_index)| *target_index)
        };
        if let Some(pointer) = response.hover_pos() {
            if let Some(index) = hit_at(pointer) {
                let target = &targets[index];
                let has_other_bound_map = target.map_id.is_some() && !target.is_current_map;
                let interactive = target.can_navigate || has_other_bound_map;
                if interactive {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let hint = if target.can_navigate {
                    self.t("当前地图包含这个坐标，点击开始寻路", view.chinese_script)
                } else if has_other_bound_map {
                    self.t(
                        "目标在其他地图：记住坐标并打开地图库查看",
                        view.chinese_script,
                    )
                } else {
                    self.t("当前地图不包含这个坐标，未开放寻路", view.chinese_script)
                };
                let response = response.on_hover_text(hint);
                if response.clicked() {
                    if target.can_navigate {
                        if let Some((east, south)) = target.coordinate {
                            actions.push(UiAction::NavigateTaskCoordinate {
                                guide_id: guide_id.to_owned(),
                                step_id: step_id.to_owned(),
                                target_id: target.id.clone(),
                                cell: Cell::new(east, south),
                            });
                        }
                    } else if has_other_bound_map {
                        actions.push(UiAction::OpenTaskTargetMap {
                            guide_id: guide_id.to_owned(),
                            step_id: step_id.to_owned(),
                            target_id: target.id.clone(),
                        });
                    }
                }
            }
        }
        marks.into_iter().map(|(_, _, index)| index).collect()
    }
    fn conflict_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        conflict: &TaskImportConflictView,
    ) {
        ui.heading(self.t("任务已经存在", view.chinese_script));
        ui.label(format!(
            "{}：{}",
            self.t("本机已有", view.chinese_script),
            conflict.existing_title
        ));
        ui.label(format!(
            "{}：{}",
            self.t("导入内容", view.chinese_script),
            conflict.incoming.title
        ));
        ui.label(
            RichText::new(if conflict.same_content {
                "内容看起来完全相同。"
            } else {
                "内容不同。更新只替换攻略，仍存在的步骤 ID 会保留完成状态；另存副本不会改变原任务。"
            })
            .color(theme.muted),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(self.t("另存为副本", view.chinese_script))
                .clicked()
            {
                actions.push(UiAction::ResolveTaskImport {
                    update_existing: false,
                });
            }
            if !conflict.same_content
                && ui
                    .button(self.t("更新已有任务", view.chinese_script))
                    .clicked()
            {
                actions.push(UiAction::ResolveTaskImport {
                    update_existing: true,
                });
            }
            if ui.button(self.t("取消", view.chinese_script)).clicked() {
                actions.push(UiAction::CancelTaskEditor);
            }
        });
    }

    fn editable_target_map_picker(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        locator: TargetLocator,
        target: &EditableTarget,
    ) {
        let selected_text = view
            .tasks
            .map_choices
            .iter()
            .find(|map| map.id == target.map_id)
            .map(|map| map.name.clone())
            .unwrap_or_else(|| {
                if target.map_name.trim().is_empty() {
                    "选择地图…".to_owned()
                } else {
                    format!("未绑定：{}", target.map_name.trim())
                }
            });
        let button = egui::Button::new(format!("{selected_text}    "))
            .min_size(egui::vec2(ui.available_width(), 28.0))
            .truncate();
        let response = ui
            .add(button)
            .on_hover_text(self.t("点击打开地图搜索面板", view.chinese_script));
        paint_dropdown_arrow(ui, response.rect, true, theme);
        if response.clicked() {
            self.map_picker = Some(MapPickerState {
                locator,
                query: String::new(),
                focus_pending: true,
            });
        }
        let id_text = if target.map_id.trim().is_empty() {
            "地图 ID：未绑定".to_owned()
        } else {
            format!("地图 ID：{}", target.map_id)
        };
        ui.add(
            egui::Label::new(
                RichText::new(id_text)
                    .monospace()
                    .size(12.0)
                    .color(theme.muted),
            )
            .wrap_mode(egui::TextWrapMode::Truncate),
        )
        .on_hover_text(&target.map_id);
    }
    fn editor_content(
        &mut self,
        ui: &mut egui::Ui,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
        editor_view: &TaskEditorView,
    ) {
        let Some(mut editor_owned) = self.editor.take() else {
            return;
        };
        let editor = &mut editor_owned;
        ui.heading(self.t(&editor_view.heading, view.chinese_script));
        ui.label(
            RichText::new(self.t(
                "确认后才会写入任务库；坐标填“东,南”，留空表示只显示文字。",
                view.chinese_script,
            ))
            .size(13.0)
            .color(theme.muted),
        );
        ui.label(self.t("任务名称", view.chinese_script));
        ui.text_edit_singleline(&mut editor.title);
        ui.label(self.t("简介", view.chinese_script));
        ui.text_edit_multiline(&mut editor.summary);
        ui.label(self.t("Wiki 来源（可选）", view.chinese_script));
        ui.text_edit_singleline(&mut editor.url);

        let mut remove_step = None;
        let mut move_step = None;
        for (index, step) in editor.steps.iter_mut().enumerate() {
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("第 {} 步", index + 1)).strong());
                    if ui.small_button("↑").clicked() && index > 0 {
                        move_step = Some((index, index - 1));
                    }
                    if ui.small_button("↓").clicked() {
                        move_step = Some((index, index + 1));
                    }
                    if ui
                        .small_button(self.t("删除步骤", view.chinese_script))
                        .clicked()
                    {
                        remove_step = Some(index);
                    }
                });
                ui.text_edit_singleline(&mut step.title);
                ui.text_edit_multiline(&mut step.instruction);
                ui.checkbox(&mut step.optional, self.t("可选步骤", view.chinese_script));
                let mut remove_target = None;
                let step_key = step.id.clone();
                for (target_index, target) in step.targets.iter_mut().enumerate() {
                    ui.group(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(format!(
                                "{} {}",
                                self.t("目标", view.chinese_script),
                                target_index + 1
                            ));
                            if ui
                                .small_button(self.t("删除", view.chinese_script))
                                .clicked()
                            {
                                remove_target = Some(target_index);
                            }
                        });
                        ui.text_edit_singleline(&mut target.label);
                        egui::ComboBox::from_id_salt((&step.id, &target.id, "kind"))
                            .selected_text(target_kind_label(target.kind, view.chinese_script))
                            .show_ui(ui, |ui| {
                                for kind in TaskTargetKind::ALL {
                                    ui.selectable_value(
                                        &mut target.kind,
                                        kind,
                                        target_kind_label(kind, view.chinese_script),
                                    );
                                }
                            });
                        self.editable_target_map_picker(
                            ui,
                            view,
                            theme,
                            TargetLocator {
                                step_id: step_key.clone(),
                                branch_id: None,
                                target_id: target.id.clone(),
                            },
                            target,
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut target.coordinate)
                                .hint_text("坐标：东,南"),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut target.note)
                                .hint_text("任务说明或备注"),
                        );
                    });
                }
                if let Some(target_index) = remove_target {
                    step.targets.remove(target_index);
                }
                if ui
                    .small_button(self.t("＋ 添加目标", view.chinese_script))
                    .clicked()
                {
                    let id = unique_edit_id("target:edit");
                    step.targets.push(EditableTarget {
                        id,
                        label: String::new(),
                        note: String::new(),
                        kind: TaskTargetKind::Location,
                        map_id: String::new(),
                        map_name: String::new(),
                        coordinate: String::new(),
                    });
                }
                if !step.branches.is_empty() {
                    ui.separator();
                    ui.label(
                        RichText::new(self.t("多分支路径（任选其一）", view.chinese_script))
                            .strong()
                            .color(theme.accent),
                    );
                    for branch in &mut step.branches {
                        ui.group(|ui| {
                            ui.horizontal(|ui| {
                                ui.label(self.t("分支", view.chinese_script));
                                ui.add(
                                    egui::TextEdit::singleline(&mut branch.label)
                                        .hint_text("例如 10a")
                                        .desired_width(72.0),
                                );
                            });
                            ui.add(
                                egui::TextEdit::multiline(&mut branch.instruction)
                                    .hint_text("分支步骤说明")
                                    .desired_rows(2)
                                    .desired_width(f32::INFINITY),
                            );
                            for target in &mut branch.targets {
                                ui.group(|ui| {
                                    ui.label(
                                        RichText::new(target.label.clone())
                                            .size(12.5)
                                            .color(theme.muted),
                                    );
                                    self.editable_target_map_picker(
                                        ui,
                                        view,
                                        theme,
                                        TargetLocator {
                                            step_id: step_key.clone(),
                                            branch_id: Some(branch.id.clone()),
                                            target_id: target.id.clone(),
                                        },
                                        target,
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut target.coordinate)
                                            .hint_text("坐标：东,南"),
                                    );
                                });
                            }
                        });
                    }
                }
            });
        }
        if let Some((from, to)) = move_step {
            if to < editor.steps.len() {
                editor.steps.swap(from, to);
            }
        }
        if let Some(index) = remove_step {
            editor.steps.remove(index);
        }
        if ui
            .button(self.t("＋ 添加步骤", view.chinese_script))
            .clicked()
        {
            let id = unique_edit_id("step:edit");
            editor.steps.push(EditableStep {
                id,
                title: String::new(),
                instruction: String::new(),
                optional: false,
                targets: Vec::new(),
                branches: Vec::new(),
            });
        }
        if let Some(error) = &self.editor_error {
            ui.label(RichText::new(error).color(theme.route_unknown));
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button(self.t("保存任务", view.chinese_script)).clicked() {
                match editor.as_draft() {
                    Ok(draft) => {
                        self.editor_error = None;
                        actions.push(UiAction::SaveTaskDraft(draft));
                    }
                    Err(error) => self.editor_error = Some(self.t(&error, view.chinese_script)),
                }
            }
            if ui.button(self.t("取消", view.chinese_script)).clicked() {
                actions.push(UiAction::CancelTaskEditor);
            }
        });
        let ctx = ui.ctx().clone();
        self.show_map_picker(&ctx, view, theme, editor);
        self.editor = Some(editor_owned);
    }

    fn show_map_picker(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        editor: &mut EditableTask,
    ) {
        if self.map_picker.is_none() {
            return;
        }
        let viewport = ctx.content_rect();
        let width = (viewport.width() - 32.0).clamp(320.0, 440.0);
        let height = (viewport.height() - 32.0).clamp(280.0, 440.0);
        let dialog = egui::Rect::from_center_size(viewport.center(), egui::vec2(width, height));
        let inner = dialog.shrink(12.0);
        let title = self.t("选择地图", view.chinese_script);
        let hint = self.t("搜索地图名称", view.chinese_script);
        let cancel_label = self.t("取消", view.chinese_script);
        let mut selected = None;
        let mut cancel = false;
        egui::Area::new(Id::new("task-map-picker-panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog.min)
            .default_size(dialog.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.painter().rect(
                    dialog,
                    7.0,
                    theme.panel,
                    egui::Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog);
                        paint_text_block(
                            ui,
                            &title,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            inner.width(),
                        );
                        ui.add_space(6.0);
                        let state = self.map_picker.as_mut().expect("map picker state exists");
                        let search = ui.add(
                            egui::TextEdit::singleline(&mut state.query)
                                .id_salt("task-map-search")
                                .hint_text(hint)
                                .desired_width(f32::INFINITY),
                        );
                        crate::focus_input_once(&search, &mut state.focus_pending);
                        ui.add_space(3.0);
                        let matching: Vec<_> = view
                            .tasks
                            .map_choices
                            .iter()
                            .filter(|map| map_choice_matches(map, &state.query))
                            .collect();
                        ui.label(
                            RichText::new(format!("找到 {} 张地图", matching.len()))
                                .size(12.5)
                                .color(theme.muted),
                        );
                        let list_height = (ui.available_height() - 66.0).clamp(80.0, 280.0);
                        egui::ScrollArea::vertical()
                            .id_salt("task-map-picker-results")
                            .max_height(list_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if matching.is_empty() {
                                    ui.label(
                                        RichText::new("没有匹配的已知地图").color(theme.muted),
                                    );
                                }
                                for map in matching {
                                    if ui
                                        .add_sized(
                                            [inner.width(), 27.0],
                                            egui::Button::new(&map.name).selected(false).truncate(),
                                        )
                                        .clicked()
                                    {
                                        selected = Some((map.id.clone(), map.name.clone()));
                                    }
                                }
                            });
                        ui.add_space(3.0);
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(cancel_label).clicked() {
                                    cancel = true;
                                }
                                if ui
                                    .button(self.t("暂不绑定地图", view.chinese_script))
                                    .clicked()
                                {
                                    selected = Some((String::new(), "待确认地图".to_owned()));
                                }
                            },
                        );
                    },
                );
            });
        let locator = self.map_picker.as_ref().map(|state| state.locator.clone());
        if let (Some(locator), Some((map_id, map_name))) = (locator, selected) {
            if let Some(target) = editable_target_mut(editor, &locator) {
                target.map_id = map_id;
                target.map_name = map_name;
            }
            self.map_picker = None;
        } else if cancel {
            self.map_picker = None;
        }
    }

    fn import_window(
        &mut self,
        ctx: &egui::Context,
        view: &ViewModel,
        theme: &Theme,
        actions: &mut Vec<UiAction>,
    ) -> Option<TaskImportLayout> {
        if !self.import_open {
            return None;
        }
        let viewport = ctx.content_rect();
        let dialog_width = (viewport.width() - 32.0).clamp(440.0, 600.0);
        let dialog_height = (viewport.height() - 32.0).clamp(300.0, 380.0);
        let dialog_rect = egui::Rect::from_center_size(
            viewport.center(),
            egui::vec2(dialog_width, dialog_height),
        );
        let inner_rect = dialog_rect.shrink(12.0);
        let content_rect = inner_rect.shrink2(egui::vec2(2.0, 0.0));
        let title_text = self.t("任务：Wiki 链接与明文导入", view.chinese_script);
        let explanation_text = self.t(
            "可直接粘贴论坛里的任务分享稿或 JSON 数据块；也支持水蓝魔力攻略 Wiki 的任务链接。",
            view.chinese_script,
        );
        let wiki_heading = self.t("水蓝魔力攻略 Wiki（Gamerch）任务链接", view.chinese_script);
        let url_hint = "https://gamerch.com/blue-cg/…";
        let parse_label = self.t("解析链接", view.chinese_script);
        let plain_heading = self.t("或者粘贴已经分享到论坛的任务明文", view.chinese_script);
        let file_label = self.t("选择明文文件…", view.chinese_script);
        let submit_label = self.t("解析并预览", view.chinese_script);
        let cancel_label = self.t("取消", view.chinese_script);
        let loading = view.tasks.wiki_loading;
        let mut submit = false;
        let mut submit_url = false;
        let mut choose_file = false;
        let mut cancel = false;

        let mut import_text = std::mem::take(&mut self.import_text);
        let mut wiki_url = std::mem::take(&mut self.wiki_url);
        let mut layout_result = None;
        egui::Area::new(Id::new("task-import-fixed"))
            .order(egui::Order::Foreground)
            .fixed_pos(dialog_rect.min)
            .default_size(dialog_rect.size())
            .constrain(false)
            .show(ctx, |ui| {
                ui.painter().rect(
                    dialog_rect,
                    7.0,
                    theme.panel,
                    egui::Stroke::new(1.0, theme.muted),
                    egui::StrokeKind::Inside,
                );
                let content = ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(content_rect)
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    |ui| {
                        ui.set_clip_rect(dialog_rect);
                        let text_width = content_rect.width();
                        let title = paint_text_block(
                            ui,
                            &title_text,
                            egui::FontId::proportional(18.0),
                            theme.accent,
                            text_width,
                        );
                        ui.add_space(5.0);
                        let explanation = paint_text_block(
                            ui,
                            &explanation_text,
                            egui::FontId::proportional(14.0),
                            theme.muted,
                            text_width,
                        );
                        ui.add_space(4.0);
                        if loading {
                            paint_text_block(
                                ui,
                                "正在读取 Wiki 页面，可以继续操作地图或关闭窗口…",
                                egui::FontId::proportional(14.0),
                                theme.accent,
                                text_width,
                            );
                            ui.add_space(3.0);
                        }
                        paint_text_block(
                            ui,
                            &wiki_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        let parse_width = 88.0;
                        ui.allocate_ui_with_layout(
                            egui::vec2(content_rect.width(), 28.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                let input_width =
                                    (ui.available_width() - parse_width - 6.0).max(120.0);
                                ui.add_enabled(
                                    !loading,
                                    egui::TextEdit::singleline(&mut wiki_url)
                                        .hint_text(url_hint)
                                        .desired_width(input_width),
                                );
                                if ui
                                    .add_enabled(
                                        !loading && wiki_url.trim().starts_with("http"),
                                        egui::Button::new(&parse_label)
                                            .min_size(egui::vec2(parse_width, 26.0)),
                                    )
                                    .clicked()
                                {
                                    submit_url = true;
                                }
                            },
                        );
                        ui.separator();
                        paint_text_block(
                            ui,
                            &plain_heading,
                            egui::FontId::proportional(14.5),
                            theme.text,
                            text_width,
                        );
                        ui.add_space(2.0);
                        let input_height = (ui.available_height() - 34.0).clamp(84.0, 190.0);
                        let desired_rows = (input_height / 18.0).ceil().max(4.0) as usize;
                        let input = egui::ScrollArea::vertical()
                            .id_salt("task-import-text-scroll")
                            .min_scrolled_height(input_height)
                            .max_height(input_height)
                            .max_width(content_rect.width())
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut import_text)
                                        .code_editor()
                                        .hint_text("在这里粘贴任务分享明文或 JSON…")
                                        .desired_rows(desired_rows)
                                        .desired_width((content_rect.width() - 16.0).max(200.0)),
                                );
                            });
                        ui.add_space(4.0);
                        let footer = ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 26.0),
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if ui.button(&cancel_label).clicked() {
                                    cancel = true;
                                }
                                if ui
                                    .add_enabled(
                                        !import_text.trim().is_empty(),
                                        egui::Button::new(&submit_label),
                                    )
                                    .clicked()
                                {
                                    submit = true;
                                }
                                if ui.button(&file_label).clicked() {
                                    choose_file = true;
                                }
                            },
                        );
                        (
                            ui.min_rect(),
                            title,
                            explanation,
                            input.inner_rect,
                            footer.response.rect,
                        )
                    },
                );
                let (content, title, explanation, input, footer) = content.inner;
                layout_result = Some(TaskImportLayout {
                    dialog: dialog_rect,
                    content,
                    title,
                    explanation,
                    input,
                    footer,
                });
            });
        self.import_text = import_text;
        self.wiki_url = wiki_url;
        if choose_file {
            if let Some(path) = rfd::FileDialog::new()
                .set_title(self.t("选择任务分享明文", view.chinese_script))
                .add_filter(self.t("任务分享明文", view.chinese_script), &["md", "json"])
                .pick_file()
            {
                match std::fs::read_to_string(&path) {
                    Ok(text) if text.len() <= 2 * 1024 * 1024 => self.import_text = text,
                    Ok(_) => {
                        self.import_text = self.t(
                            "文件超过 2 MiB，不能作为任务分享明文。",
                            view.chinese_script,
                        )
                    }
                    Err(error) => {
                        self.import_text = format!("无法读取文件：{error}");
                    }
                }
            }
        }
        if submit && !self.import_text.trim().is_empty() {
            actions.push(UiAction::ImportTaskText(std::mem::take(
                &mut self.import_text,
            )));
            self.import_open = false;
        } else if submit_url && !self.wiki_url.trim().is_empty() {
            actions.push(UiAction::ImportWikiUrl(self.wiki_url.trim().to_owned()));
            self.wiki_url.clear();
            self.import_open = false;
        } else if cancel {
            self.import_open = false;
        }
        layout_result
    }
    fn t(&self, text: &str, script: ChineseScript) -> String {
        cg_core::chinese::ui_text(text, script)
    }
}

impl EditableTarget {
    fn from_task(target: &TaskTarget) -> Self {
        Self {
            id: target.id.clone(),
            label: target.label.clone(),
            note: target.note.clone(),
            kind: target.kind,
            map_id: target.map.map_id.clone().unwrap_or_default(),
            map_name: target.map.map_name.clone(),
            coordinate: target
                .cell
                .map(|cell| format!("{},{}", cell.east, cell.south))
                .unwrap_or_default(),
        }
    }

    fn as_task(&self) -> Result<TaskTarget, String> {
        let coordinate = self.coordinate.trim();
        let cell = if coordinate.is_empty() {
            None
        } else {
            let normalized = coordinate.replace('，', ",").replace([' ', ';'], ",");
            let parts: Vec<&str> = normalized
                .split(',')
                .filter(|part| !part.is_empty())
                .collect();
            if parts.len() != 2 {
                return Err("坐标请填写为“东,南”两个整数，或留空".to_owned());
            }
            let east = parts[0]
                .parse::<i32>()
                .map_err(|_| "横坐标不是整数".to_owned())?;
            let south = parts[1]
                .parse::<i32>()
                .map_err(|_| "纵坐标不是整数".to_owned())?;
            Some(Cell::new(east, south))
        };
        let map_id = (!self.map_id.trim().is_empty()).then(|| self.map_id.trim().to_owned());
        let map_name = if self.map_name.trim().is_empty() && map_id.is_none() {
            "待确认地图".to_owned()
        } else {
            self.map_name.trim().to_owned()
        };
        Ok(TaskTarget {
            id: self.id.clone(),
            label: self.label.trim().to_owned(),
            kind: self.kind,
            map: TaskMapRef {
                map_id,
                fallback_path: None,
                map_name,
            },
            cell,
            note: self.note.trim().to_owned(),
        })
    }
}

impl EditableTask {
    fn from_view(view: &TaskEditorView) -> Self {
        let draft = &view.draft;
        Self {
            title: draft.title.clone(),
            summary: draft.summary.clone(),
            url: draft.source.url.clone().unwrap_or_default(),
            original_source: draft.source.clone(),
            steps: draft
                .steps
                .iter()
                .map(|step| EditableStep {
                    id: step.id.clone(),
                    title: step.title.clone(),
                    instruction: step.instruction.clone(),
                    optional: step.optional,
                    targets: step.targets.iter().map(EditableTarget::from_task).collect(),
                    branches: step
                        .branches
                        .iter()
                        .map(|branch| EditableBranch {
                            id: branch.id.clone(),
                            label: branch.label.clone(),
                            instruction: branch.instruction.clone(),
                            targets: branch
                                .targets
                                .iter()
                                .map(EditableTarget::from_task)
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    fn as_draft(&self) -> Result<TaskDraft, String> {
        let mut source = self.original_source.clone();
        source.url = (!self.url.trim().is_empty()).then(|| self.url.trim().to_owned());
        let mut steps = Vec::new();
        for step in &self.steps {
            let targets = step
                .targets
                .iter()
                .map(EditableTarget::as_task)
                .collect::<Result<Vec<_>, _>>()?;
            let branches = step
                .branches
                .iter()
                .map(|branch| {
                    Ok(TaskBranch {
                        id: branch.id.clone(),
                        label: branch.label.trim().to_owned(),
                        instruction: branch.instruction.trim().to_owned(),
                        targets: branch
                            .targets
                            .iter()
                            .map(EditableTarget::as_task)
                            .collect::<Result<Vec<_>, String>>()?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?;
            steps.push(TaskStep {
                id: step.id.clone(),
                title: step.title.trim().to_owned(),
                instruction: step.instruction.trim().to_owned(),
                optional: step.optional,
                targets,
                branches,
            });
        }
        Ok(TaskDraft {
            title: self.title.trim().to_owned(),
            summary: self.summary.trim().to_owned(),
            source,
            steps,
        })
    }
}

fn inline_coordinate_marks(text: &str, targets: &[TaskTargetView]) -> Vec<(usize, usize, usize)> {
    use regex::Regex;
    use std::sync::OnceLock;
    static COORDINATE: OnceLock<Regex> = OnceLock::new();
    let pattern = COORDINATE.get_or_init(|| {
        Regex::new(r"[（(]\s*(\d{1,3})\s*[,，.．]\s*(\d{1,3})\s*[)）]")
            .expect("static inline coordinate regex")
    });
    pattern
        .captures_iter(text)
        .filter_map(|capture| {
            let whole = capture.get(0)?;
            let east = capture.get(1)?.as_str().parse::<i32>().ok()?;
            let south = capture.get(2)?.as_str().parse::<i32>().ok()?;
            let target_index = targets
                .iter()
                .enumerate()
                .filter(|(_, target)| target.coordinate == Some((east, south)))
                .min_by_key(|(_, target)| {
                    if target.can_navigate {
                        0
                    } else if !target.is_current_map {
                        1
                    } else {
                        2
                    }
                })
                .map(|(index, _)| index)?;
            Some((whole.start(), whole.end(), target_index))
        })
        .collect()
}

fn map_choice_matches(map: &crate::view_model::TaskMapChoiceView, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let simplified_query =
        cg_core::chinese::game_text(&query, ChineseScript::Simplified).to_lowercase();
    let simplified_name =
        cg_core::chinese::game_text(&map.name, ChineseScript::Simplified).to_lowercase();
    map.name.to_lowercase().contains(&query)
        || simplified_name.contains(&query)
        || simplified_name.contains(&simplified_query)
        || map.id.to_lowercase().contains(&query)
}

fn editable_target_mut<'a>(
    editor: &'a mut EditableTask,
    locator: &TargetLocator,
) -> Option<&'a mut EditableTarget> {
    let step = editor
        .steps
        .iter_mut()
        .find(|step| step.id == locator.step_id)?;
    if let Some(branch_id) = &locator.branch_id {
        step.branches
            .iter_mut()
            .find(|branch| &branch.id == branch_id)?
            .targets
            .iter_mut()
            .find(|target| target.id == locator.target_id)
    } else {
        step.targets
            .iter_mut()
            .find(|target| target.id == locator.target_id)
    }
}

fn title_repeats_instruction(title: &str, instruction: &str) -> bool {
    let title = title.trim();
    let instruction = instruction.trim();
    if title.is_empty() || instruction.is_empty() {
        return false;
    }
    let without_number = instruction
        .trim_start_matches(|character: char| {
            character.is_ascii_digit() || character.is_whitespace()
        })
        .trim_start_matches(['.', '．', '、'])
        .trim_start();
    let (title_core, truncated) = match title.strip_suffix('…') {
        Some(core) => (core.trim_end(), true),
        None => (title, false),
    };
    without_number == title || (truncated && without_number.starts_with(title_core))
}

fn unique_edit_id(prefix: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let epoch = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis())
        .unwrap_or(0);
    format!("{prefix}:{epoch}:{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn target_kind_label(kind: TaskTargetKind, script: ChineseScript) -> String {
    cg_core::chinese::ui_text(
        match kind {
            TaskTargetKind::Npc => "NPC",
            TaskTargetKind::Location => "地点",
            TaskTargetKind::Item => "物品",
            TaskTargetKind::Monster => "怪物",
            TaskTargetKind::Event => "事件",
        },
        script,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view_model::ViewModel;

    #[test]
    fn wiki_and_plaintext_import_dialog_stays_inside_small_main_windows() {
        for (width, height) in [(640.0, 500.0), (520.0, 360.0)] {
            let context = egui::Context::default();
            let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
            let theme = Theme::for_dark_mode(false);
            let view = ViewModel::default();
            let mut panel = TaskPanelUi {
                import_open: true,
                import_text: "任务明文\n".repeat(400),
                wiki_url: "https://gamerch.com/blue-cg/453619".into(),
                ..TaskPanelUi::default()
            };
            let mut layout = None;
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(viewport),
                    viewports: [(
                        egui::ViewportId::ROOT,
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
                let _ = context.run_ui(input, |ui| {
                    let ctx = ui.ctx().clone();
                    layout = panel.import_window(&ctx, &view, &theme, &mut Vec::new());
                });
            }
            let layout = layout.expect("task import dialog must be visible");
            assert!(layout.dialog.width() <= width - 31.0, "{layout:?}");
            assert!(layout.dialog.height() <= height - 31.0, "{layout:?}");
            assert!(layout.dialog.height() <= 380.5, "{layout:?}");
            assert!(
                viewport.contains_rect(layout.dialog.expand(0.5)),
                "{layout:?}"
            );
            let inner = layout.dialog.shrink(12.0);
            assert!(
                inner.expand(0.5).contains_rect(layout.content),
                "{layout:?}"
            );
            assert!(layout.title.max.y <= layout.explanation.min.y, "{layout:?}");
            assert!(layout.explanation.max.y < layout.input.min.y, "{layout:?}");
            assert!(layout.input.max.y <= layout.footer.min.y, "{layout:?}");
            assert!(layout.input.height() >= 83.5, "{layout:?}");
            assert!(
                layout.footer.min.y - layout.input.max.y <= 20.0,
                "input-to-button gap must stay compact: {layout:?}"
            );
            assert!(layout.footer.max.y <= inner.max.y + 0.5, "{layout:?}");
            assert!(inner.max.y - layout.footer.max.y <= 12.0, "{layout:?}");
        }
    }

    #[test]
    fn inline_coordinates_keep_original_characters_and_prefer_current_map_target() {
        let target = |id: &str, east, south, current| TaskTargetView {
            id: id.into(),
            label: id.into(),
            map_name: "地图".into(),
            coordinate: Some((east, south)),
            note: String::new(),
            map_id: Some("bluecg:map/0/1.dat".into()),
            is_current_map: current,
            can_navigate: current,
            pending_on_this_map: false,
            key: id.into(),
        };
        let targets = vec![
            target("other-map", 15, 8, false),
            target("current-map", 15, 8, true),
            target("second", 44, 24, true),
        ];
        let text = "先到(15,8)，再到（44，24），最后花费10,000G。";
        let marks = inline_coordinate_marks(text, &targets);
        assert_eq!(marks.len(), 2);
        assert_eq!(&text[marks[0].0..marks[0].1], "(15,8)");
        assert_eq!(marks[0].2, 1);
        assert_eq!(&text[marks[1].0..marks[1].1], "（44，24）");
        assert_eq!(marks[1].2, 2);
    }

    #[test]
    fn auto_generated_repeated_titles_are_collapsed_but_real_titles_remain() {
        assert!(title_repeats_instruction(
            "前往法蘭城(194,50)找桑佐",
            "1.前往法蘭城(194,50)找桑佐"
        ));
        assert!(title_repeats_instruction(
            "沿海岸行走北迴路線，進入普亞洞穴，向守衛詢問…",
            "2.沿海岸行走北迴路線，進入普亞洞穴，向守衛詢問後取得道具。"
        ));
        assert!(!title_repeats_instruction(
            "取得钥匙",
            "3.前往法蘭城与管理员对话"
        ));
    }

    #[test]
    fn map_picker_search_matches_simplified_and_traditional_names() {
        let map = crate::view_model::TaskMapChoiceView {
            id: "bluecg:map/0/1000.dat".into(),
            name: "法兰城".into(),
        };
        assert!(map_choice_matches(&map, "法蘭城"));
        assert!(map_choice_matches(&map, "法兰"));
        assert!(!map_choice_matches(&map, "盖雷布伦"));
    }

    #[test]
    fn map_search_panel_persists_while_its_search_field_is_used() {
        let context = egui::Context::default();
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 500.0));
        let theme = Theme::for_dark_mode(false);
        let mut view = ViewModel::default();
        view.tasks.map_choices = std::sync::Arc::new(vec![crate::view_model::TaskMapChoiceView {
            id: "bluecg:map/0/1000.dat".into(),
            name: "法兰城".into(),
        }]);
        let locator = TargetLocator {
            step_id: "step:1".into(),
            branch_id: None,
            target_id: "target:1".into(),
        };
        let mut panel = TaskPanelUi {
            map_picker: Some(MapPickerState {
                locator: locator.clone(),
                query: "法".into(),
                focus_pending: true,
            }),
            ..TaskPanelUi::default()
        };
        let mut editor = EditableTask {
            title: String::new(),
            summary: String::new(),
            url: String::new(),
            original_source: TaskSource::default(),
            steps: vec![EditableStep {
                id: "step:1".into(),
                title: String::new(),
                instruction: String::new(),
                optional: false,
                targets: vec![EditableTarget {
                    id: "target:1".into(),
                    label: String::new(),
                    note: String::new(),
                    kind: TaskTargetKind::Location,
                    map_id: String::new(),
                    map_name: "待确认地图".into(),
                    coordinate: String::new(),
                }],
                branches: Vec::new(),
            }],
        };
        for frame in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(viewport),
                viewports: [(
                    egui::ViewportId::ROOT,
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
            let output = context.run_ui(input, |ui| {
                panel.show_map_picker(ui.ctx(), &view, &theme, &mut editor);
            });
            if frame >= 2 {
                assert!(
                    !output
                        .platform_output
                        .ime
                        .unwrap()
                        .should_interrupt_composition
                );
            }
        }
        let state = panel
            .map_picker
            .as_ref()
            .expect("search panel must stay open");
        assert_eq!(state.locator.step_id, locator.step_id);
        assert_eq!(state.query, "法");
        assert!(!state.focus_pending);
    }
}
