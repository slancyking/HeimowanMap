use crate::model::{TaskGuide, TASK_SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const TASK_SHARE_FORMAT: &str = "heimowan-task";
const SHARE_SCHEMA_VERSION: u32 = 1;
const MAX_SHARE_BYTES: usize = 2 * 1024 * 1024;
const FENCE_START: &str = "```heimowan-task";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct TaskShareEnvelope {
    format: String,
    schema_version: u32,
    task: TaskGuide,
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ShareError {
    #[error("分享内容超过 2 MiB")]
    TooLarge,
    #[error("没有找到任务分享明文")]
    Missing,
    #[error("分享内容包含多个任务数据块，请只保留一个")]
    MultipleBlocks,
    #[error("不是受支持的任务分享格式")]
    UnsupportedFormat,
    #[error("任务分享格式版本 {0} 较新或不受支持，请升级工具")]
    UnsupportedVersion(u32),
    #[error("任务分享明文格式无效：{0}")]
    Invalid(String),
    #[error("任务内容无效：{0}")]
    InvalidTask(String),
}

pub fn render_share_markdown(guide: &TaskGuide) -> Result<String, ShareError> {
    if guide.title.trim().is_empty() {
        return Err(ShareError::InvalidTask("任务标题不能为空".to_owned()));
    }
    let envelope = TaskShareEnvelope {
        format: TASK_SHARE_FORMAT.to_owned(),
        schema_version: SHARE_SCHEMA_VERSION,
        task: guide.clone(),
    };
    let json = serde_json::to_string_pretty(&envelope)
        .map_err(|error| ShareError::Invalid(error.to_string()))?;
    let mut output = String::new();
    output.push_str("<!-- 黑魔丸任务分享稿，由工具生成；导入时请保留末尾数据块。 -->\n");
    output.push_str(&format!("# {}\n\n", markdown_inline(&guide.title)));
    if let Some(url) = &guide.source.url {
        output.push_str(&format!("来源：{url}\n\n"));
    }
    if !guide.summary.is_empty() {
        output.push_str(&format!("{}\n\n", guide.summary));
    }
    output.push_str("## 步骤\n\n");
    for (index, step) in guide.steps.iter().enumerate() {
        output.push_str(&format!(
            "### {}. {}{}\n\n",
            index + 1,
            markdown_inline(&step.title),
            if step.optional { "（可选）" } else { "" }
        ));
        if !step.instruction.is_empty() {
            output.push_str(&step.instruction);
            output.push_str("\n\n");
        }
        for target in &step.targets {
            output.push_str(&format!(
                "- {} · {}",
                markdown_inline(&target.label),
                markdown_inline(&target.map.map_name)
            ));
            if let Some(cell) = target.cell {
                output.push_str(&format!(" · 东 {}，南 {}", cell.east, cell.south));
            } else {
                output.push_str(" · 无法精确寻路");
            }
            if !target.note.is_empty() {
                output.push_str(&format!(" · {}", markdown_inline(&target.note)));
            }
            output.push('\n');
        }
        if !step.targets.is_empty() {
            output.push('\n');
        }
        for branch in &step.branches {
            output.push_str(&format!(
                "- **{}.** {}\n",
                markdown_inline(&branch.label),
                markdown_inline(&branch.instruction)
            ));
            for target in &branch.targets {
                output.push_str(&format!(
                    "  - {} · {}",
                    markdown_inline(&target.label),
                    markdown_inline(&target.map.map_name)
                ));
                if let Some(cell) = target.cell {
                    output.push_str(&format!(" · 东 {}，南 {}", cell.east, cell.south));
                }
                output.push('\n');
            }
        }
        if !step.branches.is_empty() {
            output.push('\n');
        }
    }
    output.push_str(&format!("{FENCE_START}\n{json}\n```\n"));
    if output.len() > MAX_SHARE_BYTES {
        return Err(ShareError::TooLarge);
    }
    Ok(output)
}

pub fn parse_shared_task(text: &str) -> Result<TaskGuide, ShareError> {
    if text.len() > MAX_SHARE_BYTES {
        return Err(ShareError::TooLarge);
    }
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut blocks = Vec::new();
    let mut offset = 0;
    while let Some(relative) = text[offset..].find(FENCE_START) {
        let start = offset + relative + FENCE_START.len();
        let line_end = text[start..]
            .find('\n')
            .map(|position| start + position + 1)
            .ok_or(ShareError::Invalid("数据块缺少正文".to_owned()))?;
        let end = text[line_end..]
            .find("\n```")
            .map(|position| line_end + position)
            .ok_or(ShareError::Invalid("数据块没有结束标记".to_owned()))?;
        blocks.push(&text[line_end..end]);
        offset = end + 4;
    }
    if blocks.len() > 1 {
        return Err(ShareError::MultipleBlocks);
    }
    let json = if let Some(block) = blocks.first() {
        block.trim()
    } else {
        let trimmed = text.trim();
        if trimmed.starts_with('{') && trimmed.ends_with('}') {
            trimmed
        } else {
            let start = text.find('{').ok_or(ShareError::Missing)?;
            let end = text.rfind('}').ok_or(ShareError::Missing)?;
            if end <= start {
                return Err(ShareError::Missing);
            }
            text[start..=end].trim()
        }
    };
    let value: serde_json::Value =
        serde_json::from_str(json).map_err(|error| ShareError::Invalid(error.to_string()))?;
    if value.get("format").and_then(|value| value.as_str()) == Some(TASK_SHARE_FORMAT) {
        let version = value
            .get("schema_version")
            .and_then(|value| value.as_u64())
            .ok_or_else(|| ShareError::Invalid("缺少分享格式版本".to_owned()))?;
        if version != u64::from(SHARE_SCHEMA_VERSION) {
            return Err(ShareError::UnsupportedVersion(version as u32));
        }
        let mut envelope: TaskShareEnvelope = serde_json::from_value(value)
            .map_err(|error| ShareError::Invalid(error.to_string()))?;
        envelope
            .task
            .validate_and_normalize()
            .map_err(|error| ShareError::InvalidTask(error.to_string()))?;
        Ok(envelope.task)
    } else if value.get("format").is_some() {
        Err(ShareError::UnsupportedFormat)
    } else if value.get("schema_version").and_then(|value| value.as_u64())
        == Some(u64::from(TASK_SCHEMA_VERSION))
    {
        let mut guide: TaskGuide = serde_json::from_value(value)
            .map_err(|error| ShareError::Invalid(error.to_string()))?;
        guide
            .validate_and_normalize()
            .map_err(|error| ShareError::InvalidTask(error.to_string()))?;
        Ok(guide)
    } else {
        Err(ShareError::UnsupportedFormat)
    }
}

fn markdown_inline(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
        .replace('\\', "\\\\")
        .replace('*', "\\*")
        .replace('_', "\\_")
        .replace('#', "\\#")
}
