use cg_core::chinese::{game_text, ui_text, ChineseScript};

#[test]
fn converts_game_text_from_traditional_to_simplified() {
    assert_eq!(
        game_text("法蘭城與遺失物使者", ChineseScript::Simplified),
        "法兰城与遗失物使者"
    );
}

#[test]
fn converts_ui_text_from_simplified_to_taiwan_traditional() {
    assert_eq!(
        ui_text("游戏设置与鼠标", ChineseScript::Traditional),
        "遊戲設定與滑鼠"
    );
}

#[test]
fn selecting_the_source_script_preserves_text() {
    assert_eq!(game_text("法蘭城", ChineseScript::Traditional), "法蘭城");
    assert_eq!(ui_text("游戏设置", ChineseScript::Simplified), "游戏设置");
}

#[test]
fn default_chinese_script_is_traditional() {
    assert_eq!(ChineseScript::default(), ChineseScript::Traditional);
}
