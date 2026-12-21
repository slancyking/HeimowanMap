use cg_guide::AnnotationKind;
use cg_tasks::{
    parse_shared_task, render_share_markdown, DraftTaskGuide, TargetCandidate, TaskBranch,
    TaskDraft, TaskGuide, TaskLibrary, TaskLocalStore, TaskMapRef, TaskStep, TaskTarget,
    TaskTargetKind, WikiAdapterRegistry, WikiPage,
};
use cg_ui::view_model::{
    AnnotationView, TaskBranchView, TaskDetailView, TaskEditorView, TaskImportConflictView,
    TaskListItemView, TaskStepState, TaskStepView, TaskTargetView, TaskView,
};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};

const DEFAULT_OWNER: &str = "default";

struct EditSession {
    base_id: Option<String>,
    imported_id: Option<String>,
    draft: TaskDraft,
}

pub(crate) struct TaskState {
    library: TaskLibrary,
    local: TaskLocalStore,
    open: bool,
    editing: Option<EditSession>,
    conflict: Option<TaskGuide>,
    message: Option<String>,
    wiki_receiver: Option<Receiver<Result<WikiPage, String>>>,
    wiki_loading: bool,
}

#[derive(Clone, Debug)]
pub struct ResolvedTaskMap {
    pub id: String,
    pub path: String,
    pub name: String,
}

impl TaskState {
    pub fn load(data_dir: &Path) -> Self {
        let library = TaskLibrary::load(data_dir.join("task_library"));
        let local = TaskLocalStore::load(data_dir);
        let open = false;
        Self {
            library,
            local,
            open,
            editing: None,
            conflict: None,
            message: None,
            wiki_receiver: None,
            wiki_loading: false,
        }
    }

    /// Task data is portable: the executable folder is authoritative. If an earlier build
    /// already created task files under roaming app data, copy them once without writing to
    /// that legacy location again.
    pub fn load_portable(software_dir: &Path, legacy_app_data_dir: &Path) -> Self {
        let migration = migrate_legacy_task_data(legacy_app_data_dir, software_dir);
        let mut state = Self::load(software_dir);
        if let Err(error) = migration {
            state.message = Some(format!(
                "旧版 APPDATA 任务数据未能迁移到程序目录：{error}；新数据仍保存在程序目录"
            ));
        }
        state
    }

    pub fn set_open(&mut self, open: bool) {
        self.open = open;
    }

    pub fn ensure_library_dir(&self) -> std::io::Result<std::path::PathBuf> {
        std::fs::create_dir_all(self.library.root())?;
        Ok(self.library.root().to_path_buf())
    }

    pub fn note(&mut self, message: impl Into<String>) {
        self.message = Some(message.into());
    }

    pub fn new_task(&mut self) {
        self.editing = Some(EditSession {
            base_id: None,
            imported_id: None,
            draft: TaskDraft {
                title: String::new(),
                summary: String::new(),
                source: Default::default(),
                steps: Vec::new(),
            },
        });
        self.conflict = None;
        self.message = None;
    }

    pub fn edit_task(&mut self, id: &str) {
        match self.library.get(id) {
            Some(guide) => {
                self.editing = Some(EditSession {
                    base_id: Some(id.to_owned()),
                    imported_id: None,
                    draft: TaskDraft::from_guide(guide),
                });
                self.conflict = None;
                self.message = None;
            }
            None => self.message = Some("找不到要编辑的任务".to_owned()),
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing = None;
        self.conflict = None;
    }

    pub fn save_draft(&mut self, mut draft: TaskDraft, now: i64) {
        let result = if let Some(session) = self.editing.as_mut() {
            if let Some(id) = session.base_id.clone() {
                match self.library.get(&id).cloned() {
                    Some(mut guide) => {
                        guide.title = draft.title.clone();
                        guide.summary = draft.summary.clone();
                        guide.source = draft.source.clone();
                        guide.steps = draft.steps.clone();
                        guide.updated_at = now;
                        let saved = self.library.save_existing(guide.clone());
                        saved.map(|_| {
                            let _ = self.local.apply_updated_guide(&guide, now);
                            guide
                        })
                    }
                    None => Err(cg_tasks::TaskStoreError::Message(
                        "原任务已不存在，请另存为新任务".to_owned(),
                    )),
                }
            } else if let Some(id) = session.imported_id.clone() {
                self.library.save_new_with_id(draft.clone(), id, now)
            } else {
                self.library.save_new(draft.clone(), now)
            }
        } else {
            Err(cg_tasks::TaskStoreError::Message(
                "当前没有正在编辑的任务".to_owned(),
            ))
        };
        match result {
            Ok(guide) => {
                self.editing = None;
                self.message = Some(format!("已保存“{}”并更新分享明文", guide.title));
            }
            Err(error) => self.message = Some(format!("保存任务失败：{error}")),
        }
        let _ = &mut draft;
    }

    pub fn import_text(&mut self, text: &str) {
        match parse_shared_task(text) {
            Ok(incoming) => {
                if let Some(existing) = self.library.get(&incoming.id) {
                    self.conflict = Some(incoming);
                    self.editing = None;
                    self.message =
                        Some(format!("任务“{}”已经存在，请选择处理方式", existing.title));
                } else {
                    let id = incoming.id.clone();
                    self.editing = Some(EditSession {
                        base_id: None,
                        imported_id: Some(id),
                        draft: TaskDraft::from_guide(&incoming),
                    });
                    self.conflict = None;
                    self.message = Some("已解析明文，请确认后保存".to_owned());
                }
            }
            Err(error) => self.message = Some(format!("导入任务失败：{error}")),
        }
    }

    pub fn start_wiki_import(&mut self, url: &str, fetched_at: i64) {
        let url = url.trim();
        if !(url.starts_with("https://") || url.starts_with("http://")) || url.len() > 2_048 {
            self.message = Some("请粘贴一个完整的 http 或 https Wiki 链接".to_owned());
            return;
        }
        if self.wiki_loading {
            self.message = Some("已有 Wiki 页面正在读取，请稍候".to_owned());
            return;
        }
        let owned = url.to_owned();
        let (sender, receiver) = mpsc::channel();
        self.wiki_receiver = Some(receiver);
        self.wiki_loading = true;
        self.editing = None;
        self.conflict = None;
        self.message = Some("正在读取 Wiki 页面并整理步骤…".to_owned());
        std::thread::spawn(move || {
            let result = crate::wiki_fetch::fetch_wiki_page(&owned, fetched_at);
            let _ = sender.send(result);
        });
    }

    pub fn wiki_loading(&self) -> bool {
        self.wiki_loading
    }

    pub fn poll_wiki(&mut self, resolver: impl Fn(&str) -> Option<ResolvedTaskMap>, now: i64) {
        let Some(receiver) = self.wiki_receiver.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Wiki 读取意外中断".to_owned()),
        };
        self.wiki_receiver = None;
        self.wiki_loading = false;
        match result {
            Ok(page) => match WikiAdapterRegistry::bundled().parse(&page) {
                Ok(parsed) => {
                    let issue_count = parsed.issues.len();
                    let draft = draft_from_wiki(parsed.draft, now, resolver);
                    self.editing = Some(EditSession {
                        base_id: None,
                        imported_id: None,
                        draft,
                    });
                    self.message = Some(if issue_count == 0 {
                        "已解析 Wiki，请检查步骤和坐标后保存".to_owned()
                    } else {
                        format!("已解析 Wiki，有 {issue_count} 处需要确认，请检查后保存")
                    });
                }
                Err(error) => {
                    self.message = Some(format!("Wiki 解析失败：{error}"));
                }
            },
            Err(error) => self.message = Some(error),
        }
    }

    pub fn resolve_import(&mut self, update_existing: bool, now: i64) {
        let Some(mut incoming) = self.conflict.take() else {
            return;
        };
        let result = if update_existing {
            match self.library.get(&incoming.id).cloned() {
                Some(existing) => {
                    incoming.created_at = existing.created_at;
                    incoming.updated_at = now;
                    let saved = self.library.save_existing(incoming.clone());
                    saved.map(|_| incoming)
                }
                None => Err(cg_tasks::TaskStoreError::Message(
                    "原任务已经不存在，请另存为副本".to_owned(),
                )),
            }
        } else {
            self.library.save_new(TaskDraft::from_guide(&incoming), now)
        };
        match result {
            Ok(guide) => {
                if update_existing {
                    let _ = self.local.apply_updated_guide(&guide, now);
                    self.message = Some(format!("已更新“{}”，仍存在的步骤保留进度", guide.title));
                } else {
                    self.message = Some(format!("已另存为“{}”", guide.title));
                }
            }
            Err(error) => self.message = Some(format!("导入任务失败：{error}")),
        }
    }

    pub fn delete_task(&mut self, id: &str, now: i64) {
        match self.library.delete_and_recycle(id, now) {
            Ok(()) => {
                let ids = self
                    .library
                    .guides()
                    .map(|guide| guide.id.clone())
                    .collect();
                let _ = self.local.retain_guides(&ids);
                self.message = Some("任务已移至任务库回收区，可在 30 天内恢复文件夹".to_owned());
            }
            Err(error) => self.message = Some(format!("删除任务失败：{error}")),
        }
    }

    pub fn pin_task(&mut self, id: &str) {
        let pinned = !self.local.workspace().pinned.contains(id);
        if let Err(error) = self.local.pin(id, pinned, 0) {
            self.message = Some(format!("更新任务固定状态失败：{error}"));
        }
    }

    pub fn expand_task(&mut self, id: &str) {
        if let Err(error) = self.local.expand(id) {
            self.message = Some(format!("展开任务失败：{error}"));
        }
    }

    pub fn complete(&mut self, guide_id: &str, step_id: &str, now: i64) {
        let Some(guide) = self.library.get(guide_id) else {
            return;
        };
        if let Err(error) = self.local.complete(guide, DEFAULT_OWNER, step_id, now) {
            self.message = Some(format!("保存任务进度失败：{error}"));
        }
    }

    pub fn skip(&mut self, guide_id: &str, step_id: &str, now: i64) {
        let Some(guide) = self.library.get(guide_id) else {
            return;
        };
        if let Err(error) = self.local.skip(guide, DEFAULT_OWNER, step_id, now) {
            self.message = Some(format!("跳过步骤失败：{error}"));
        }
    }

    pub fn undo(&mut self, guide_id: &str, step_id: &str, now: i64) {
        if let Err(error) = self.local.undo_step(guide_id, DEFAULT_OWNER, step_id, now) {
            self.message = Some(format!("撤销步骤失败：{error}"));
        }
    }

    pub fn restart(&mut self, guide_id: &str, now: i64) {
        if let Err(error) = self.local.restart(guide_id, DEFAULT_OWNER, now) {
            self.message = Some(format!("重新开始任务失败：{error}"));
        } else {
            self.message = Some("已重新开始任务，其他任务不受影响".to_owned());
        }
    }

    pub fn select_step(&mut self, guide_id: &str, step_id: &str, now: i64) {
        let Some(guide) = self.library.get(guide_id) else {
            return;
        };
        if !guide.steps.iter().any(|step| step.id == step_id) {
            self.message = Some("要选择的步骤已经不存在".to_owned());
            return;
        }
        if let Err(error) =
            self.local
                .select_step(guide_id, DEFAULT_OWNER, Some(step_id.to_owned()), now)
        {
            self.message = Some(format!("保存当前步骤失败：{error}"));
        }
    }

    pub fn take_pending(&mut self) -> Option<cg_tasks::progress::PendingTaskTarget> {
        let pending = self.local.workspace().pending_target.clone()?;
        let _ = self.local.clear_pending();
        Some(pending)
    }

    pub fn target(&self, guide_id: &str, step_id: &str, target_id: &str) -> Option<TaskTarget> {
        let step = self
            .library
            .get(guide_id)?
            .steps
            .iter()
            .find(|step| step.id == step_id)?;
        step.targets
            .iter()
            .find(|target| target.id == target_id)
            .or_else(|| {
                step.branches
                    .iter()
                    .flat_map(|branch| &branch.targets)
                    .find(|target| target.id == target_id)
            })
            .cloned()
    }

    pub fn set_pending(&mut self, pending: cg_tasks::progress::PendingTaskTarget) {
        if let Err(error) = self.local.set_pending(Some(pending)) {
            self.message = Some(format!("保存跨地图任务目标失败：{error}"));
        }
    }

    #[allow(dead_code)]
    pub fn view(&self, current_map_id: Option<&str>) -> TaskView {
        self.view_with_bounds(current_map_id, None)
    }

    pub fn view_with_bounds(
        &self,
        current_map_id: Option<&str>,
        current_map_bounds: Option<(i32, i32)>,
    ) -> TaskView {
        let workspace = self.local.workspace();
        let items = self
            .library
            .guides()
            .map(|guide| {
                let progress = self.local.progress_for(&guide.id, DEFAULT_OWNER);
                let completed = progress
                    .map(|progress| {
                        guide
                            .steps
                            .iter()
                            .filter(|step| {
                                progress.done.contains(&step.id)
                                    || progress.skipped.contains(&step.id)
                            })
                            .count()
                    })
                    .unwrap_or(0);
                TaskListItemView {
                    id: guide.id.clone(),
                    title: guide.title.clone(),
                    summary: guide.summary.clone(),
                    pinned: workspace.pinned.contains(&guide.id),
                    completed,
                    total: guide.steps.len(),
                }
            })
            .collect();
        let expanded = workspace
            .expanded
            .as_deref()
            .and_then(|id| self.library.get(id))
            .map(|guide| self.detail_view(guide, current_map_id, current_map_bounds));
        let editor = self.editing.as_ref().map(|session| TaskEditorView {
            base_id: session.base_id.clone(),
            draft: session.draft.clone(),
            heading: if session.base_id.is_some() {
                "编辑任务方案".to_owned()
            } else if session.imported_id.is_some() {
                "确认导入任务".to_owned()
            } else {
                "新建任务方案".to_owned()
            },
        });
        let import_conflict = self.conflict.as_ref().and_then(|incoming| {
            self.library
                .get(&incoming.id)
                .map(|existing| TaskImportConflictView {
                    incoming: incoming.clone(),
                    existing_title: existing.title.clone(),
                    same_content: same_task_content(existing, incoming),
                })
        });
        TaskView {
            open: self.open,
            items,
            expanded,
            editor,
            import_conflict,
            message: self.message.clone(),
            loading_issues: self
                .library
                .issues()
                .iter()
                .map(|issue| format!("{}：{}", issue.folder, issue.message))
                .collect(),
            pending_notice: self
                .local
                .workspace()
                .pending_target
                .as_ref()
                .filter(|pending| Some(pending.map_id.as_str()) == current_map_id)
                .and_then(|pending| self.library.get(&pending.guide_id))
                .map(|guide| format!("已到达“{}”的地图，可开始前往待处理步骤", guide.title)),
            library_dir: self.library.root().display().to_string(),
            wiki_loading: self.wiki_loading,
            map_choices: std::sync::Arc::new(Vec::new()),
        }
    }

    #[allow(dead_code)]
    pub fn task_annotations(&self, current_map_id: Option<&str>) -> Vec<AnnotationView> {
        self.task_annotations_in_bounds(current_map_id, None)
    }

    pub fn task_annotations_in_bounds(
        &self,
        current_map_id: Option<&str>,
        current_map_bounds: Option<(i32, i32)>,
    ) -> Vec<AnnotationView> {
        let Some(current_map_id) = current_map_id else {
            return Vec::new();
        };
        let mut views = Vec::new();
        for id in &self.local.workspace().pinned {
            let Some(guide) = self.library.get(id) else {
                continue;
            };
            let Some(step) = current_step(guide, self.local.progress_for(id, DEFAULT_OWNER)) else {
                continue;
            };
            let direct_targets = step.targets.iter().map(|target| (None, target));
            let branch_targets = step.branches.iter().flat_map(|branch| {
                branch
                    .targets
                    .iter()
                    .map(move |target| (Some(branch.label.as_str()), target))
            });
            for (branch_label, target) in direct_targets.chain(branch_targets) {
                let Some(cell) = target.cell else {
                    continue;
                };
                if target.map.map_id.as_deref() != Some(current_map_id) {
                    continue;
                }
                if !coordinate_in_bounds(cell, current_map_bounds) {
                    continue;
                }
                views.push(AnnotationView {
                    id: format!("task:{}:{}:{}", guide.id, step.id, target.id),
                    scheme_id: guide.id.clone(),
                    scheme_name: format!("任务 · {}", guide.title),
                    scheme_color: task_color(&guide.id),
                    kind: task_marker_kind(target.kind),
                    cell,
                    name: match branch_label {
                        Some(label) => {
                            format!("{} {label}：{}", step.title, target.label)
                        }
                        None => format!("{}：{}", step.title, target.label),
                    },
                    note: target.note.clone(),
                });
            }
        }
        views
    }

    fn detail_view(
        &self,
        guide: &TaskGuide,
        current_map_id: Option<&str>,
        current_map_bounds: Option<(i32, i32)>,
    ) -> TaskDetailView {
        let progress = self.local.progress_for(&guide.id, DEFAULT_OWNER);
        let current = current_step(guide, progress).map(|step| step.id.as_str());
        let pending_here = self
            .local
            .workspace()
            .pending_target
            .as_ref()
            .filter(|pending| Some(pending.map_id.as_str()) == current_map_id);
        TaskDetailView {
            id: guide.id.clone(),
            title: guide.title.clone(),
            summary: guide.summary.clone(),
            source_url: guide.source.url.clone(),
            share_text: render_share_markdown(guide).unwrap_or_default(),
            steps: guide
                .steps
                .iter()
                .enumerate()
                .map(|(index, step)| {
                    let done = progress.is_some_and(|progress| progress.done.contains(&step.id));
                    let skipped =
                        progress.is_some_and(|progress| progress.skipped.contains(&step.id));
                    TaskStepView {
                        id: step.id.clone(),
                        number: index + 1,
                        title: step.title.clone(),
                        instruction: step.instruction.clone(),
                        optional: step.optional,
                        state: if done {
                            TaskStepState::Done
                        } else if skipped {
                            TaskStepState::Skipped
                        } else {
                            TaskStepState::Pending
                        },
                        current: current == Some(step.id.as_str()),
                        targets: step
                            .targets
                            .iter()
                            .map(|target| {
                                target_view(
                                    guide,
                                    step,
                                    target,
                                    current_map_id,
                                    current_map_bounds,
                                    pending_here,
                                )
                            })
                            .collect(),
                        branches: step
                            .branches
                            .iter()
                            .map(|branch| TaskBranchView {
                                id: branch.id.clone(),
                                label: branch.label.clone(),
                                instruction: branch.instruction.clone(),
                                targets: branch
                                    .targets
                                    .iter()
                                    .map(|target| {
                                        target_view(
                                            guide,
                                            step,
                                            target,
                                            current_map_id,
                                            current_map_bounds,
                                            pending_here,
                                        )
                                    })
                                    .collect(),
                            })
                            .collect(),
                    }
                })
                .collect(),
        }
    }
}

fn migrate_legacy_task_data(legacy: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    let marker = target.join(".legacy-task-data-migrated");
    if marker.is_file() {
        return Ok(());
    }
    let legacy_library = legacy.join("task_library");
    let target_library = target.join("task_library");
    if legacy_library.is_dir() && !target_library.exists() {
        copy_directory_contents(&legacy_library, &target_library)?;
    }
    for file in ["task_progress.json", "task_workspace.json"] {
        let source = legacy.join(file);
        let destination = target.join(file);
        if source.is_file() && !destination.exists() {
            std::fs::create_dir_all(target)?;
            std::fs::copy(source, destination)?;
        }
    }
    std::fs::write(marker, b"1")?;
    Ok(())
}

fn copy_directory_contents(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_directory_contents(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn current_step<'a>(
    guide: &'a TaskGuide,
    progress: Option<&cg_tasks::OwnerProgress>,
) -> Option<&'a cg_tasks::TaskStep> {
    let selected = progress.and_then(|progress| progress.selected_step.as_deref());
    if let Some(step) = selected.and_then(|id| {
        guide.steps.iter().find(|step| {
            step.id == id
                && !progress.is_some_and(|state| {
                    state.done.contains(&step.id) || state.skipped.contains(&step.id)
                })
        })
    }) {
        return Some(step);
    }
    guide
        .steps
        .iter()
        .find(|step| {
            !step.optional
                && !progress.is_some_and(|state| {
                    state.done.contains(&step.id) || state.skipped.contains(&step.id)
                })
        })
        .or_else(|| {
            guide.steps.iter().find(|step| {
                !progress.is_some_and(|state| {
                    state.done.contains(&step.id) || state.skipped.contains(&step.id)
                })
            })
        })
}

fn target_view(
    guide: &TaskGuide,
    step: &cg_tasks::TaskStep,
    target: &TaskTarget,
    current_map_id: Option<&str>,
    current_map_bounds: Option<(i32, i32)>,
    pending: Option<&cg_tasks::progress::PendingTaskTarget>,
) -> TaskTargetView {
    let same_map =
        target.map.map_id.as_deref().is_some() && target.map.map_id.as_deref() == current_map_id;
    let coordinate_fits_current = current_map_bounds.is_some_and(|(width, height)| {
        target.cell.is_some_and(|cell| {
            cell.east >= 0 && cell.south >= 0 && cell.east < width && cell.south < height
        })
    });
    // Imported pages often mention a coordinate without a reliable map link. If the loaded
    // current map actually contains that cell, let the user navigate there instead of
    // treating an unbound coordinate as a dead "other map" target.
    let can_navigate = coordinate_fits_current && (same_map || target.map.map_id.is_none());
    TaskTargetView {
        id: target.id.clone(),
        label: target.label.clone(),
        map_name: target.map.map_name.clone(),
        coordinate: target.cell.map(|cell| (cell.east, cell.south)),
        note: target.note.clone(),
        map_id: target.map.map_id.clone(),
        is_current_map: same_map,
        can_navigate,
        pending_on_this_map: pending.is_some_and(|pending| {
            pending.guide_id == guide.id
                && pending.step_id == step.id
                && pending.target_id == target.id
        }),
        key: format!("task:{}:{}:{}", guide.id, step.id, target.id),
    }
}

fn coordinate_in_bounds(cell: cg_core::Cell, bounds: Option<(i32, i32)>) -> bool {
    let Some((width, height)) = bounds else {
        return true;
    };
    cell.east >= 0 && cell.south >= 0 && cell.east < width && cell.south < height
}

fn same_task_content(left: &TaskGuide, right: &TaskGuide) -> bool {
    left.title == right.title
        && left.summary == right.summary
        && left.source == right.source
        && left.steps == right.steps
}

fn task_marker_kind(kind: TaskTargetKind) -> AnnotationKind {
    match kind {
        TaskTargetKind::Npc => AnnotationKind::Npc,
        TaskTargetKind::Monster => AnnotationKind::LevelOneMonster,
        TaskTargetKind::Location | TaskTargetKind::Item | TaskTargetKind::Event => {
            AnnotationKind::SpecialEvent
        }
    }
}

fn draft_from_wiki(
    parsed: DraftTaskGuide,
    now: i64,
    resolver: impl Fn(&str) -> Option<ResolvedTaskMap>,
) -> TaskDraft {
    let mut target_counter = 0_usize;
    let mut to_target = |candidate: TargetCandidate| {
        target_counter += 1;
        let resolved = resolver(&candidate.map_name);
        let unresolved_map_name = if candidate.map_name.trim().is_empty() {
            "待确认地图".to_owned()
        } else {
            candidate.map_name
        };
        TaskTarget {
            id: format!("target:wiki:{now}:{target_counter}"),
            label: candidate.label,
            kind: candidate.kind,
            map: match resolved {
                Some(map) => TaskMapRef {
                    map_id: Some(map.id),
                    fallback_path: Some(map.path),
                    map_name: map.name,
                },
                None => TaskMapRef {
                    map_id: None,
                    fallback_path: None,
                    map_name: unresolved_map_name,
                },
            },
            cell: candidate
                .east
                .zip(candidate.south)
                .map(|(east, south)| cg_core::Cell::new(east, south)),
            note: candidate.source_text.chars().take(4_000).collect(),
        }
    };
    TaskDraft {
        title: parsed.title,
        summary: parsed.summary,
        source: parsed.source,
        steps: parsed
            .steps
            .into_iter()
            .enumerate()
            .map(|(step_index, step)| {
                let branches = step
                    .branches
                    .into_iter()
                    .enumerate()
                    .map(|(branch_index, branch)| TaskBranch {
                        id: format!("branch:wiki:{now}:{}:{}", step_index + 1, branch_index + 1),
                        label: branch.label,
                        instruction: branch.instruction.chars().take(8_000).collect(),
                        targets: branch.candidates.into_iter().map(&mut to_target).collect(),
                    })
                    .collect();
                TaskStep {
                    id: format!("step:wiki:{now}:{}", step_index + 1),
                    title: step.title,
                    instruction: step.instruction.chars().take(8_000).collect(),
                    optional: step.optional,
                    targets: step.candidates.into_iter().map(&mut to_target).collect(),
                    branches,
                }
            })
            .collect(),
    }
}

fn task_color(id: &str) -> [u8; 3] {
    const COLORS: [[u8; 3]; 6] = [
        [225, 88, 64],
        [48, 153, 119],
        [65, 128, 208],
        [160, 96, 200],
        [214, 143, 42],
        [42, 157, 180],
    ];
    let hash = id
        .bytes()
        .fold(0_usize, |hash, byte| hash.wrapping_mul(37) ^ byte as usize);
    COLORS[hash % COLORS.len()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_core::Cell;
    use cg_tasks::{TaskMapRef, TaskStep};

    fn guide() -> TaskGuide {
        TaskGuide {
            schema_version: 1,
            id: "task:1:one".into(),
            title: "任务".into(),
            summary: String::new(),
            source: Default::default(),
            created_at: 1,
            updated_at: 1,
            steps: vec![TaskStep {
                id: "step:one".into(),
                title: "第一步".into(),
                instruction: String::new(),
                optional: false,
                targets: vec![TaskTarget {
                    id: "target:one".into(),
                    label: "NPC".into(),
                    kind: TaskTargetKind::Npc,
                    map: TaskMapRef {
                        map_id: Some("bluecg:map/0/1.dat".into()),
                        fallback_path: None,
                        map_name: "地图".into(),
                    },
                    cell: Some(Cell::new(2, 3)),
                    note: String::new(),
                }],
                branches: Vec::new(),
            }],
        }
    }

    #[test]
    fn current_step_does_not_advance_on_map_entry() {
        let guide = guide();
        assert_eq!(current_step(&guide, None).unwrap().id, "step:one");
        let mut progress = cg_tasks::OwnerProgress::default();
        progress.done.insert("step:one".into());
        assert!(current_step(&guide, Some(&progress)).is_none());
    }

    #[test]
    fn state_persists_across_restart_and_only_pinned_tasks_create_markers() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = TaskState::load(temp.path());
        state.import_text(&render_share_markdown(&guide()).unwrap());
        state.save_draft(state.view(None).editor.unwrap().draft, 100);
        state.pin_task("task:1:one");
        assert_eq!(state.task_annotations(Some("bluecg:map/0/1.dat")).len(), 1);
        state.complete("task:1:00", "step:one", 110);
        assert_eq!(state.task_annotations(Some("bluecg:map/0/1.dat")).len(), 1);
        state.complete("task:1:one", "step:one", 110);
        assert!(state
            .task_annotations(Some("bluecg:map/0/1.dat"))
            .is_empty());
        let reloaded = TaskState::load(temp.path());
        assert_eq!(reloaded.library.guides().count(), 1);
        assert_eq!(
            reloaded
                .local
                .progress_for("task:1:one", "default")
                .unwrap()
                .done
                .len(),
            1
        );
    }

    #[test]
    fn updating_shared_task_keeps_progress_only_for_steps_that_still_exist() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = TaskState::load(temp.path());
        let original = guide();
        state
            .library
            .save_new_with_id(TaskDraft::from_guide(&original), original.id.clone(), 1)
            .unwrap();
        state.complete(&original.id, "step:one", 5);
        let mut updated = original.clone();
        updated.title = "修订任务".into();
        updated.steps[0].title = "第一步（已修订）".into();
        updated.steps.push(TaskStep {
            id: "step:two".into(),
            title: "新步骤".into(),
            instruction: "新增内容".into(),
            optional: false,
            targets: Vec::new(),
            branches: Vec::new(),
        });
        updated.updated_at = 20;
        state.import_text(&render_share_markdown(&updated).unwrap());
        assert!(state.view(None).import_conflict.is_some());
        state.resolve_import(true, 30);
        let progress = state.local.progress_for(&original.id, "default").unwrap();
        assert!(progress.done.contains("step:one"));
        assert!(!progress.done.contains("step:two"));
        assert_eq!(state.library.get(&original.id).unwrap().title, "修订任务");
    }

    #[test]
    fn manually_selected_pending_step_drives_the_pinned_map_marker() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = TaskState::load(temp.path());
        let mut original = guide();
        let mut second = original.steps[0].clone();
        second.id = "step:two".into();
        second.targets[0].id = "target:two".into();
        second.targets[0].cell = Some(Cell::new(8, 9));
        original.steps.push(second);
        state
            .library
            .save_new_with_id(TaskDraft::from_guide(&original), original.id.clone(), 1)
            .unwrap();
        state.pin_task(&original.id);
        assert_eq!(
            state.task_annotations(Some("bluecg:map/0/1.dat"))[0].cell,
            Cell::new(2, 3)
        );
        assert!(state
            .task_annotations_in_bounds(Some("bluecg:map/0/1.dat"), Some((2, 64)))
            .is_empty());
        let in_bounds = state.view_with_bounds(Some("bluecg:map/0/1.dat"), Some((64, 64)));
        assert!(in_bounds.expanded.unwrap().steps[0].targets[0].can_navigate);
        let outside = state.view_with_bounds(Some("bluecg:map/0/1.dat"), Some((2, 64)));
        assert!(!outside.expanded.unwrap().steps[0].targets[0].can_navigate);
        state.select_step(&original.id, "step:two", 10);
        assert_eq!(
            state.task_annotations(Some("bluecg:map/0/1.dat"))[0].cell,
            Cell::new(8, 9)
        );
        state.complete(&original.id, "step:two", 11);
        assert_eq!(
            state.task_annotations(Some("bluecg:map/0/1.dat"))[0].cell,
            Cell::new(2, 3)
        );
    }

    #[test]
    fn branch_targets_are_markers_of_the_parent_step_and_complete_with_it() {
        let temp = tempfile::tempdir().unwrap();
        let mut state = TaskState::load(temp.path());
        let mut original = guide();
        original.steps[0].targets.clear();
        original.steps[0].branches = vec![TaskBranch {
            id: "branch:ten:a".into(),
            label: "10a".into(),
            instruction: "第一晚的选择".into(),
            targets: vec![TaskTarget {
                id: "target:ten:a".into(),
                label: "第一晚坐标".into(),
                kind: TaskTargetKind::Location,
                map: TaskMapRef {
                    map_id: Some("bluecg:map/0/1.dat".into()),
                    fallback_path: None,
                    map_name: "地图".into(),
                },
                cell: Some(Cell::new(8, 9)),
                note: String::new(),
            }],
        }];
        state
            .library
            .save_new_with_id(TaskDraft::from_guide(&original), original.id.clone(), 1)
            .unwrap();
        state.pin_task(&original.id);
        let markers = state.task_annotations(Some("bluecg:map/0/1.dat"));
        assert_eq!(markers.len(), 1);
        assert!(markers[0].name.contains("10a"));
        assert_eq!(
            state
                .target(&original.id, "step:one", "target:ten:a")
                .unwrap()
                .cell,
            Some(Cell::new(8, 9))
        );
        state.complete(&original.id, "step:one", 10);
        assert!(state
            .task_annotations(Some("bluecg:map/0/1.dat"))
            .is_empty());
    }

    #[test]
    fn wiki_draft_resolves_stable_map_and_keeps_ambiguous_target_unbound() {
        let draft = DraftTaskGuide {
            title: "Wiki 任务".into(),
            summary: String::new(),
            source: Default::default(),
            issues: Vec::new(),
            steps: vec![cg_tasks::wiki::TaskDraftStep {
                title: "前往".into(),
                instruction: "先到指定地点".into(),
                optional: false,
                candidates: vec![
                    cg_tasks::wiki::TargetCandidate {
                        map_name: "森林".into(),
                        label: "入口".into(),
                        kind: TaskTargetKind::Location,
                        east: Some(2),
                        south: Some(3),
                        source_text: String::new(),
                    },
                    cg_tasks::wiki::TargetCandidate {
                        map_name: "未知地图".into(),
                        label: "随机位置".into(),
                        kind: TaskTargetKind::Location,
                        east: None,
                        south: None,
                        source_text: String::new(),
                    },
                ],
                branches: vec![cg_tasks::wiki::TaskDraftBranch {
                    label: "10a".into(),
                    instruction: "第一晚的分支".into(),
                    candidates: vec![cg_tasks::wiki::TargetCandidate {
                        map_name: String::new(),
                        label: "分支坐标".into(),
                        kind: TaskTargetKind::Location,
                        east: Some(15),
                        south: Some(8),
                        source_text: "10a. 第一晚分支".into(),
                    }],
                }],
            }],
        };
        let mut converted = draft_from_wiki(draft, 10, |name| {
            (name == "森林").then(|| ResolvedTaskMap {
                id: "bluecg:map/0/1.dat".into(),
                path: r"map\0\1.dat".into(),
                name: "森林".into(),
            })
        });
        let targets = &converted.steps[0].targets;
        assert_eq!(targets[0].map.map_id.as_deref(), Some("bluecg:map/0/1.dat"));
        assert_eq!(targets[0].cell, Some(Cell::new(2, 3)));
        assert_eq!(targets[1].map.map_id, None);
        assert_eq!(targets[1].cell, None);
        let branch_target = &converted.steps[0].branches[0].targets[0];
        assert_eq!(branch_target.map.map_name, "待确认地图");
        assert_eq!(branch_target.map.map_id, None);
        assert_eq!(branch_target.cell, Some(Cell::new(15, 8)));
        converted
            .validate_and_normalize()
            .expect("unresolved branch map must remain saveable as non-navigable");
    }

    #[test]
    fn portable_tasks_copy_legacy_appdata_once_and_only_write_next_to_program() {
        let temp = tempfile::tempdir().unwrap();
        let software_dir = temp.path().join("program");
        let legacy_dir = temp.path().join("roaming");
        let original = guide();
        let mut legacy = TaskState::load(&legacy_dir);
        legacy
            .library
            .save_new_with_id(TaskDraft::from_guide(&original), original.id.clone(), 1)
            .unwrap();
        legacy.complete(&original.id, "step:one", 5);
        let legacy_before = std::fs::read(legacy_dir.join("task_progress.json")).unwrap();

        let mut portable = TaskState::load_portable(&software_dir, &legacy_dir);
        assert!(software_dir.join("task_library").is_dir());
        assert!(software_dir.join("task_progress.json").is_file());
        assert_eq!(portable.library.guides().count(), 1);
        assert!(portable
            .local
            .progress_for(&original.id, "default")
            .unwrap()
            .done
            .contains("step:one"));

        portable.undo(&original.id, "step:one", 10);
        let legacy_after = std::fs::read(legacy_dir.join("task_progress.json")).unwrap();
        assert_eq!(legacy_before, legacy_after);
        let portable_after = std::fs::read(software_dir.join("task_progress.json")).unwrap();
        assert_ne!(legacy_after, portable_after);
        std::fs::remove_file(software_dir.join("task_progress.json")).unwrap();
        let _ = TaskState::load_portable(&software_dir, &legacy_dir);
        assert!(!software_dir.join("task_progress.json").exists());
    }
}
