use cg_core::Cell;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const TASK_SCHEMA_VERSION: u32 = 1;
const MAX_TITLE: usize = 120;
const MAX_SUMMARY: usize = 8_000;
const MAX_STEP_TEXT: usize = 8_000;
const MAX_NOTE: usize = 4_000;
const MAX_MAP_NAME: usize = 200;
const MAX_STEPS: usize = 500;
const MAX_TARGETS_PER_STEP: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskTargetKind {
    Npc,
    Location,
    Item,
    Monster,
    Event,
}

impl TaskTargetKind {
    pub const ALL: [Self; 5] = [
        Self::Npc,
        Self::Location,
        Self::Item,
        Self::Monster,
        Self::Event,
    ];
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captured_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskMapRef {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub map_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_path: Option<String>,
    pub map_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTarget {
    pub id: String,
    pub label: String,
    pub kind: TaskTargetKind,
    pub map: TaskMapRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<Cell>,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskBranch {
    pub id: String,
    pub label: String,
    pub instruction: String,
    #[serde(default)]
    pub targets: Vec<TaskTarget>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskStep {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub instruction: String,
    #[serde(default)]
    pub optional: bool,
    #[serde(default)]
    pub targets: Vec<TaskTarget>,
    /// Alternative paths for this step. The parent step is the progress checkpoint;
    /// branches are mutually exclusive choices within it rather than extra steps to finish.
    #[serde(default)]
    pub branches: Vec<TaskBranch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskGuide {
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub source: TaskSource,
    pub steps: Vec<TaskStep>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDraft {
    pub title: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub source: TaskSource,
    #[serde(default)]
    pub steps: Vec<TaskStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct TaskValidationError {
    pub field: String,
    pub message: String,
}

impl TaskValidationError {
    fn new(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            message: message.into(),
        }
    }
}

impl TaskDraft {
    pub fn from_guide(guide: &TaskGuide) -> Self {
        Self {
            title: guide.title.clone(),
            summary: guide.summary.clone(),
            source: guide.source.clone(),
            steps: guide.steps.clone(),
        }
    }

    pub fn into_guide(
        mut self,
        id: String,
        created_at: i64,
        updated_at: i64,
    ) -> Result<TaskGuide, TaskValidationError> {
        self.validate_and_normalize()?;
        Ok(TaskGuide {
            schema_version: TASK_SCHEMA_VERSION,
            id,
            title: self.title,
            summary: self.summary,
            source: self.source,
            steps: self.steps,
            created_at,
            updated_at,
        })
    }

    pub fn validate_and_normalize(&mut self) -> Result<(), TaskValidationError> {
        self.title = self.title.trim().to_owned();
        self.summary = self.summary.trim().to_owned();
        self.source.title = self.source.title.trim().to_owned();
        check_text("title", &self.title, MAX_TITLE, false)?;
        check_text("summary", &self.summary, MAX_SUMMARY, true)?;
        check_text("source.title", &self.source.title, MAX_TITLE, true)?;
        if let Some(url) = &self.source.url {
            let url = url.trim();
            if !(url.starts_with("https://") || url.starts_with("http://"))
                || url.chars().count() > 2_048
                || url.chars().any(char::is_control)
            {
                return Err(TaskValidationError::new(
                    "source.url",
                    "任务来源必须是 http 或 https 地址",
                ));
            }
            self.source.url = Some(url.to_owned());
        }
        if self.steps.len() > MAX_STEPS {
            return Err(TaskValidationError::new(
                "steps",
                format!("任务步骤不能超过 {MAX_STEPS} 个"),
            ));
        }
        let mut step_ids = std::collections::HashSet::new();
        for (step_index, step) in self.steps.iter_mut().enumerate() {
            let prefix = format!("steps[{step_index}]");
            step.id = step.id.trim().to_owned();
            step.title = step.title.trim().to_owned();
            step.instruction = step.instruction.trim().to_owned();
            validate_id(&format!("{prefix}.id"), &step.id)?;
            if !step_ids.insert(step.id.clone()) {
                return Err(TaskValidationError::new(
                    format!("{prefix}.id"),
                    "步骤 ID 重复",
                ));
            }
            check_text(&format!("{prefix}.title"), &step.title, MAX_TITLE, false)?;
            check_text(
                &format!("{prefix}.instruction"),
                &step.instruction,
                MAX_STEP_TEXT,
                true,
            )?;
            if step.targets.len() > MAX_TARGETS_PER_STEP {
                return Err(TaskValidationError::new(
                    format!("{prefix}.targets"),
                    format!("每个步骤不能超过 {MAX_TARGETS_PER_STEP} 个目标"),
                ));
            }
            let mut target_ids = std::collections::HashSet::new();
            for (target_index, target) in step.targets.iter_mut().enumerate() {
                let target_prefix = format!("{prefix}.targets[{target_index}]");
                target.id = target.id.trim().to_owned();
                target.label = target.label.trim().to_owned();
                target.note = target.note.trim().to_owned();
                target.map.map_name = target.map.map_name.trim().to_owned();
                if let Some(map_id) = &target.map.map_id {
                    target.map.map_id = Some(map_id.trim().to_owned());
                    check_text(
                        &format!("{target_prefix}.map.map_id"),
                        target.map.map_id.as_deref().unwrap_or_default(),
                        512,
                        false,
                    )?;
                }
                if let Some(path) = &target.map.fallback_path {
                    target.map.fallback_path = Some(path.trim().replace('/', "\\"));
                    check_text(
                        &format!("{target_prefix}.map.fallback_path"),
                        target.map.fallback_path.as_deref().unwrap_or_default(),
                        512,
                        false,
                    )?;
                }
                validate_id(&format!("{target_prefix}.id"), &target.id)?;
                if !target_ids.insert(target.id.clone()) {
                    return Err(TaskValidationError::new(
                        format!("{target_prefix}.id"),
                        "同一步骤内的目标 ID 重复",
                    ));
                }
                check_text(
                    &format!("{target_prefix}.label"),
                    &target.label,
                    MAX_TITLE,
                    false,
                )?;
                check_text(
                    &format!("{target_prefix}.note"),
                    &target.note,
                    MAX_NOTE,
                    true,
                )?;
                if target.map.map_id.is_none() && target.map.fallback_path.is_none() {
                    check_text(
                        &format!("{target_prefix}.map.map_name"),
                        &target.map.map_name,
                        MAX_MAP_NAME,
                        false,
                    )?;
                } else {
                    check_text(
                        &format!("{target_prefix}.map.map_name"),
                        &target.map.map_name,
                        MAX_MAP_NAME,
                        true,
                    )?;
                }
                if let Some(cell) = target.cell {
                    if cell.east < 0
                        || cell.south < 0
                        || cell.east > 1_000_000
                        || cell.south > 1_000_000
                    {
                        return Err(TaskValidationError::new(
                            format!("{target_prefix}.cell"),
                            "目标坐标必须在 0 到 1000000 之间",
                        ));
                    }
                }
            }
            if step.branches.len() > MAX_TARGETS_PER_STEP {
                return Err(TaskValidationError::new(
                    format!("{prefix}.branches"),
                    format!("每个步骤不能超过 {MAX_TARGETS_PER_STEP} 个分支"),
                ));
            }
            let mut branch_ids = std::collections::HashSet::new();
            for (branch_index, branch) in step.branches.iter_mut().enumerate() {
                let branch_prefix = format!("{prefix}.branches[{branch_index}]");
                branch.id = branch.id.trim().to_owned();
                branch.label = branch.label.trim().to_owned();
                branch.instruction = branch.instruction.trim().to_owned();
                validate_id(&format!("{branch_prefix}.id"), &branch.id)?;
                if !branch_ids.insert(branch.id.clone()) {
                    return Err(TaskValidationError::new(
                        format!("{branch_prefix}.id"),
                        "分支 ID 重复",
                    ));
                }
                check_text(
                    &format!("{branch_prefix}.label"),
                    &branch.label,
                    MAX_TITLE,
                    false,
                )?;
                check_text(
                    &format!("{branch_prefix}.instruction"),
                    &branch.instruction,
                    MAX_STEP_TEXT,
                    true,
                )?;
                if branch.targets.len() > MAX_TARGETS_PER_STEP {
                    return Err(TaskValidationError::new(
                        format!("{branch_prefix}.targets"),
                        format!("每个分支不能超过 {MAX_TARGETS_PER_STEP} 个目标"),
                    ));
                }
                for (target_index, target) in branch.targets.iter_mut().enumerate() {
                    validate_target_record(
                        target,
                        &format!("{branch_prefix}.targets[{target_index}]"),
                        &mut target_ids,
                    )?;
                }
            }
        }
        Ok(())
    }
}

impl TaskGuide {
    pub fn validate_and_normalize(&mut self) -> Result<(), TaskValidationError> {
        if self.schema_version != TASK_SCHEMA_VERSION {
            return Err(TaskValidationError::new(
                "schema_version",
                format!(
                    "这个任务由不支持的格式版本 {} 创建，请升级或使用原版本打开",
                    self.schema_version
                ),
            ));
        }
        validate_id("id", &self.id)?;
        if self.updated_at < 0 || self.created_at < 0 {
            return Err(TaskValidationError::new("timestamps", "任务时间戳无效"));
        }
        let created_at = self.created_at;
        let updated_at = self.updated_at;
        let mut draft = TaskDraft::from_guide(self);
        draft.validate_and_normalize()?;
        *self = draft.into_guide(self.id.clone(), created_at, updated_at)?;
        Ok(())
    }
}

fn validate_target_record(
    target: &mut TaskTarget,
    prefix: &str,
    target_ids: &mut std::collections::HashSet<String>,
) -> Result<(), TaskValidationError> {
    target.id = target.id.trim().to_owned();
    target.label = target.label.trim().to_owned();
    target.note = target.note.trim().to_owned();
    target.map.map_name = target.map.map_name.trim().to_owned();
    if let Some(map_id) = &target.map.map_id {
        target.map.map_id = Some(map_id.trim().to_owned());
        check_text(
            &format!("{prefix}.map.map_id"),
            target.map.map_id.as_deref().unwrap_or_default(),
            512,
            false,
        )?;
    }
    if let Some(path) = &target.map.fallback_path {
        target.map.fallback_path = Some(path.trim().replace('/', "\\"));
        check_text(
            &format!("{prefix}.map.fallback_path"),
            target.map.fallback_path.as_deref().unwrap_or_default(),
            512,
            false,
        )?;
    }
    validate_id(&format!("{prefix}.id"), &target.id)?;
    if !target_ids.insert(target.id.clone()) {
        return Err(TaskValidationError::new(
            format!("{prefix}.id"),
            "同一步骤内的目标 ID 重复",
        ));
    }
    check_text(&format!("{prefix}.label"), &target.label, MAX_TITLE, false)?;
    check_text(&format!("{prefix}.note"), &target.note, MAX_NOTE, true)?;
    if target.map.map_id.is_none() && target.map.fallback_path.is_none() {
        check_text(
            &format!("{prefix}.map.map_name"),
            &target.map.map_name,
            MAX_MAP_NAME,
            false,
        )?;
    } else {
        check_text(
            &format!("{prefix}.map.map_name"),
            &target.map.map_name,
            MAX_MAP_NAME,
            true,
        )?;
    }
    if let Some(cell) = target.cell {
        if cell.east < 0 || cell.south < 0 || cell.east > 1_000_000 || cell.south > 1_000_000 {
            return Err(TaskValidationError::new(
                format!("{prefix}.cell"),
                "目标坐标必须在 0 到 1000000 之间",
            ));
        }
    }
    Ok(())
}

fn validate_id(field: &str, value: &str) -> Result<(), TaskValidationError> {
    if value.is_empty()
        || value.len() > 160
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b':' | b'.' | b'_' | b'-'))
    {
        return Err(TaskValidationError::new(
            field,
            "标识只能包含英文字母、数字以及 : . _ -，且不能为空",
        ));
    }
    Ok(())
}

fn check_text(
    field: &str,
    value: &str,
    max_chars: usize,
    allow_empty: bool,
) -> Result<(), TaskValidationError> {
    if !allow_empty && value.trim().is_empty() {
        return Err(TaskValidationError::new(field, "必填文字不能为空"));
    }
    if value.chars().count() > max_chars
        || value
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\n' | '\t'))
    {
        return Err(TaskValidationError::new(
            field,
            format!("文字过长或包含不支持的控制字符（最多 {max_chars} 字）"),
        ));
    }
    Ok(())
}
