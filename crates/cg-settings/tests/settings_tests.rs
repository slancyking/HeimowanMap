use cg_clues::MapClue;
use cg_core::ClientKind;
use cg_settings::{
    import_legacy_cg_stair_finder, GameTextScript, Settings, SettingsStore, UpdateSource,
    WindowBounds,
};
use std::fs;
use tempfile::tempdir;

#[test]
fn missing_file_loads_defaults_without_creating_file() {
    let root = tempdir().unwrap();
    let store = SettingsStore::new(
        root.path().join("portable.json"),
        root.path().join("fallback.json"),
    );
    let settings = store.load();
    assert_eq!(Settings::default(), settings);
    assert!(settings.npc_visible);
    assert!(settings.follow_player);
    assert!(settings.stair_guidance);
    assert!(!root.path().join("portable.json").exists());
}

#[test]
fn gathering_overlay_defaults_to_hidden_and_round_trips() {
    let settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(!settings.gathering_visible);
    assert!(settings.gathering_mining_visible);
    assert!(settings.gathering_hunting_visible);
    assert!(settings.gathering_logging_visible);
    assert!(settings.gathering_cutting_visible);
    let enabled = Settings {
        gathering_visible: true,
        gathering_hunting_visible: false,
        gathering_cutting_visible: false,
        ..Settings::default()
    };
    let encoded = serde_json::to_string(&enabled).unwrap();
    let decoded: Settings = serde_json::from_str(&encoded).unwrap();
    assert!(decoded.gathering_visible);
    assert!(decoded.gathering_mining_visible);
    assert!(!decoded.gathering_hunting_visible);
    assert!(decoded.gathering_logging_visible);
    assert!(!decoded.gathering_cutting_visible);

    // Existing files written before category filters existed keep the old
    // checked master switch and gain the new full-display defaults.
    let migrated: Settings = serde_json::from_str(r#"{"gathering_visible":true}"#).unwrap();
    assert!(migrated.gathering_visible);
    assert!(migrated.gathering_mining_visible);
    assert!(migrated.gathering_hunting_visible);
    assert!(migrated.gathering_logging_visible);
    assert!(migrated.gathering_cutting_visible);
}

#[test]
fn player_annotation_layers_default_on_and_toggle_independently() {
    let defaults: Settings = serde_json::from_str("{}").unwrap();
    assert!(defaults.annotation_npc_visible);
    assert!(defaults.annotation_gathering_visible);
    assert!(defaults.annotation_monster_visible);
    assert!(defaults.annotation_event_visible);
    let settings = Settings {
        annotation_npc_visible: false,
        annotation_monster_visible: false,
        ..Settings::default()
    };
    let decoded: Settings =
        serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
    assert!(!decoded.annotation_npc_visible);
    assert!(decoded.annotation_gathering_visible);
    assert!(!decoded.annotation_monster_visible);
    assert!(decoded.annotation_event_visible);
}

#[test]
fn game_text_defaults_to_traditional_and_round_trips_simplified() {
    let root = tempdir().unwrap();
    let portable = root.path().join("settings.json");
    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));

    assert_eq!(
        Settings::default().game_text_script,
        GameTextScript::Traditional
    );
    let settings = Settings {
        game_text_script: GameTextScript::Simplified,
        ..Settings::default()
    };
    store.save(&settings).unwrap();
    assert_eq!(store.load().game_text_script, GameTextScript::Simplified);
}

#[test]
fn update_source_defaults_to_auto_and_round_trips_manual_choices() {
    let defaults: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(defaults.update_source, UpdateSource::Auto);

    for (source, encoded) in [
        (UpdateSource::Auto, "auto"),
        (UpdateSource::Gitee, "gitee"),
        (UpdateSource::GitHub, "github"),
    ] {
        let settings = Settings {
            update_source: source,
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        assert!(json.contains(&format!("\"update_source\":\"{encoded}\"")));
        let decoded: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.update_source, source);
    }
}

#[test]
fn saving_again_replaces_the_existing_file() {
    let root = tempdir().unwrap();
    let portable = root.path().join("settings.json");
    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));
    store
        .save(&Settings {
            dark_mode: true,
            ..Settings::default()
        })
        .unwrap();
    let updated = Settings {
        npc_visible: true,
        ..Settings::default()
    };

    store.save(&updated).unwrap();

    assert_eq!(store.load(), updated);
    assert!(!root.path().join("settings.json.tmp").exists());
}

#[test]
fn save_prefers_portable_file_and_round_trips() {
    let root = tempdir().unwrap();
    let portable = root.path().join("portable.json");
    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));
    let mut settings = Settings {
        cg_dir: Some(root.path().join("BlueCG")),
        dark_mode: true,
        window: Some(WindowBounds {
            x: 120,
            y: 80,
            width: 1180,
            height: 760,
        }),
        ..Settings::default()
    };
    settings.map_zooms.insert("map/0/1500.dat".into(), 3.0);
    settings.clues.push(MapClue {
        name: "入口".into(),
        east: 10,
        south: 20,
        source_map_path: r"map\1\1\100.dat".into(),
        source_map_name: "測試地圖".into(),
        observed_at: 100,
    });

    assert_eq!(portable, store.save(&settings).unwrap());
    assert_eq!(settings, store.load());
    assert!(!root.path().join("portable.json.tmp").exists());
}

#[test]
fn imports_portable_settings_from_the_previous_csharp_product() {
    let root = tempdir().unwrap();
    let path = root.path().join("CgStairFinder.json");
    fs::write(
        &path,
        r#"{
          "version": 1,
          "cgDir": "F:\\BlueCG",
          "window": {"x": 1841, "y": 253, "width": 1636, "height": 1024},
          "topMost": true,
          "darkMode": true,
          "npcVisible": true,
          "followPlayer": true,
          "mapClues": [{
            "sourceMapPath": "map\\1\\3\\2855.dat",
            "sourceMapName": "随机迷宫",
            "name": "宝箱",
            "east": 12,
            "south": 34,
            "observedAtUtcTicks": 639000000000000000
          }],
          "mapZooms": [{"mapPath": "map\\0\\1500.dat", "zoom": 2.5}]
        }"#,
    )
    .unwrap();

    let imported = import_legacy_cg_stair_finder(&path).expect("legacy settings");

    assert_eq!(
        imported.cg_dir.as_deref(),
        Some(std::path::Path::new("F:\\BlueCG"))
    );
    assert_eq!(
        imported.window,
        Some(WindowBounds {
            x: 1841,
            y: 253,
            width: 1636,
            height: 1024,
        })
    );
    assert!(imported.top_most);
    assert!(imported.dark_mode);
    assert!(imported.npc_visible);
    assert!(imported.follow_player);
    assert!(imported.stair_guidance);
    assert_eq!(imported.map_zooms.get("map\\0\\1500.dat"), Some(&2.5));
    assert_eq!(imported.clues.len(), 1);
    assert_eq!(imported.clues[0].name, "宝箱");
    assert_eq!((imported.clues[0].east, imported.clues[0].south), (12, 34));
    assert_eq!(imported.clues[0].observed_at, 1_764_403_200);
}

#[test]
fn invalid_legacy_settings_are_ignored_without_touching_the_file() {
    let root = tempdir().unwrap();
    let path = root.path().join("CgStairFinder.json");
    fs::write(&path, "{ broken").unwrap();

    assert!(import_legacy_cg_stair_finder(&path).is_none());
    assert!(path.exists());
}

#[test]
fn legacy_null_collections_and_missing_fields_use_defaults() {
    let root = tempdir().unwrap();
    let path = root.path().join("CgStairFinder.json");
    fs::write(
        &path,
        r#"{"version":1,"cgDir":"F:\\BlueCG","mapClues":null,"mapZooms":null}"#,
    )
    .unwrap();

    let imported = import_legacy_cg_stair_finder(&path).expect("legacy settings");

    assert_eq!(
        imported.cg_dir.as_deref(),
        Some(std::path::Path::new("F:\\BlueCG"))
    );
    assert!(imported.clues.is_empty());
    assert!(imported.map_zooms.is_empty());
    assert!(imported.npc_visible);
    assert!(imported.follow_player);
    assert!(imported.stair_guidance);
}

#[test]
fn unwritable_portable_path_falls_back_to_appdata_file() {
    let root = tempdir().unwrap();
    let blocker = root.path().join("not-a-directory");
    fs::write(&blocker, "x").unwrap();
    let fallback = root.path().join("appdata").join("settings.json");
    let store = SettingsStore::new(blocker.join("settings.json"), &fallback);
    let settings = Settings {
        npc_visible: true,
        ..Settings::default()
    };

    assert_eq!(fallback, store.save(&settings).unwrap());
    assert_eq!(settings, store.load());
}

#[test]
fn corrupt_file_is_backed_up_and_defaults_are_returned() {
    let root = tempdir().unwrap();
    let portable = root.path().join("settings.json");
    fs::write(&portable, "{ broken").unwrap();
    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));

    assert_eq!(Settings::default(), store.load());
    assert_eq!(
        "{ broken",
        fs::read_to_string(root.path().join("settings.json.bak")).unwrap()
    );
}

#[test]
fn missing_and_unknown_fields_are_tolerated() {
    let root = tempdir().unwrap();
    let portable = root.path().join("settings.json");
    fs::write(&portable, r#"{"dark_mode":true,"unknown":123}"#).unwrap();
    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));
    let loaded = store.load();
    assert!(loaded.dark_mode);
    assert!(loaded.npc_visible);
    assert!(loaded.follow_player);
    assert!(loaded.stair_guidance);
    assert!(loaded.map_zooms.is_empty());
}

#[test]
fn checkbox_preferences_round_trip_through_the_shared_mirror() {
    let root = tempdir().unwrap();
    let portable = root.path().join("portable.json");
    let fallback = root.path().join("appdata").join("settings.json");
    let store = SettingsStore::new(&portable, &fallback);
    let settings = Settings {
        npc_visible: false,
        follow_player: false,
        stair_guidance: false,
        ..Settings::default()
    };

    store.save(&settings).unwrap();
    store.save_fallback(&settings).unwrap();
    fs::remove_file(&portable).unwrap();

    let reloaded = SettingsStore::new(&portable, &fallback).load();
    assert!(!reloaded.npc_visible);
    assert!(!reloaded.follow_player);
    assert!(!reloaded.stair_guidance);
}

#[test]
fn legacy_single_directory_is_migrated_and_both_clients_round_trip() {
    let root = tempdir().unwrap();
    let portable = root.path().join("settings.json");
    let blue = root.path().join("BlueCG");
    let classic = root.path().join("魔力宝贝怀旧");
    let mut settings: Settings =
        serde_json::from_str(&serde_json::json!({ "cg_dir": blue }).to_string()).unwrap();
    assert!(settings.client_dirs.is_empty());

    assert!(settings.migrate_client_directories());
    assert_eq!(
        settings.client_dir(ClientKind::BlueCg),
        Some(blue.as_path())
    );
    assert_eq!(settings.client_dir(ClientKind::MainlandClassic3000), None);
    settings.set_client_dir(ClientKind::MainlandClassic3000, classic.clone());
    settings.set_client_dir(ClientKind::BlueCg, blue.clone());

    let store = SettingsStore::new(&portable, root.path().join("fallback.json"));
    store.save(&settings).unwrap();
    let reloaded = store.load();
    assert_eq!(reloaded.cg_dir.as_deref(), Some(blue.as_path()));
    assert_eq!(
        reloaded.client_dir(ClientKind::BlueCg),
        Some(blue.as_path())
    );
    assert_eq!(
        reloaded.client_dir(ClientKind::MainlandClassic3000),
        Some(classic.as_path())
    );
}
