use cg_route::{
    classify_static_map, CatalogMapReference, PocketMatchStatus, PocketStorageKind,
    StaticMapDirectory, StaticMapDirectoryBuilder, StaticMapDirectoryRecord,
};
use std::collections::BTreeSet;

fn ids_in_order(ids: &[i32]) -> Vec<i32> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids
}

#[test]
fn bundled_directory_joins_graph_metadata_with_stable_storage_descriptors() {
    let directory = StaticMapDirectory::bundled();
    assert_eq!(directory.len(), 4_211);

    let map = directory.get(2_100).expect("Vinoya descriptor");
    assert_eq!(map.web_name, "維諾亞村");
    assert_eq!(map.suggested_display_name(), "维诺亚村");
    assert_eq!(map.storage_kind, PocketStorageKind::Travel);
    assert_eq!((map.width, map.height), (100, 100));
    assert_eq!(map.web_file, "raw/travel/z2100.json");
    assert_eq!(map.relative_path.as_deref(), Some(r"map\0\2100.dat"));
    assert_eq!(
        map.match_status,
        PocketMatchStatus::NumericIdAndExistingBinding
    );
    assert_eq!(
        map.existing_catalog_id.as_deref(),
        Some("bluecg:map/0/2100.dat")
    );
    assert_eq!(
        directory
            .get_by_catalog_id("bluecg:map/0/2100.dat")
            .unwrap(),
        map
    );
    for query in ["維諾亞村", "维诺亚村"] {
        let candidates = directory.lookup_name(query).candidates;
        assert!(candidates.iter().any(|candidate| candidate.id == 2_100));
    }

    let city = directory.get(1_000).unwrap();
    assert_eq!(city.storage_kind, PocketStorageKind::PackDirect);
    assert_eq!(city.pack.as_deref(), Some("city"));
    assert_eq!(city.room, None);
    let room = directory.get(1_011).unwrap();
    assert_eq!(room.storage_kind, PocketStorageKind::PackRoom);
    assert_eq!(room.pack.as_deref(), Some("rooms"));
    assert_eq!(room.room, Some(1_011));
}

#[test]
fn duplicate_names_keep_every_numeric_id_and_aliases_never_collapse_candidates() {
    let directory = StaticMapDirectory::bundled();
    let water = [30_006, 30_007, 30_008, 30_009, 30_036, 30_045, 30_046];
    for id in water {
        let map = directory.get(id).unwrap();
        assert_eq!(map.web_name, "水曜之域");
        assert_eq!(map.relative_path, Some(format!(r"map\0\{id}.dat")));
        assert_eq!(
            map.match_status,
            PocketMatchStatus::NumericIdWithNewCanonicalBinding
        );
    }
    for query in ["水曜之域", "水耀之域"] {
        let lookup = directory.lookup_name(query);
        assert!(lookup.is_ambiguous());
        let actual: BTreeSet<_> = lookup.candidates.iter().map(|map| map.id).collect();
        let expected: BTreeSet<_> = water.into_iter().collect();
        assert_eq!(actual, expected, "query {query}");
    }

    let shrine = [
        31_712, 31_719, 31_721, 31_722, 31_723, 31_724, 31_725, 31_726, 31_727,
    ];
    let lookup = directory.lookup_name("古月祠");
    assert_eq!(
        ids_in_order(
            &lookup
                .candidates
                .iter()
                .map(|map| map.id)
                .collect::<Vec<_>>()
        ),
        shrine
    );
    for id in 31_721..=31_725 {
        assert_eq!(directory.get(id).unwrap().web_name, "古月祠");
    }
    assert_eq!(directory.get(31_712).unwrap().web_name, "古月祠入口");
    assert_eq!(directory.get(31_719).unwrap().web_name, "古月祠入口");
    assert_eq!(directory.get(31_726).unwrap().web_name, "古月祠外苑");
    assert_eq!(directory.get(31_727).unwrap().web_name, "古月祠內堂");
}

#[test]
fn near_homophone_aliases_find_31954_without_changing_convention_name() {
    let directory = StaticMapDirectory::bundled();
    let map = directory.get(31_954).unwrap();
    assert_eq!(map.web_name, "日耀之域");
    assert_eq!(map.suggested_display_name(), "日耀之域");
    assert_eq!((map.width, map.height), (800, 532));
    assert_eq!(map.relative_path.as_deref(), Some(r"map\0\31954.dat"));
    assert!(map.aliases.iter().any(|alias| alias == "日曜之域"));
    for query in ["日耀之域", "日曜之域"] {
        let lookup = directory.lookup_name(query);
        assert_eq!(
            lookup
                .candidates
                .iter()
                .map(|candidate| candidate.id)
                .collect::<Vec<_>>(),
            vec![31_954],
            "query {query}"
        );
    }
    assert_eq!(
        directory
            .get_by_catalog_id("bluecg:map/0/31954.dat")
            .unwrap()
            .id,
        31_954
    );
}

#[test]
fn match_policy_explains_existing_new_name_only_ambiguous_and_unmatched() {
    let catalog = vec![
        CatalogMapReference {
            id: "bluecg:map/0/2100.dat".to_owned(),
            name: "维诺亚村".to_owned(),
            aliases: Vec::new(),
            bindings: vec![r"map\0\2100.dat".to_owned()],
        },
        CatalogMapReference {
            id: "bluecg:map/0/41029.dat".to_owned(),
            name: "民家".to_owned(),
            aliases: Vec::new(),
            bindings: vec![r"map\0\41029.dat".to_owned()],
        },
        CatalogMapReference {
            id: "bluecg:map/0/41030.dat".to_owned(),
            name: "民家".to_owned(),
            aliases: Vec::new(),
            bindings: vec![r"map\0\41030.dat".to_owned()],
        },
    ];

    let existing = classify_static_map(2_100, "維諾亞村", Some(r"map\0\2100.dat"), &catalog);
    assert_eq!(
        existing.status,
        PocketMatchStatus::NumericIdAndExistingBinding
    );
    assert_eq!(
        existing.existing_catalog_id.as_deref(),
        Some("bluecg:map/0/2100.dat")
    );
    assert_eq!(existing.relative_path.as_deref(), Some(r"map\0\2100.dat"));

    let existing_by_id_without_path_hint = classify_static_map(2_100, "維諾亞村", None, &catalog);
    assert_eq!(
        existing_by_id_without_path_hint.status,
        PocketMatchStatus::NumericIdAndExistingBinding
    );
    assert_eq!(
        existing_by_id_without_path_hint
            .existing_catalog_id
            .as_deref(),
        Some("bluecg:map/0/2100.dat")
    );

    let newly_bound = classify_static_map(30_006, "水曜之域", Some(r"map\0\30006.dat"), &catalog);
    assert_eq!(
        newly_bound.status,
        PocketMatchStatus::NumericIdWithNewCanonicalBinding
    );
    assert_eq!(
        newly_bound.relative_path.as_deref(),
        Some(r"map\0\30006.dat")
    );

    let name_only = classify_static_map(31_999, "維諾亞村", None, &catalog);
    assert_eq!(
        name_only.status,
        PocketMatchStatus::TraditionalToSimplifiedNameOnly
    );
    assert_eq!(name_only.relative_path, None);
    assert_eq!(
        name_only.existing_catalog_id.as_deref(),
        Some("bluecg:map/0/2100.dat")
    );

    let ambiguous = classify_static_map(32_000, "民家", None, &catalog);
    assert_eq!(ambiguous.status, PocketMatchStatus::AmbiguousNameNotGuessed);
    assert_eq!(ambiguous.relative_path, None);
    assert_eq!(
        ambiguous.catalog_candidates,
        vec!["bluecg:map/0/41029.dat", "bluecg:map/0/41030.dat"]
    );

    let unmatched = classify_static_map(32_001, "不存在的地图", None, &catalog);
    assert_eq!(unmatched.status, PocketMatchStatus::Unmatched);
    assert_eq!(unmatched.relative_path, None);
    assert!(unmatched.catalog_candidates.is_empty());
}

#[test]
fn directory_builder_rejects_any_binding_on_ambiguous_or_unmatched_records() {
    let mut builder = StaticMapDirectoryBuilder::new();
    let ambiguous_with_path = StaticMapDirectoryRecord {
        id: 1,
        storage_kind: PocketStorageKind::Travel,
        pack: None,
        web_file: "raw/travel/z1.json".to_owned(),
        relative_path: Some(r"map\0\1.dat".to_owned()),
        match_status: PocketMatchStatus::AmbiguousNameNotGuessed,
        existing_catalog_id: None,
        catalog_candidates: vec!["a".to_owned(), "b".to_owned()],
        aliases: Vec::new(),
    };
    assert!(builder.add(ambiguous_with_path).is_err());

    let unmatched_with_path = StaticMapDirectoryRecord {
        id: 2,
        storage_kind: PocketStorageKind::Travel,
        pack: None,
        web_file: "raw/travel/z2.json".to_owned(),
        relative_path: Some(r"map\0\2.dat".to_owned()),
        match_status: PocketMatchStatus::Unmatched,
        existing_catalog_id: None,
        catalog_candidates: Vec::new(),
        aliases: Vec::new(),
    };
    assert!(builder.add(unmatched_with_path).is_err());

    let unbound_ambiguous = StaticMapDirectoryRecord {
        id: 3,
        storage_kind: PocketStorageKind::Travel,
        pack: None,
        web_file: "raw/travel/z3.json".to_owned(),
        relative_path: None,
        match_status: PocketMatchStatus::AmbiguousNameNotGuessed,
        existing_catalog_id: None,
        catalog_candidates: vec!["a".to_owned(), "b".to_owned()],
        aliases: Vec::new(),
    };
    assert!(builder.add(unbound_ambiguous).is_ok());
    assert!(builder.finish().is_ok());
}

#[test]
fn checked_in_cross_match_report_matches_the_compiled_directory() {
    let report: serde_json::Value = serde_json::from_str(include_str!(
        "../../../docs/bluecg-static-map-match-report.json"
    ))
    .unwrap();
    let summary = &report["summary"];
    assert_eq!(summary["static_nodes"], 4_211);
    assert_eq!(summary["matched"], 4_211);
    assert_eq!(summary["existing_catalog_bindings"], 1_232);
    assert_eq!(summary["new_canonical_bindings"], 2_979);
    assert_eq!(summary["name_only"], 0);
    assert_eq!(summary["ambiguous"], 0);
    assert_eq!(summary["unmatched"], 0);
    assert_eq!(summary["duplicate_name_groups"], 620);
    assert_eq!(
        report["catalog_entries_without_static_id"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let water = report["duplicate_name_groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|group| group["name"] == "水曜之域")
        .unwrap();
    assert_eq!(water["count"], 7);
    assert_eq!(
        water["ids"].as_array().unwrap(),
        &[30_006, 30_007, 30_008, 30_009, 30_036, 30_045, 30_046]
            .into_iter()
            .map(serde_json::Value::from)
            .collect::<Vec<_>>()
    );
}
