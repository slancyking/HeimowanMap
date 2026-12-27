use cg_guide::catalog::{LearnedMapStore, MapCatalog};
use std::path::Path;

#[test]
fn paused_mainland_classic_profile_has_an_empty_catalog() {
    let catalog = MapCatalog::bundled_for_profile(cg_guide::MAINLAND_CLASSIC_PROFILE).unwrap();
    assert_eq!(catalog.profile(), cg_guide::MAINLAND_CLASSIC_PROFILE);
    assert!(catalog.entries().is_empty());
}

#[cfg(feature = "bundled-mainland-classic-guides")]
#[test]
fn mainland_classic_catalog_has_only_classic_identities_and_bindings() {
    let catalog = MapCatalog::mainland_classic_bundled().unwrap();

    assert_eq!(catalog.profile(), cg_guide::MAINLAND_CLASSIC_PROFILE);
    assert!(!catalog.entries().is_empty());
    assert!(catalog
        .entries()
        .iter()
        .all(|entry| entry.id.starts_with("mainland-classic-3000:")));
    assert!(catalog.entries().iter().all(|entry| {
        entry
            .bindings
            .iter()
            .all(|binding| binding.profile == cg_guide::MAINLAND_CLASSIC_PROFILE)
    }));
    let bank = catalog
        .entry("mainland-classic-3000:map/0/1121.dat")
        .unwrap();
    assert_eq!(bank.name, "银行");
    assert_eq!(
        bank.binding_for_profile(cg_guide::MAINLAND_CLASSIC_PROFILE),
        Some(r"map\0\1121.dat")
    );
    for (suffix, name) in [
        ("100", "芙蕾雅"),
        ("33000", "米内葛尔岛"),
        ("43000", "库鲁克斯岛"),
        ("11013", "国营第24坑道 地下1楼"),
        ("11501", "国营第24坑道 地下4楼"),
        ("15001", "莎莲娜海底洞窟 地下2楼"),
        ("34000", "南恰拉山第1通路（1楼）"),
        ("34001", "南恰拉山第1通路（2楼）"),
        ("34013", "海峡通道 地下1楼"),
        ("46015", "伊利斯矿山 地下1楼"),
        ("33200", "阿凯鲁法村"),
        ("46005", "哥拉尔镇"),
    ] {
        let id = format!("mainland-classic-3000:map/0/{suffix}.dat");
        let entry = catalog.entry(&id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(entry.name, name);
    }
    assert!(catalog
        .search("海贼岛")
        .iter()
        .any(|entry| entry.id == "mainland-classic-3000:map/0/15203.dat"));
}

#[test]
fn name_search_normalizes_scripts_and_aliases() {
    let catalog = MapCatalog::bundled().unwrap();
    let simplified = catalog.search("法兰城");
    let traditional = catalog.search("法蘭城");
    assert!(!simplified.is_empty());
    assert_eq!(simplified[0].id, traditional[0].id);
}

#[test]
fn catalog_augmentation_adds_aliases_and_missing_bindings_without_overwriting_curated_fields() {
    let mut catalog = MapCatalog::from_json(
        r#"{"schema_version":1,"profile":"bluecg","maps":[{"id":"bluecg:map/0/2100.dat","name":"维诺亚村","aliases":[],"category":"精选城镇","region":"米内葛尔","bindings":[]}]}"#,
    )
    .unwrap();
    assert!(catalog.add_alias("bluecg:map/0/2100.dat", "維諾亞村"));
    assert!(!catalog.add_alias("bluecg:map/0/2100.dat", "维诺亚村"));
    assert!(catalog.add_binding("bluecg:map/0/2100.dat", "bluecg", r"map\0\2100.dat"));
    assert!(!catalog.add_binding("bluecg:map/0/2100.dat", "bluecg", r"map\0\2100.dat"));

    let entry = catalog.entry("bluecg:map/0/2100.dat").unwrap();
    assert_eq!(entry.name, "维诺亚村");
    assert_eq!(entry.category, "精选城镇");
    assert_eq!(entry.region, "米内葛尔");
    assert_eq!(entry.aliases, vec!["維諾亞村"]);
    assert_eq!(entry.binding_for_profile("bluecg"), Some(r"map\0\2100.dat"));
    assert!(catalog
        .search("維諾亞村")
        .iter()
        .any(|entry| entry.id == "bluecg:map/0/2100.dat"));
}

#[test]
fn gathering_guides_resolve_their_reviewed_map_names_and_variants() {
    let catalog = MapCatalog::bundled().unwrap();
    for (query, expected) in [
        ("德威特島", "bluecg:map/0/30001.dat"),
        ("哈拿可半島", "bluecg:map/0/30002.dat"),
        ("哈那可半島", "bluecg:map/0/30002.dat"),
        ("普雷德島", "bluecg:map/0/65200.dat"),
        ("大风穴山顶", "bluecg:map/0/15568.dat"),
        ("大风洞山顶", "bluecg:map/0/15568.dat"),
        ("風之洞窟頂層", "bluecg:map/0/15568.dat"),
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
    let summit = catalog.search("大風穴山頂");
    assert_eq!(summit[0].id, "bluecg:map/0/15568.dat");
    assert!(summit
        .iter()
        .all(|entry| entry.id != "bluecg:map/0/13001.dat" && entry.id != "bluecg:map/0/13009.dat"));
}

#[test]
fn gmsv_shared_names_expand_the_classic_map_catalog_without_overwriting_curation() {
    let catalog = MapCatalog::bundled().unwrap();
    assert!(catalog.entries().len() > 1200);
    for (id, name, relative_path) in [
        ("bluecg:map/0/101.dat", "巴洛斯", r"map\0\101.dat"),
        ("bluecg:map/0/301.dat", "阿卡斯", r"map\0\301.dat"),
        ("bluecg:map/0/302.dat", "契约的海道", r"map\0\302.dat"),
        ("bluecg:map/0/33100.dat", "阿凯鲁法城", r"map\0\33100.dat"),
        ("bluecg:map/0/43110.dat", "医院", r"map\0\43110.dat"),
    ] {
        let entry = catalog.entry(id).unwrap_or_else(|| panic!("missing {id}"));
        assert_eq!(entry.name, name);
        assert_eq!(entry.binding_for_profile("bluecg"), Some(relative_path));
    }

    // Hand-reviewed bindings win over the bulk import, including the expanded
    // fox-pelt correction and the BlueCG name observed at runtime for 13001.
    assert_eq!(
        catalog.entry("bluecg:map/0/15568.dat").unwrap().name,
        "大风穴山顶"
    );
    assert_eq!(
        catalog.entry("bluecg:map/0/13001.dat").unwrap().name,
        "洪恩大风穴"
    );
    for technical in [
        "bluecg:map/0/11111.dat",
        "bluecg:map/0/33001.dat",
        "bluecg:map/0/59511.dat",
    ] {
        assert!(catalog.entry(technical).is_none(), "{technical}");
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
fn client_observed_names_override_bundled_names_but_import_placeholders_do_not() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("learned_maps.json");
    let mut store = LearnedMapStore::load(&path);
    assert!(store.learn(r"map\0\32000.dat", "多拉村", 100));
    assert!(store.learn(r"map\1\3\40000.dat", "随机迷宫", 101));
    assert!(store.learn(r"map\0\11013.dat", "客户端实测名称", 102));
    assert!(store.learn(r"map\0\15568.dat", "大風洞山頂", 103));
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

    // The actual name read from the running BlueCG client wins for the same
    // fixed map path.  Previously bundled names remain searchable aliases.
    let observed = catalog.entry("bluecg:map/0/11013.dat").unwrap();
    assert_eq!(observed.name, "客户端实测名称");
    assert!(observed
        .aliases
        .iter()
        .any(|alias| alias == "国营第24坑道 地下1楼"));
    assert_eq!(
        catalog.map_id_for_path(Path::new(r"map\0\11013.dat")),
        Some("bluecg:map/0/11013.dat")
    );
    let renamed = catalog.entry("bluecg:map/0/15568.dat").unwrap();
    assert_eq!(renamed.name, "大风洞山顶");
    assert!(renamed.aliases.iter().any(|alias| alias == "大风穴山顶"));
    assert!(renamed.aliases.iter().any(|alias| alias == "大風洞山頂"));

    // An imported map package carries names from another snapshot and may use
    // automatic placeholders.  It must not replace a client-confirmed name.
    assert!(loaded.observe_imported(r"map\0\11013.dat", "旧导入名称", 200, Some((50, 50, 1234)),));
    assert_eq!(
        loaded
            .entries()
            .iter()
            .find(|entry| entry.relative_path == r"map\0\11013.dat")
            .unwrap()
            .name,
        "客户端实测名称"
    );
    assert!(loaded.mark_imported(r"map\0\15568.dat"));
    assert!(!loaded.observe_imported(r"map\0\15568.dat", "地图 15568", 201, None));
    assert_eq!(
        loaded
            .entries()
            .iter()
            .find(|entry| entry.relative_path == r"map\0\15568.dat")
            .unwrap()
            .name,
        "大風洞山頂"
    );
    let after_import = MapCatalog::bundled().unwrap().with_learned(&loaded);
    assert_eq!(
        after_import.entry("bluecg:map/0/15568.dat").unwrap().name,
        "大风洞山顶"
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
