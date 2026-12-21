//! Versioned, local-first task guides and plaintext sharing.

pub mod model;
pub mod progress;
pub mod share;
pub mod storage;
pub mod wiki;

pub use model::{
    TaskBranch, TaskDraft, TaskGuide, TaskMapRef, TaskSource, TaskStep, TaskTarget, TaskTargetKind,
    TASK_SCHEMA_VERSION,
};
pub use progress::{GuideProgress, OwnerProgress, TaskLocalStore, TaskProgressFile, TaskWorkspace};
pub use share::{parse_shared_task, render_share_markdown, ShareError};
pub use storage::{folder_name, SavedLocation, TaskLibrary, TaskLoadIssue, TaskStoreError};
pub use wiki::{
    DraftTaskGuide, ImportIssue, ImportIssueKind, ParsedTask, TargetCandidate, TaskDraftStep,
    WikiAdapter, WikiAdapterRegistry, WikiPage, WikiParseError,
};
