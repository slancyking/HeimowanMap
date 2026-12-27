use cg_core::Cell;
use cg_core::ClientKind;
#[cfg(feature = "client-classic-3000")]
use cg_game::client::client_for_process_name;
use cg_game::map_locator::{build_map_path, decode_map_name, parse_player_cell};
use cg_game::windows::{is_supported_game_process_name, looks_like_game_window};

#[test]
fn compiled_profile_contains_only_selected_adapters() {
    use cg_game::client::{available_clients, build_profile_id, client_is_compiled};

    assert_eq!(
        client_is_compiled(ClientKind::BlueCg),
        cfg!(feature = "client-bluecg")
    );
    assert_eq!(
        client_is_compiled(ClientKind::MainlandClassic3000),
        cfg!(feature = "client-classic-3000")
    );
    assert_eq!(available_clients(), &[ClientKind::BlueCg]);
    assert!(cg_game::client::adapter_for_client(ClientKind::MainlandClassic3000).is_none());
    let ids = available_clients()
        .iter()
        .map(|client| client.id())
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(build_profile_id(), ids);
}

#[test]
fn builds_static_and_random_maze_map_paths() {
    assert_eq!(
        build_map_path(0, 99, 1500).as_deref(),
        Some("map\\0\\1500.dat")
    );
    assert_eq!(
        build_map_path(1, 3, 2855).as_deref(),
        Some("map\\1\\3\\2855.dat")
    );
}

#[test]
fn rejects_uninitialized_map_identifiers() {
    assert_eq!(build_map_path(-1, 0, 1), None);
    assert_eq!(build_map_path(0, -1, 1), None);
    assert_eq!(build_map_path(0, 0, 0), None);
}

#[test]
fn converts_float_world_coordinates_into_cells() {
    let mut raw = [0_u8; 8];
    raw[..4].copy_from_slice(&(247.75_f32 * 64.0).to_le_bytes());
    raw[4..].copy_from_slice(&(104.25_f32 * 64.0).to_le_bytes());

    assert_eq!(parse_player_cell(&raw), Some(Cell::new(247, 104)));
}

#[test]
fn decodes_a_big5_map_name_ending_at_nul() {
    let encoded = encoding_rs::BIG5.encode("法蘭城\0ignored").0;
    assert_eq!(decode_map_name(&encoded), "法蘭城");
}

#[test]
fn recognizes_supported_game_window_titles_but_not_generic_windows() {
    assert!(looks_like_game_window(
        "BlueCG [露比 I] Map:法兰城 Name:小黑-A"
    ));
    assert!(looks_like_game_window("BlueCG [露比 I]"));
    assert!(looks_like_game_window("Blue V.0615 [露比 I] Map:法兰城"));
    assert!(looks_like_game_window("魔力宝贝 3.0.0 [牧羊座 II]"));
    assert!(!looks_like_game_window("记事本"));
    assert!(!looks_like_game_window("BlueCG Launcher 2026.12.03.01"));
}

#[test]
fn only_the_real_game_executables_are_supported() {
    #[cfg(feature = "client-bluecg")]
    {
        assert!(is_supported_game_process_name("bluecg.exe"));
        assert!(is_supported_game_process_name("BlueHD.EXE"));
        assert!(is_supported_game_process_name("cg.exe"));
    }
    #[cfg(not(feature = "client-bluecg"))]
    assert!(!is_supported_game_process_name("bluecg.exe"));
    #[cfg(feature = "client-classic-3000")]
    assert!(is_supported_game_process_name("cg_se_3000.exe"));
    #[cfg(not(feature = "client-classic-3000"))]
    assert!(!is_supported_game_process_name("cg_se_3000.exe"));
    assert!(!is_supported_game_process_name("BlueLauncher.exe"));
    assert!(!is_supported_game_process_name("EasyLogin.exe"));
    #[cfg(feature = "client-classic-3000")]
    assert_eq!(
        client_for_process_name("cg_se_3000.exe"),
        Some(ClientKind::MainlandClassic3000)
    );
}

#[test]
fn enumerating_windows_is_safe_even_when_no_game_is_present() {
    let _windows = cg_game::windows::list_game_windows();
}
