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
