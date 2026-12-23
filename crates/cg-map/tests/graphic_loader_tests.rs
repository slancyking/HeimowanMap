use cg_adapter_api::ResourceProfile;
use cg_map::{load_graphic_catalog, GraphicCatalogCache, MapData};
use std::fs;
use tempfile::tempdir;

const BASE: ResourceProfile = ResourceProfile {
    id: "test-base",
    graphic_info_paths: &[
        "bin/GraphicInfo_66.bin",
        "bin/GraphicInfoEX_5.bin",
        "bin/ga/graphicinfo_ga_1.bin",
    ],
};

const LEGACY: ResourceProfile = ResourceProfile {
    id: "test-legacy",
    graphic_info_paths: &[
        "bin/GraphicInfo_20.bin",
        "bin/GraphicInfoEX_4.bin",
        "bin/sec/GraphicInfo_SEC3_1.bin",
    ],
};

fn record(map_id: i32, walk_value: u8) -> [u8; 40] {
    let mut bytes = [0_u8; 40];
    bytes[28] = 1;
    bytes[29] = 1;
    bytes[30] = walk_value;
    bytes[36..40].copy_from_slice(&map_id.to_le_bytes());
    bytes
}

fn one_cell(ground: u16) -> MapData {
    MapData {
        width: 1,
        height: 1,
        ground: vec![ground],
        objects: vec![0],
        flags: vec![0xC000],
    }
}

#[test]
fn loads_manifest_files_in_order_and_later_records_override_earlier_ones() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    let ga = bin.join("ga");
    fs::create_dir_all(&ga).unwrap();
    let mut base = Vec::new();
    base.extend_from_slice(&record(123, 0));
    base.extend_from_slice(&record(124, 0));
    fs::write(bin.join("GraphicInfo_66.bin"), base).unwrap();
    fs::write(bin.join("GraphicInfoEX_5.bin"), record(123, 1)).unwrap();
    fs::write(ga.join("graphicinfo_ga_1.bin"), record(123, 2)).unwrap();
    let map = MapData {
        width: 2,
        height: 1,
        ground: vec![123, 124],
        objects: vec![0, 0],
        flags: vec![0xC000, 0xC000],
    };

    let catalog = load_graphic_catalog(root.path(), &map, &BASE);

    assert_eq!(2, catalog.rule_for_object(123).unwrap().walk_mod);
    assert_eq!(0, catalog.rule_for_object(124).unwrap().walk_mod);
}

#[test]
fn ids_from_20000_lookup_the_record_with_200000_added() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("GraphicInfo_66.bin"), record(223_041, 0)).unwrap();

    let catalog = load_graphic_catalog(root.path(), &one_cell(23_041), &BASE);

    assert_eq!(0, catalog.rule_for_object(23_041).unwrap().walk_mod);
}

#[test]
fn cache_reloads_a_file_only_after_its_metadata_changes() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let index = bin.join("GraphicInfo_66.bin");
    fs::write(&index, record(123, 1)).unwrap();
    let map = one_cell(123);
    let mut cache = GraphicCatalogCache::default();

    assert_eq!(
        1,
        cache
            .load_for_map(root.path(), &map, &BASE)
            .rule_for_object(123)
            .unwrap()
            .walk_mod
    );
    std::thread::sleep(std::time::Duration::from_millis(30));
    fs::write(&index, record(123, 0)).unwrap();
    assert_eq!(
        0,
        cache
            .load_for_map(root.path(), &map, &BASE)
            .rule_for_object(123)
            .unwrap()
            .walk_mod
    );
}

#[test]
fn one_cached_file_snapshot_serves_different_maps() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir_all(&bin).unwrap();
    let mut records = Vec::new();
    records.extend_from_slice(&record(123, 1));
    records.extend_from_slice(&record(456, 0));
    fs::write(bin.join("GraphicInfo_66.bin"), records).unwrap();
    let mut cache = GraphicCatalogCache::default();

    assert_eq!(
        1,
        cache
            .load_for_map(root.path(), &one_cell(123), &BASE)
            .rule_for_object(123)
            .unwrap()
            .walk_mod
    );
    assert_eq!(
        0,
        cache
            .load_for_map(root.path(), &one_cell(456), &BASE)
            .rule_for_object(456)
            .unwrap()
            .walk_mod
    );
}

#[test]
fn manifests_with_different_filenames_do_not_share_client_rules() {
    let root = tempdir().unwrap();
    let bin = root.path().join("bin");
    let sec = bin.join("sec");
    fs::create_dir_all(&sec).unwrap();
    fs::write(bin.join("GraphicInfo_66.bin"), record(123, 1)).unwrap();
    fs::write(bin.join("GraphicInfo_20.bin"), record(123, 0)).unwrap();
    fs::write(bin.join("GraphicInfoEX_4.bin"), record(123, 1)).unwrap();
    fs::write(sec.join("GraphicInfo_SEC3_1.bin"), record(123, 0)).unwrap();
    let map = one_cell(123);
    let mut cache = GraphicCatalogCache::default();

    let base = cache.load_for_map(root.path(), &map, &BASE);
    assert_eq!(1, base.rule_for_object(123).unwrap().walk_mod);
    let legacy = cache.load_for_map(root.path(), &map, &LEGACY);
    assert_eq!(0, legacy.rule_for_object(123).unwrap().walk_mod);
}
