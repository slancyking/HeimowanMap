use crate::model::{TaskDraft, TaskGuide, TaskValidationError};
use crate::share::render_share_markdown;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use thiserror::Error;

const TASK_FILE: &str = "task.json";
const SHARE_FILE: &str = "share.md";
const TRASH_DIR: &str = ".trash";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLoadIssue {
    pub folder: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedLocation {
    pub guide_id: String,
    pub folder: PathBuf,
}

#[derive(Debug, Error)]
pub enum TaskStoreError {
    #[error("{0}")]
    Validation(#[from] TaskValidationError),
    #[error("{0}")]
    Share(#[from] crate::share::ShareError),
    #[error("文件操作失败：{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Message(String),
}

struct LoadedGuide {
    guide: TaskGuide,
    folder: PathBuf,
}

pub struct TaskLibrary {
    root: PathBuf,
    guides: Vec<LoadedGuide>,
    issues: Vec<TaskLoadIssue>,
}

impl TaskLibrary {
    pub fn load(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        let mut library = Self {
            root,
            guides: Vec::new(),
            issues: Vec::new(),
        };
        library.cleanup_trash(now_unix());
        let Ok(entries) = fs::read_dir(&library.root) else {
            return library;
        };
        for entry in entries.flatten() {
            let folder = entry.path();
            let Some(folder_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if folder_name.starts_with('.') || !folder.is_dir() {
                continue;
            }
            let task_path = folder.join(TASK_FILE);
            let result = (|| -> Result<TaskGuide, String> {
                let text = fs::read_to_string(&task_path)
                    .map_err(|error| format!("无法读取 {TASK_FILE}：{error}"))?;
                let mut guide: TaskGuide = serde_json::from_str(&text)
                    .map_err(|error| format!("{TASK_FILE} 不是有效的任务数据：{error}"))?;
                guide
                    .validate_and_normalize()
                    .map_err(|error| error.to_string())?;
                Ok(guide)
            })();
            match result {
                Ok(guide) => library.guides.push(LoadedGuide { guide, folder }),
                Err(message) => library.issues.push(TaskLoadIssue {
                    folder: folder_name,
                    message,
                }),
            }
        }
        let mut counts = std::collections::BTreeMap::<String, usize>::new();
        for loaded in &library.guides {
            *counts.entry(loaded.guide.id.clone()).or_default() += 1;
        }
        let duplicates: std::collections::HashSet<String> = counts
            .into_iter()
            .filter_map(|(id, count)| (count > 1).then_some(id))
            .collect();
        if !duplicates.is_empty() {
            let mut kept = Vec::new();
            for loaded in library.guides {
                if duplicates.contains(&loaded.guide.id) {
                    library.issues.push(TaskLoadIssue {
                        folder: loaded
                            .folder
                            .file_name()
                            .and_then(|name| name.to_str())
                            .unwrap_or("?")
                            .to_owned(),
                        message: format!("任务 ID {} 在多个文件夹中重复", loaded.guide.id),
                    });
                } else {
                    kept.push(loaded);
                }
            }
            library.guides = kept;
        }
        library.guides.sort_by(|left, right| {
            left.guide
                .title
                .to_lowercase()
                .cmp(&right.guide.title.to_lowercase())
                .then_with(|| left.guide.id.cmp(&right.guide.id))
        });
        library
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn guides(&self) -> impl Iterator<Item = &TaskGuide> {
        self.guides.iter().map(|loaded| &loaded.guide)
    }

    pub fn get(&self, id: &str) -> Option<&TaskGuide> {
        self.guides
            .iter()
            .find(|loaded| loaded.guide.id == id)
            .map(|loaded| &loaded.guide)
    }

    pub fn folder_for(&self, id: &str) -> Option<&Path> {
        self.guides
            .iter()
            .find(|loaded| loaded.guide.id == id)
            .map(|loaded| loaded.folder.as_path())
    }

    pub fn issues(&self) -> &[TaskLoadIssue] {
        &self.issues
    }

    pub fn save_new(
        &mut self,
        mut draft: TaskDraft,
        now: i64,
    ) -> Result<TaskGuide, TaskStoreError> {
        draft.validate_and_normalize()?;
        fs::create_dir_all(&self.root)?;
        let mut suffix = self.guides.len() + 1;
        let id = loop {
            let candidate = format!("task:{now}:{suffix}");
            if self.get(&candidate).is_none() {
                break candidate;
            }
            suffix += 1;
        };
        self.insert_new(draft, id, now)
    }

    pub fn save_new_with_id(
        &mut self,
        draft: TaskDraft,
        id: String,
        now: i64,
    ) -> Result<TaskGuide, TaskStoreError> {
        if self.get(&id).is_some() {
            return Err(TaskStoreError::Message(
                "已有相同 ID 的任务，不能重复导入".to_owned(),
            ));
        }
        self.insert_new(draft, id, now)
    }

    fn insert_new(
        &mut self,
        mut draft: TaskDraft,
        id: String,
        now: i64,
    ) -> Result<TaskGuide, TaskStoreError> {
        draft.validate_and_normalize()?;
        fs::create_dir_all(&self.root)?;
        let guide = draft.into_guide(id, now, now)?;
        let folder = self.allocate_folder(&guide.title, None);
        let created = !folder.exists();
        fs::create_dir(&folder)?;
        let result = write_task_folder(&folder, &guide);
        if let Err(error) = result {
            if created {
                let _ = fs::remove_dir_all(&folder);
            }
            return Err(error);
        }
        self.guides.push(LoadedGuide {
            guide: guide.clone(),
            folder,
        });
        self.sort();
        Ok(guide)
    }

    pub fn save_existing(&mut self, mut guide: TaskGuide) -> Result<SavedLocation, TaskStoreError> {
        guide.validate_and_normalize()?;
        let index = self
            .guides
            .iter()
            .position(|loaded| loaded.guide.id == guide.id)
            .ok_or_else(|| TaskStoreError::Message("要保存的任务不存在".to_owned()))?;
        let old_folder = self.guides[index].folder.clone();
        let old_title = self.guides[index].guide.title.clone();
        let desired_base = sanitize_folder_name(&guide.title);
        let keep_existing = old_title == guide.title
            && old_folder
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name == desired_base || name.starts_with(&format!("{desired_base} ("))
                });
        let desired_folder = if keep_existing {
            old_folder.clone()
        } else {
            self.allocate_folder(&guide.title, Some(&old_folder))
        };
        let mut moved = false;
        if desired_folder != old_folder {
            fs::rename(&old_folder, &desired_folder)?;
            moved = true;
        }
        if let Err(error) = write_task_folder(&desired_folder, &guide) {
            if moved {
                let _ = fs::rename(&desired_folder, &old_folder);
            }
            return Err(error);
        }
        let saved_id = guide.id.clone();
        self.guides[index] = LoadedGuide {
            guide,
            folder: desired_folder.clone(),
        };
        self.sort();
        Ok(SavedLocation {
            guide_id: saved_id,
            folder: desired_folder,
        })
    }

    pub fn delete_and_recycle(&mut self, id: &str, now: i64) -> Result<(), TaskStoreError> {
        let index = self
            .guides
            .iter()
            .position(|loaded| loaded.guide.id == id)
            .ok_or_else(|| TaskStoreError::Message("要删除的任务不存在".to_owned()))?;
        let folder = self.guides[index].folder.clone();
        let trash = self.root.join(TRASH_DIR);
        fs::create_dir_all(&trash)?;
        let base = folder
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("task");
        let mut destination = trash.join(format!("{base}-{now}"));
        let mut suffix = 2;
        while destination.exists() {
            destination = trash.join(format!("{base}-{now}-{suffix}"));
            suffix += 1;
        }
        fs::rename(&folder, &destination)?;
        self.guides.remove(index);
        Ok(())
    }

    fn sort(&mut self) {
        self.guides.sort_by(|left, right| {
            left.guide
                .title
                .to_lowercase()
                .cmp(&right.guide.title.to_lowercase())
                .then_with(|| left.guide.id.cmp(&right.guide.id))
        });
    }

    fn allocate_folder(&self, title: &str, excluding: Option<&Path>) -> PathBuf {
        let base = sanitize_folder_name(title);
        let mut candidate = self.root.join(&base);
        let mut suffix = 2;
        while candidate.exists() && excluding != Some(candidate.as_path()) {
            candidate = self.root.join(format!("{base} ({suffix})"));
            suffix += 1;
        }
        candidate
    }

    fn cleanup_trash(&self, now: i64) {
        let Ok(entries) = fs::read_dir(self.root.join(TRASH_DIR)) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let modified = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map(|duration| duration.as_secs() as i64);
            let old_by_name = entry
                .file_name()
                .to_str()
                .and_then(|name| name.rsplit('-').next())
                .and_then(|tail| tail.parse::<i64>().ok())
                .is_some_and(|stamp| now.saturating_sub(stamp) > 30 * 86_400);
            if old_by_name || modified.is_some_and(|stamp| now.saturating_sub(stamp) > 30 * 86_400)
            {
                if metadata.is_dir() {
                    let _ = fs::remove_dir_all(path);
                } else {
                    let _ = fs::remove_file(path);
                }
            }
        }
    }
}

pub fn folder_name(title: &str) -> String {
    sanitize_folder_name(title)
}

fn sanitize_folder_name(title: &str) -> String {
    let invalid = |character: char| {
        character.is_control()
            || matches!(
                character,
                '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
            )
    };
    let mut cleaned: String = title
        .trim()
        .chars()
        .map(|character| if invalid(character) { '_' } else { character })
        .take(80)
        .collect();
    cleaned = cleaned.trim_end_matches([' ', '.']).to_owned();
    if cleaned.is_empty() {
        cleaned = "task".to_owned();
    }
    let upper = cleaned.to_ascii_uppercase();
    let reserved = matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if reserved {
        format!("_{cleaned}")
    } else {
        cleaned
    }
}

fn write_task_folder(folder: &Path, guide: &TaskGuide) -> Result<(), TaskStoreError> {
    let json = serde_json::to_string_pretty(guide)
        .map_err(|error| TaskStoreError::Message(format!("无法生成任务数据：{error}")))?;
    let share = render_share_markdown(guide)?;
    atomic_write(&folder.join(TASK_FILE), json.as_bytes())?;
    atomic_write(&folder.join(SHARE_FILE), share.as_bytes())?;
    Ok(())
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), TaskStoreError> {
    let temp = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
    ));
    let mut file = fs::File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    if !path.exists() {
        fs::rename(&temp, path)?;
        return Ok(());
    }
    let backup = path.with_extension(format!(
        "{}.bak",
        path.extension()
            .and_then(|value| value.to_str())
            .unwrap_or("")
    ));
    if backup.exists() {
        fs::remove_file(&backup)?;
    }
    fs::rename(path, &backup)?;
    if let Err(error) = fs::rename(&temp, path) {
        let _ = fs::rename(&backup, path);
        return Err(error.into());
    }
    let _ = fs::remove_file(backup);
    Ok(())
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|_| Duration::from_secs(0))
        .as_secs() as i64
}
