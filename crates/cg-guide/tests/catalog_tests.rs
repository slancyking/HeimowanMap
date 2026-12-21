use cg_guide::catalog::{LearnedMapStore, MapCatalog};
use std::path::Path;

#[test]
fn name_search_normalizes_scripts_and_aliases() {
    let catalog = MapCatalog::bundled().unwrap();
    let simplified = catalog.search("法兰城");
    let traditional = catalog.search("法蘭城");
    assert!(!simplified.is_empty());
    assert_eq!(simplified[0].id, traditional[0].id);
}

#[test]
fn gathering_guides_resolve_their_reviewed_map_names_and_variants() {
    let catalog = MapCatalog::bundled().unwrap();
    for (query, expected) in [
        ("德威特島", "bluecg:map/0/30001.dat"),
        ("哈拿可半島", "bluecg:map/0/30002.dat"),
        ("哈那可半島", "bluecg:map/0/30002.dat"),
        ("普雷德島", "bluecg:map/0/65200.dat"),
        ("大風穴山頂", "bluecg:map/0/13001.dat"),
        ("通往摩頓村的通道", "bluecg:map/0/32505.dat"),
        ("地底湖 地下2樓", "bluecg:map/0/4457.dat"),
        ("地底湖 地下1樓", "bluecg:map/0/4456.dat"),
    ] {
        assert!(
            catalog
                .search(query)
                .iter()
                .any(|entry| entry.id == expected),
            "{query} should resolve to {expected}"
        );
    }
}

#[test]
fn runtime_path_resolves_to_the_same_stable_map_id() {
    let catalog = MapCatalog::bundled().unwrap();
    let entry = catalog.search("国营第24坑道 地下1楼")[0];
    assert_eq!(
        catalog.map_id_for_path(Path::new(r"MAP\0\11013.DAT")),
        Some(entry.id.as_str())
    );
}

#[test]
fn unbound_maps_are_not_guessed_from_their_file_name() {
    let catalog = MapCatalog::bundled().unwrap();
    assert_eq!(
        catalog.map_id_for_path(Path::new(r"map\0\999999.dat")),
        None
    );
    assert_eq!(catalog.path_for("bluecg:missing"), None);
}

#[test]
fn learned_names_are_persisted_and_never_replace_bundled_bindings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("learned_maps.json");
    let mut store = LearnedMapStore::load(&path);
    assert!(store.learn(r"map\0\32000.dat", "多拉村", 100));
    assert!(store.learn(r"map\1\3\40000.dat", "随机迷宫", 101));
    assert!(store.learn(r"map\0\11013.dat", "错误覆盖", 102));
    store.save().unwrap();

    let mut loaded = LearnedMapStore::load(&path);
    assert!(loaded
        .entries()
        .iter()
        .any(|entry| entry.relative_path.eq_ignore_ascii_case(r"map\0\32000.dat")));
    assert!(loaded.entries().iter().any(|entry| entry
        .relative_path
        .eq_ignore_ascii_case(r"map\1\3\40000.dat")));
    let catalog = MapCatalog::bundled().unwrap().with_learned(&loaded);
    assert_eq!(catalog.search("多拉村").len(), 1);
    assert_eq!(
        catalog.search("国营第24坑道 地下1楼")[0].id,
        "bluecg:map/0/11013.dat"
    );
    assert_eq!(
        catalog.map_id_for_path(Path::new(r"map\0\11013.dat")),
        Some("bluecg:map/0/11013.dat")
    );
    assert_eq!(
        catalog.map_id_for_path(Path::new(r"map\1\3\40000.dat")),
        None
    );

    assert!(loaded.mark_imported(r"map\1\3\40000.dat"));
    assert!(!loaded.mark_imported(r"map\1\3\40000.dat"));
    let imported_catalog = MapCatalog::bundled().unwrap().with_learned(&loaded);
    let imported_id = imported_catalog
        .map_id_for_path(Path::new(r"map\1\3\40000.dat"))
        .expect("explicitly imported nested map must enter the library");
    let imported = imported_catalog.entry(imported_id).unwrap();
    assert_eq!(imported.name, "随机迷宫");
    assert_eq!(imported.category, "已导入地图");
}

#[test]
fn observed_map_metadata_is_updated_without_resaving_unchanged_polls() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("learned_maps.json");
    let mut store = LearnedMapStore::empty(&path);
    assert!(store.observe(
        r"map\1\2\43210.dat",
        "测试场景",
        100,
        Some((321, 123, 50_000))
    ));
    assert!(!store.observe(
        r"map\1\2\43210.dat",
        "测试场景",
        110,
        Some((321, 123, 50_000))
    ));
    let entry = &store.entries()[0];
    assert_eq!(
        (entry.width, entry.height, entry.file_size),
        (Some(321), Some(123), Some(50_000))
    );
    assert_eq!(entry.first_seen_at, 100);
    assert_eq!(entry.last_seen_at, 100);
    assert!(store.observe(
        r"map\1\2\43210.dat",
        "测试场景",
        4000,
        Some((321, 123, 50_000))
    ));
    assert_eq!(store.entries()[0].last_seen_at, 4000);
}

#[test]
fn malformed_learned_store_falls_back_to_empty_data() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("learned_maps.json");
    std::fs::write(&path, "{not json").unwrap();
    assert!(LearnedMapStore::load(&path).entries().is_empty());
}
