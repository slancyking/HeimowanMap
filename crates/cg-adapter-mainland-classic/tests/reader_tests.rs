use cg_adapter_api::{ClientAdapter, MemorySource, ProcessError};
use cg_adapter_mainland_classic::profile::MAINLAND_CLASSIC_3000;
use cg_adapter_mainland_classic::reader::{
    read_mainland_classic_active_player, read_mainland_classic_snapshot,
};
use cg_adapter_mainland_classic::MainlandClassicAdapter;
use cg_core::{Cell, ClientKind, CollisionMode};

struct Fixture(Vec<u8>);

impl MemorySource for Fixture {
    fn read(&self, address: usize, size: usize) -> Result<Vec<u8>, ProcessError> {
        let offset = address
            .checked_sub(MAINLAND_CLASSIC_3000.image_base)
            .ok_or(ProcessError::Read)?;
        self.0
            .get(offset..offset + size)
            .map(<[u8]>::to_vec)
            .ok_or(ProcessError::Read)
    }
}

fn classic_fixture() -> Fixture {
    let p = &MAINLAND_CLASSIC_3000;
    let mut image = vec![0_u8; p.character_name_address + p.character_name_length + 4];
    let map_name = encoding_rs::GBK.encode("法兰城").0;
    image[p.map_name_address - p.image_base..p.map_name_address - p.image_base + map_name.len()]
        .copy_from_slice(&map_name);
    let character = encoding_rs::GBK.encode("怀旧角色").0;
    image[p.character_name_address - p.image_base
        ..p.character_name_address - p.image_base + character.len()]
        .copy_from_slice(&character);
    let id = p.map_id_address - p.image_base;
    image[id..id + 4].copy_from_slice(&1000_i32.to_le_bytes());
    // A fractional walking position must be reduced to the occupied cell.
    let east = p.player_east_fixed_address - p.image_base;
    image[east..east + 4].copy_from_slice(&(243.75_f32 * 64.0).to_le_bytes());
    let south = p.player_south_fixed_address - p.image_base;
    image[south..south + 4].copy_from_slice(&(90.5_f32 * 64.0).to_le_bytes());
    Fixture(image)
}

#[test]
fn reads_verified_mainland_classic_map_position_and_gbk_identity() {
    let fixture = classic_fixture();

    let snapshot = read_mainland_classic_snapshot(&fixture, &MAINLAND_CLASSIC_3000, true);

    assert_eq!(snapshot.map_name, "法兰城");
    assert_eq!(snapshot.map_path.as_deref(), Some("map\\0\\1000.dat"));
    assert_eq!(snapshot.player, Some(Cell::new(243, 90)));
    assert_eq!(snapshot.memory_identity.character_name, "怀旧角色");
    assert!(snapshot.memory_identity.line_name.is_empty());
    assert_eq!(snapshot.collision_mode, Some(CollisionMode::GraphicInfo));
    assert!(snapshot.npcs.is_empty());
    assert!(snapshot.portals.is_empty());
    assert_eq!(
        read_mainland_classic_active_player(&fixture, &MAINLAND_CLASSIC_3000),
        Some(Cell::new(243, 90))
    );
}

#[test]
fn uninitialized_classic_map_does_not_expose_a_stale_path_or_position() {
    let mut fixture = classic_fixture();
    let id = MAINLAND_CLASSIC_3000.map_id_address - MAINLAND_CLASSIC_3000.image_base;
    fixture.0[id..id + 4].fill(0);

    let snapshot = read_mainland_classic_snapshot(&fixture, &MAINLAND_CLASSIC_3000, false);

    assert_eq!(snapshot.map_path, None);
    assert_eq!(snapshot.player, None);
    assert_eq!(
        read_mainland_classic_active_player(&fixture, &MAINLAND_CLASSIC_3000),
        None
    );
}

#[test]
fn reads_generated_nested_map_path_from_the_clients_directory_and_id_fields() {
    let mut fixture = classic_fixture();
    let p = &MAINLAND_CLASSIC_3000;
    let floor = p.map_floor_address - p.image_base;
    let sub = p.map_sub_address - p.image_base;
    let id = p.map_id_address - p.image_base;
    fixture.0[floor..floor + 4].copy_from_slice(&1_i32.to_le_bytes());
    fixture.0[sub..sub + 4].copy_from_slice(&1_i32.to_le_bytes());
    fixture.0[id..id + 4].copy_from_slice(&18_i32.to_le_bytes());

    let snapshot = read_mainland_classic_snapshot(&fixture, p, false);

    assert_eq!(snapshot.map_path.as_deref(), Some(r"map\1\1\18.dat"));
    assert_eq!(snapshot.player, Some(Cell::new(243, 90)));
}

#[test]
fn installed_map_stays_in_floor_zero_directory_when_only_the_subfield_is_nonzero() {
    let mut fixture = classic_fixture();
    let p = &MAINLAND_CLASSIC_3000;
    let floor = p.map_floor_address - p.image_base;
    let sub = p.map_sub_address - p.image_base;
    let id = p.map_id_address - p.image_base;
    fixture.0[floor..floor + 4].copy_from_slice(&0_i32.to_le_bytes());
    fixture.0[sub..sub + 4].copy_from_slice(&1_i32.to_le_bytes());
    fixture.0[id..id + 4].copy_from_slice(&15505_i32.to_le_bytes());

    let snapshot = read_mainland_classic_snapshot(&fixture, p, false);

    assert_eq!(snapshot.map_path.as_deref(), Some(r"map\0\15505.dat"));
}

#[test]
fn invalid_classic_map_directory_is_not_flattened_to_floor_zero() {
    let mut fixture = classic_fixture();
    let p = &MAINLAND_CLASSIC_3000;
    let floor = p.map_floor_address - p.image_base;
    fixture.0[floor..floor + 4].copy_from_slice(&(-1_i32).to_le_bytes());

    let snapshot = read_mainland_classic_snapshot(&fixture, p, false);

    assert_eq!(snapshot.map_path, None);
}

#[test]
fn adapter_owns_only_classic_process_matching_and_resource_manifest() {
    let adapter = MainlandClassicAdapter;
    assert!(adapter.matches_process_name("cg_se_3000.exe"));
    assert!(!adapter.matches_process_name("BlueCG.EXE"));
    assert!(!adapter.matches_process_name("POLCN_Launcher.exe"));
    let info = adapter.info();
    assert_eq!(info.client, ClientKind::MainlandClassic3000);
    assert!(info.capabilities.character_name);
    assert!(info.capabilities.dynamic_npcs);
    assert!(!info.capabilities.dynamic_portals);
    assert_eq!(
        info.resources.graphic_info_paths[0],
        "bin/GraphicInfo_20.bin"
    );
}
