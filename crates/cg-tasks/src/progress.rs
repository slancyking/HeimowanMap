use crate::model::{TaskGuide, TaskStep};
use crate::storage::TaskStoreError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const PROGRESS_SCHEMA_VERSION: u32 = 1;
const WORKSPACE_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnerProgress {
    #[serde(default)]
    pub done: BTreeSet<String>,
    #[serde(default)]
    pub skipped: BTreeSet<String>,
    #[serde(default)]
    pub selected_step: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuideProgress {
    #[serde(default)]
    pub owners: BTreeMap<String, OwnerProgress>,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskProgressFile {
    pub schema_version: u32,
    #[serde(default)]
    pub guides: BTreeMap<String, GuideProgress>,
}

impl Default for TaskProgressFile {
    fn default() -> Self {
        Self {
            schema_version: PROGRESS_SCHEMA_VERSION,
            guides: BTreeMap::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingTaskTarget {
    pub guide_id: String,
    pub step_id: String,
    pub target_id: String,
    pub map_id: String,
    pub east: i32,
    pub south: i32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskWorkspace {
    pub schema_version: u32,
    #[serde(default)]
    pub pinned: BTreeSet<String>,
    #[serde(default)]
    pub expanded: Option<String>,
    #[serde(default)]
    pub pending_target: Option<PendingTaskTarget>,
}

impl Default for TaskWorkspace {
    fn default() -> Self {
        Self {
            schema_version: WORKSPACE_SCHEMA_VERSION,
            pinned: BTreeSet::new(),
            expanded: None,
            pending_target: None,
        }
    }
}

#[derive(Clone)]
pub struct TaskLocalStore {
    progress_path: PathBuf,
    workspace_path: PathBuf,
    progress: TaskProgressFile,
    workspace: TaskWorkspace,
}

impl TaskLocalStore {
    pub fn load(data_dir: &Path) -> Self {
        let progress_path = data_dir.join("task_progress.json");
        let workspace_path = data_dir.join("task_workspace.json");
        let progress = fs::read_to_string(&progress_path)
            .ok()
            .and_then(|text| serde_json::from_str::<TaskProgressFile>(&text).ok())
            .filter(|file| file.schema_version == PROGRESS_SCHEMA_VERSION)
            .unwrap_or_default();
        let workspace = fs::read_to_string(&workspace_path)
            .ok()
            .and_then(|text| serde_json::from_str::<TaskWorkspace>(&text).ok())
            .filter(|file| file.schema_version == WORKSPACE_SCHEMA_VERSION)
            .unwrap_or_default();
        Self {
            progress_path,
            workspace_path,
            progress,
            workspace,
        }
    }

    pub fn progress_for(&self, guide_id: &str, owner: &str) -> Option<&OwnerProgress> {
        self.progress
            .guides
            .get(guide_id)
            .and_then(|progress| progress.owners.get(owner))
    }

    pub fn workspace(&self) -> &TaskWorkspace {
        &self.workspace
    }

    pub fn complete(
        &mut self,
        guide: &TaskGuide,
        owner: &str,
        step_id: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        require_step(guide, step_id)?;
        let mut updated = self.clone();
        let state = updated.owner_mut(&guide.id, owner, now);
        state.skipped.remove(step_id);
        state.done.insert(step_id.to_owned());
        if state.selected_step.as_deref() == Some(step_id) {
            state.selected_step = None;
        }
        updated.persist_progress()?;
        *self = updated;
        Ok(())
    }

    pub fn skip(
        &mut self,
        guide: &TaskGuide,
        owner: &str,
        step_id: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let step = require_step(guide, step_id)?;
        if !step.optional {
            return Err(TaskStoreError::Message(
                "只有可选步骤可以直接跳过".to_owned(),
            ));
        }
        let mut updated = self.clone();
        let state = updated.owner_mut(&guide.id, owner, now);
        state.done.remove(step_id);
        state.skipped.insert(step_id.to_owned());
        if state.selected_step.as_deref() == Some(step_id) {
            state.selected_step = None;
        }
        updated.persist_progress()?;
        *self = updated;
        Ok(())
    }

    pub fn undo_step(
        &mut self,
        guide_id: &str,
        owner: &str,
        step_id: &str,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        let state = updated.owner_mut(guide_id, owner, now);
        state.done.remove(step_id);
        state.skipped.remove(step_id);
        updated.persist_progress()?;
        *self = updated;
        Ok(())
    }

    pub fn select_step(
        &mut self,
        guide_id: &str,
        owner: &str,
        step_id: Option<String>,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        let state = updated.owner_mut(guide_id, owner, now);
        state.selected_step = step_id;
        updated.persist_progress()?;
        *self = updated;
        Ok(())
    }

    pub fn restart(&mut self, guide_id: &str, owner: &str, now: i64) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        let progress = updated
            .progress
            .guides
            .entry(guide_id.to_owned())
            .or_default();
        progress.owners.remove(owner);
        progress.updated_at = now;
        updated.workspace.pending_target = updated
            .workspace
            .pending_target
            .take_if(|pending| pending.guide_id != guide_id);
        updated.persist_progress()?;
        updated.persist_workspace()?;
        *self = updated;
        Ok(())
    }

    pub fn pin(&mut self, guide_id: &str, pinned: bool, now: i64) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        if pinned {
            updated.workspace.pinned.insert(guide_id.to_owned());
            updated.workspace.expanded = Some(guide_id.to_owned());
        } else {
            updated.workspace.pinned.remove(guide_id);
            if updated.workspace.expanded.as_deref() == Some(guide_id) {
                updated.workspace.expanded = updated.workspace.pinned.iter().next().cloned();
            }
            if updated
                .workspace
                .pending_target
                .as_ref()
                .is_some_and(|pending| pending.guide_id == guide_id)
            {
                updated.workspace.pending_target = None;
            }
        }
        let _ = now;
        updated.persist_workspace()?;
        *self = updated;
        Ok(())
    }

    pub fn expand(&mut self, guide_id: &str) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        if updated.workspace.pinned.contains(guide_id) {
            updated.workspace.expanded = Some(guide_id.to_owned());
        }
        updated.persist_workspace()?;
        *self = updated;
        Ok(())
    }

    pub fn set_pending(
        &mut self,
        pending: Option<PendingTaskTarget>,
    ) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        updated.workspace.pending_target = pending;
        updated.persist_workspace()?;
        *self = updated;
        Ok(())
    }

    pub fn clear_pending(&mut self) -> Result<(), TaskStoreError> {
        self.set_pending(None)
    }

    pub fn retain_guides(&mut self, ids: &BTreeSet<String>) -> Result<(), TaskStoreError> {
        let mut updated = self.clone();
        updated.progress.guides.retain(|id, _| ids.contains(id));
        updated.workspace.pinned.retain(|id| ids.contains(id));
        if updated
            .workspace
            .expanded
            .as_ref()
            .is_some_and(|id| !ids.contains(id))
        {
            updated.workspace.expanded = updated.workspace.pinned.iter().next().cloned();
        }
        if updated
            .workspace
            .pending_target
            .as_ref()
            .is_some_and(|pending| !ids.contains(&pending.guide_id))
        {
            updated.workspace.pending_target = None;
        }
        updated.persist_progress()?;
        updated.persist_workspace()?;
        *self = updated;
        Ok(())
    }

    pub fn apply_updated_guide(
        &mut self,
        guide: &TaskGuide,
        now: i64,
    ) -> Result<(), TaskStoreError> {
        let valid: BTreeSet<&str> = guide.steps.iter().map(|step| step.id.as_str()).collect();
        let mut updated = self.clone();
        if let Some(progress) = updated.progress.guides.get_mut(&guide.id) {
            for owner in progress.owners.values_mut() {
                owner.done.retain(|id| valid.contains(id.as_str()));
                owner.skipped.retain(|id| valid.contains(id.as_str()));
                if owner
                    .selected_step
                    .as_ref()
                    .is_some_and(|id| !valid.contains(id.as_str()))
                {
                    owner.selected_step = None;
                }
            }
            progress.updated_at = now;
        }
        updated.persist_progress()?;
        *self = updated;
        Ok(())
    }

    fn owner_mut(&mut self, guide_id: &str, owner: &str, now: i64) -> &mut OwnerProgress {
        let progress = self.progress.guides.entry(guide_id.to_owned()).or_default();
        progress.updated_at = now;
        progress.owners.entry(owner.to_owned()).or_default()
    }

    fn persist_progress(&mut self) -> Result<(), TaskStoreError> {
        let previous = self.progress.clone();
        let text = serde_json::to_string_pretty(&self.progress)
            .map_err(|error| TaskStoreError::Message(error.to_string()))?;
        if let Err(error) = write_atomic(&self.progress_path, text.as_bytes()) {
            self.progress = previous;
            return Err(error.into());
        }
        Ok(())
    }

    fn persist_workspace(&mut self) -> Result<(), TaskStoreError> {
        let text = serde_json::to_string_pretty(&self.workspace)
            .map_err(|error| TaskStoreError::Message(error.to_string()))?;
        write_atomic(&self.workspace_path, text.as_bytes()).map_err(Into::into)
    }
}

fn require_step<'a>(guide: &'a TaskGuide, step_id: &str) -> Result<&'a TaskStep, TaskStoreError> {
    guide
        .steps
        .iter()
        .find(|step| step.id == step_id)
        .ok_or_else(|| TaskStoreError::Message("任务步骤不存在".to_owned()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    if let Err(error) = fs::rename(&temp, path) {
        if !path.exists() {
            return Err(error);
        }
        let backup = path.with_extension("json.bak");
        let _ = fs::remove_file(&backup);
        fs::rename(path, &backup)?;
        if let Err(error) = fs::rename(&temp, path) {
            let _ = fs::rename(&backup, path);
            return Err(error);
        }
        let _ = fs::remove_file(backup);
    }
    Ok(())
}
