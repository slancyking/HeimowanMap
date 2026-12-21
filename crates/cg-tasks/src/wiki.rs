use crate::model::{TaskSource, TaskTargetKind};
use thiserror::Error;

pub mod gamerch;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WikiPage {
    pub url: String,
    pub title: String,
    pub html: String,
    pub fetched_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedTask {
    pub draft: DraftTaskGuide,
    pub issues: Vec<ImportIssue>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftTaskGuide {
    pub title: String,
    pub summary: String,
    pub source: TaskSource,
    pub steps: Vec<TaskDraftStep>,
    pub issues: Vec<ImportIssue>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDraftStep {
    pub title: String,
    pub instruction: String,
    pub optional: bool,
    pub candidates: Vec<TargetCandidate>,
    pub branches: Vec<TaskDraftBranch>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskDraftBranch {
    pub label: String,
    pub instruction: String,
    pub candidates: Vec<TargetCandidate>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetCandidate {
    pub map_name: String,
    pub label: String,
    pub kind: TaskTargetKind,
    pub east: Option<i32>,
    pub south: Option<i32>,
    pub source_text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportIssue {
    pub kind: ImportIssueKind,
    pub step_index: Option<usize>,
    pub field: Option<String>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportIssueKind {
    UnknownMap,
    CoordinateOutOfBounds,
    AmbiguousCoordinate,
    MissingCoordinate,
    ParserWarning,
}

pub trait WikiAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    fn matches(&self, url: &str) -> bool;
    fn parse(&self, page: &WikiPage) -> Result<ParsedTask, WikiParseError>;
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{message}")]
pub struct WikiParseError {
    pub message: String,
}

impl WikiParseError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Extension point for verified site adapters. No generic heuristic adapter is registered:
/// an unsupported site must be reported instead of silently creating false steps.
#[derive(Default)]
pub struct WikiAdapterRegistry {
    adapters: Vec<Box<dyn WikiAdapter>>,
}

impl WikiAdapterRegistry {
    pub fn new(adapters: Vec<Box<dyn WikiAdapter>>) -> Result<Self, &'static str> {
        for (index, left) in adapters.iter().enumerate() {
            for right in adapters.iter().skip(index + 1) {
                if (0..=2).any(|sample| {
                    let url = [
                        "https://gamerch.com/blue-cg/1",
                        "https://example.com/a",
                        "http://x.test/",
                    ][sample];
                    left.matches(url) && right.matches(url)
                }) {
                    return Err("Wiki 适配器匹配范围重叠");
                }
            }
        }
        Ok(Self { adapters })
    }

    pub fn parse(&self, page: &WikiPage) -> Result<ParsedTask, WikiParseError> {
        let adapter = self
            .adapters
            .iter()
            .find(|adapter| adapter.matches(&page.url))
            .ok_or_else(|| {
                WikiParseError::new("尚未支持这个 Wiki 站点，可粘贴正文或手动创建任务")
            })?;
        adapter.parse(page)
    }

    pub fn bundled() -> Self {
        Self {
            adapters: vec![Box::new(gamerch::GamerchBlueCgV1)],
        }
    }
}
