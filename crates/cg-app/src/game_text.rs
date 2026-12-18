use cg_core::chinese::{game_text, ui_text};
use cg_settings::GameTextScript;

pub fn display_text(text: &str, script: GameTextScript) -> String {
    game_text(text, script)
}

pub fn display_ui_text(text: &str, script: GameTextScript) -> String {
    ui_text(text, script)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_traditional_game_names_to_simplified_phrases() {
        assert_eq!(display_text("法蘭城", GameTextScript::Simplified), "法兰城");
        assert_eq!(
            display_text("遺失物使者", GameTextScript::Simplified),
            "遗失物使者"
        );
        assert_eq!(
            display_text("雲煙之谷2標高800M", GameTextScript::Simplified),
            "云烟之谷2标高800M"
        );
    }

    #[test]
    fn traditional_mode_preserves_the_original_game_text() {
        assert_eq!(
            display_text("法蘭城", GameTextScript::Traditional),
            "法蘭城"
        );
    }
}
