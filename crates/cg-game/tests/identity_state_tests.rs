use cg_core::Cell;
use cg_game::identity::{
    decode_character_name, decode_line_name, extract_character_name, extract_line_name,
    format_display_name, Identity, MemoryIdentity,
};
use cg_game::session::{ConnectionState, DetectionTracker, PollInput};

fn big5(text: &str) -> Vec<u8> {
    encoding_rs::BIG5.encode(text).0.into_owned()
}

#[test]
fn title_with_map_and_name_is_online_while_bluecg_or_line_only_is_offline() {
    assert_eq!(
        ConnectionState::from_title("BlueCG [露比 I] Map:法兰城 Name:小黑-A Hp:100"),
        ConnectionState::Online
    );
    assert_eq!(
        ConnectionState::from_title("BlueCG"),
        ConnectionState::WaitingForLogin
    );
    assert_eq!(
        ConnectionState::from_title("BlueCG [露比 I]"),
        ConnectionState::WaitingForLogin
    );
}

#[test]
fn legacy_title_requires_verified_memory_state_to_be_online() {
    let mut tracker = DetectionTracker::default();
    tracker.start(2800);
    let title = "Blue V.0615 [狮子座 II]";

    tracker.observe_with_memory_login(
        PollInput {
            process_id: 2800,
            title,
            memory_identity: None,
            map_path: None,
        },
        false,
    );
    assert_eq!(tracker.connection(), ConnectionState::WaitingForLogin);

    let identity = MemoryIdentity {
        line_name: "狮子座".into(),
        character_name: "老客户端角色".into(),
    };
    tracker.observe_with_memory_login(
        PollInput {
            process_id: 2800,
            title,
            memory_identity: Some(&identity),
            map_path: None,
        },
        true,
    );
    assert_eq!(tracker.connection(), ConnectionState::Online);
    assert_eq!(tracker.visible_map_path(), None);
    assert_eq!(tracker.display_name(), "狮子座 II · 老客户端角色");

    tracker.observe_with_memory_login(
        PollInput {
            process_id: 2800,
            title,
            memory_identity: Some(&identity),
            map_path: Some("map\\0\\1500.dat"),
        },
        true,
    );
    assert_eq!(tracker.connection(), ConnectionState::Online);
    assert_eq!(tracker.visible_map_path(), Some("map\\0\\1500.dat"));
    assert_eq!(tracker.display_name(), "狮子座 II · 老客户端角色");
}

#[test]
fn full_line_name_is_taken_from_the_title_brackets() {
    assert_eq!(
        extract_line_name("Blue V.0615 [露比 I] Map:法兰城 Name:小黑-A", "露比"),
        "露比 I"
    );
    assert_eq!(extract_line_name("Blue V.0615", "露比"), "露比");
}

#[test]
fn big5_buffers_stop_at_their_verified_terminators_and_nuls() {
    let line = big5("露比】，本伺服無特殊限制");
    assert_eq!(decode_line_name(&line), "露比");

    let character = big5("小黑-啵唧\0後面的殘留資料");
    assert_eq!(decode_character_name(&character), "小黑-啵唧");
}

#[test]
fn character_name_falls_back_to_the_window_title() {
    assert_eq!(
        extract_character_name("BlueCG [露比 I] Map:法兰城 Name:小黑-A Hp:2170 Mp:1005 Lv:132"),
        "小黑-A"
    );
}

#[test]
fn memory_character_name_is_preferred_but_title_can_supply_it() {
    let title = "BlueCG [露比 I] Map:竞技场 Name:标题角色 Hp:100 Mp:100 Lv:100 Exp:0";
    let from_memory = Identity::resolve(
        title,
        Some(&MemoryIdentity {
            line_name: "露比".into(),
            character_name: "内存角色".into(),
        }),
    );
    assert_eq!(from_memory.line_name, "露比 I");
    assert_eq!(from_memory.character_name, "内存角色");

    let from_title = Identity::resolve(
        title,
        Some(&MemoryIdentity {
            line_name: "露比".into(),
            character_name: String::new(),
        }),
    );
    assert_eq!(from_title.character_name, "标题角色");
}

#[test]
fn display_name_uses_the_full_line_and_character_name() {
    assert_eq!(format_display_name("露比 I", "小黑-A"), "露比 I · 小黑-A");
    assert_eq!(format_display_name("露比 I", ""), "露比 I");
    assert_eq!(format_display_name("", "小黑-A"), "小黑-A");
}

#[test]
fn logout_hides_the_map_but_preserves_the_navigation_target_for_same_map_login() {
    let mut tracker = DetectionTracker::default();
    tracker.start(42);
    tracker.set_target(Some(Cell::new(8, 9)));
    tracker.select_item(Some("npc:8:9".into()));

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:随机迷宫 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: Some("map\\1\\3\\2855.dat"),
    });
    assert_eq!(tracker.connection(), ConnectionState::Online);
    assert_eq!(tracker.visible_map_path(), Some("map\\1\\3\\2855.dat"));

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I]",
        memory_identity: None,
        map_path: None,
    });
    assert_eq!(tracker.connection(), ConnectionState::WaitingForLogin);
    assert_eq!(tracker.visible_map_path(), None);
    assert_eq!(tracker.target(), Some(Cell::new(8, 9)));
    assert_eq!(tracker.selected_item(), Some("npc:8:9"));

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:随机迷宫 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: Some("map\\1\\3\\2855.dat"),
    });
    assert_eq!(tracker.connection(), ConnectionState::Online);
    assert_eq!(tracker.target(), Some(Cell::new(8, 9)));
}

#[test]
fn entering_a_different_map_clears_the_old_navigation_target() {
    let mut tracker = DetectionTracker::default();
    tracker.start(42);
    tracker.set_target(Some(Cell::new(8, 9)));
    tracker.select_item(Some("npc:8:9".into()));

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:旧地图 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: Some("map\\0\\1.dat"),
    });
    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:新地图 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: Some("map\\0\\2.dat"),
    });

    assert_eq!(tracker.target(), None);
    assert_eq!(tracker.selected_item(), None);
    assert_eq!(tracker.visible_map_path(), Some("map\\0\\2.dat"));
}

#[test]
fn battle_transition_with_map_id_zero_keeps_the_current_scene() {
    let mut tracker = DetectionTracker::default();
    tracker.start(42);
    tracker.set_target(Some(Cell::new(8, 9)));
    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:哥拉尔镇 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: Some("map\\0\\43100.dat"),
    });

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:哥拉尔镇 Name:小黑-A Hp:100",
        memory_identity: None,
        map_path: None,
    });

    assert_eq!(tracker.connection(), ConnectionState::Online);
    assert_eq!(tracker.visible_map_path(), Some("map\\0\\43100.dat"));
    assert_eq!(tracker.target(), Some(Cell::new(8, 9)));
}

#[test]
fn changing_accounts_updates_the_selected_window_display() {
    let mut tracker = DetectionTracker::default();
    tracker.start(42);
    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:竞技场 Name:旧角色 Hp:100",
        memory_identity: None,
        map_path: Some("map\\0\\1.dat"),
    });
    assert_eq!(tracker.display_name(), "露比 I · 旧角色");

    tracker.observe(PollInput {
        process_id: 42,
        title: "BlueCG [露比 I] Map:竞技场 Name:新角色 Hp:100",
        memory_identity: None,
        map_path: Some("map\\0\\1.dat"),
    });
    assert_eq!(tracker.display_name(), "露比 I · 新角色");
    assert_eq!(tracker.connection(), ConnectionState::Online);
}
