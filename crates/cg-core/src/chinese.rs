use serde::{Deserialize, Serialize};
use std::sync::{Mutex, OnceLock};
use zhhz::{Config, Converter};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChineseScript {
    Simplified,
    #[default]
    Traditional,
}

pub fn convert(text: &str, from: ChineseScript, to: ChineseScript) -> String {
    if from == to {
        return text.to_owned();
    }
    let converter = match (from, to) {
        (ChineseScript::Simplified, ChineseScript::Traditional) => {
            static CONVERTER: OnceLock<Mutex<Converter>> = OnceLock::new();
            CONVERTER.get_or_init(|| Mutex::new(Converter::new(Config::S2twp)))
        }
        (ChineseScript::Traditional, ChineseScript::Simplified) => {
            static CONVERTER: OnceLock<Mutex<Converter>> = OnceLock::new();
            CONVERTER.get_or_init(|| Mutex::new(Converter::new(Config::Tw2s)))
        }
        _ => return text.to_owned(),
    };
    converter
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .convert(text)
}

pub fn ui_text(text: &str, target: ChineseScript) -> String {
    convert(text, ChineseScript::Simplified, target)
}

pub fn game_text(text: &str, target: ChineseScript) -> String {
    convert(text, ChineseScript::Traditional, target)
}

/// Shared by nearby suggestions and live NPC detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NpcNameQuery {
    normalized: String,
    pub exact: bool,
}

impl NpcNameQuery {
    pub fn new(name: &str, exact: bool) -> Option<Self> {
        let normalized = normalize_npc_name(name);
        (!normalized.is_empty()).then_some(Self { normalized, exact })
    }

    pub fn matches(&self, name: &str) -> bool {
        let candidate = normalize_npc_name(name);
        if self.exact {
            candidate == self.normalized
        } else {
            candidate.contains(&self.normalized)
        }
    }
}

pub fn normalize_npc_name(name: &str) -> String {
    let simplified = convert(
        name.trim(),
        ChineseScript::Traditional,
        ChineseScript::Simplified,
    );
    simplified
        .chars()
        .flat_map(|ch| {
            let mapped = match ch {
                '\u{3000}' => ' ',
                '\u{FF01}'..='\u{FF5E}' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
                _ => ch,
            };
            mapped.to_lowercase()
        })
        .collect()
}
