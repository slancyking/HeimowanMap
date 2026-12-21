use cg_core::Cell;
use cg_guide::annotation::{AnnotationKind, AnnotationStore, MapAnnotation};

#[test]
fn annotations_round_trip_with_kind_name_and_note() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map_annotations.json");
    let mut store = AnnotationStore::load(&path);
    store
        .add(
            "personal",
            MapAnnotation {
                id: "a1".into(),
                scheme_id: "personal".into(),
                map_key: r"map\0\59500.dat".into(),
                kind: AnnotationKind::Npc,
                cell: Cell::new(12, 34),
                name: "任务 NPC".into(),
                note: "晚上出现，带解毒药".into(),
                created_at: 100,
                updated_at: 100,
            },
        )
        .unwrap();
    store.save().unwrap();
    let loaded = AnnotationStore::load(&path);
    let annotation = &loaded.for_map(r"MAP\0\59500.DAT")[0];
    assert_eq!(annotation.kind, AnnotationKind::Npc);
    assert_eq!(annotation.cell, Cell::new(12, 34));
    assert_eq!(annotation.name, "任务 NPC");
    assert_eq!(annotation.note, "晚上出现，带解毒药");
}

#[test]
fn annotations_filter_by_map_and_support_update_delete() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = AnnotationStore::empty(temp.path().join("map_annotations.json"));
    for (id, map, kind) in [
        ("a1", r"map\0\1.dat", AnnotationKind::Gathering),
        ("a2", r"map\0\1.dat", AnnotationKind::LevelOneMonster),
        ("a3", r"map\0\2.dat", AnnotationKind::SpecialEvent),
    ] {
        store
            .add(
                "personal",
                MapAnnotation {
                    id: id.into(),
                    scheme_id: "personal".into(),
                    map_key: map.into(),
                    kind,
                    cell: Cell::new(1, 2),
                    name: id.into(),
                    note: String::new(),
                    created_at: 1,
                    updated_at: 1,
                },
            )
            .unwrap();
    }
    assert_eq!(store.for_map(r"map\0\1.dat").len(), 2);
    store
        .update(
            "a2",
            AnnotationKind::Npc,
            "新名称".into(),
            "新备注".into(),
            50,
        )
        .unwrap();
    let updated = store.get("a2").unwrap();
    assert_eq!(updated.kind, AnnotationKind::Npc);
    assert_eq!(updated.name, "新名称");
    assert_eq!(updated.note, "新备注");
    assert_eq!(updated.updated_at, 50);
    store.delete("a1").unwrap();
    assert!(store.get("a1").is_none());
}

#[test]
fn version_one_annotations_migrate_into_the_personal_scheme() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map_annotations.json");
    std::fs::write(
        &path,
        r#"{
          "schema_version": 1,
          "annotations": [{
            "id": "old", "map_key": "map\\0\\1.dat", "kind": "npc",
            "cell": {"east": 8, "south": 9}, "name": "旧标注"
          }]
        }"#,
    )
    .unwrap();
    let store = AnnotationStore::load(&path);
    assert_eq!(store.schemes().len(), 1);
    assert_eq!(store.schemes()[0].name, "我的标注");
    assert_eq!(store.get("old").unwrap().scheme_id, "personal");
    assert_eq!(store.for_map(r"map\0\1.dat").len(), 1);
}

#[test]
fn schemes_own_their_maps_and_overlay_when_loaded() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = AnnotationStore::empty(temp.path().join("map_annotations.json"));
    let task_a = store
        .create_scheme("任务 A", cg_guide::AnnotationSchemeOrigin::Local, 10)
        .unwrap();
    let task_b = store
        .create_scheme("任务 B", cg_guide::AnnotationSchemeOrigin::Local, 10)
        .unwrap();
    for (id, scheme_id) in [("a", &task_a), ("b", &task_b)] {
        store
            .add(
                scheme_id,
                MapAnnotation {
                    id: id.into(),
                    scheme_id: scheme_id.clone(),
                    map_key: r"map\0\1.dat".into(),
                    kind: AnnotationKind::Npc,
                    cell: Cell::new(1, 1),
                    name: id.into(),
                    note: String::new(),
                    created_at: 1,
                    updated_at: 1,
                },
            )
            .unwrap();
    }
    assert_eq!(store.for_map(r"map\0\1.dat").len(), 2);
    assert_eq!(store.scheme(&task_a).unwrap().map_count(), 1);
    store.set_scheme_active(&task_a, false).unwrap();
    assert_eq!(store.for_map(r"map\0\1.dat")[0].id, "b");
    store.set_scheme_active(&task_a, true).unwrap();
    assert_eq!(store.for_map(r"map\0\1.dat").len(), 2);
    store
        .set_map_active(&task_a, r"map\0\1.dat", false)
        .unwrap();
    assert_eq!(store.for_map(r"map\0\1.dat")[0].id, "b");
    assert!(store.is_scheme_active(&task_a));
    assert!(!store.is_map_active(&task_a, r"map\0\1.dat"));

    store.save().unwrap();
    let loaded = AnnotationStore::load(temp.path().join("map_annotations.json"));
    assert_eq!(loaded.for_map(r"MAP\0\1.DAT")[0].id, "b");
    assert!(loaded.is_scheme_active(&task_a));
    assert!(!loaded.is_map_active(&task_a, r"map\0\1.dat"));
}

#[test]
fn imported_scheme_names_do_not_overwrite_existing_work() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = AnnotationStore::empty(temp.path().join("map_annotations.json"));
    store
        .create_scheme("任务A", cg_guide::AnnotationSchemeOrigin::Local, 1)
        .unwrap();
    assert_eq!(store.available_scheme_name("任务A"), "任务A (2)");
    assert_eq!(store.available_scheme_name("任务B"), "任务B");
    assert!(store
        .create_scheme("任务A", cg_guide::AnnotationSchemeOrigin::Imported, 2)
        .is_err());
}

#[test]
fn version_two_flat_visibility_migrates_into_scheme_owned_maps() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map_annotations.json");
    std::fs::write(
        &path,
        r#"{
          "schema_version": 2,
          "schemes": [
            {"id":"personal","name":"我的标注","origin":"personal"},
            {"id":"scheme:a","name":"任务A","origin":"local"},
            {"id":"scheme:b","name":"导入任务B","origin":"imported"}
          ],
          "annotations": [
            {"id":"p","scheme_id":"personal","map_key":"map\\0\\1.dat","kind":"npc","cell":{"east":1,"south":2},"name":"个人"},
            {"id":"a1","scheme_id":"scheme:a","map_key":"map\\0\\1.dat","kind":"npc","cell":{"east":3,"south":4},"name":"A1"},
            {"id":"a2","scheme_id":"scheme:a","map_key":"map\\0\\2.dat","kind":"special_event","cell":{"east":5,"south":6},"name":"A2"},
            {"id":"b","scheme_id":"scheme:b","map_key":"map\\0\\2.dat","kind":"special_event","cell":{"east":7,"south":8},"name":"B"}
          ],
          "visibility": {
            "map\\0\\1.dat":{"scheme:a":false},
            "map\\0\\2.dat":{"scheme:b":true}
          }
        }"#,
    )
    .unwrap();
    let store = AnnotationStore::load(&path);
    let task_a = store.scheme("scheme:a").unwrap();
    assert!(task_a.enabled);
    assert_eq!(task_a.map_count(), 2);
    assert!(!task_a.maps[r"map\0\1.dat"].active);
    assert!(task_a.maps[r"map\0\2.dat"].active);
    assert!(store.is_scheme_active("scheme:b"));
    assert!(store.is_map_active("scheme:b", r"map\0\2.dat"));

    store.save().unwrap();
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(saved["schema_version"], 4);
    assert!(saved.get("annotations").is_none());
    assert_eq!(
        saved["schemes"][1]["maps"][r"map\0\2.dat"]["annotations"][0]["id"],
        "a2"
    );
    let loaded = AnnotationStore::load(&path);
    assert_eq!(loaded.for_scheme("scheme:a").len(), 2);
    assert_eq!(loaded.for_map(r"map\0\2.dat").len(), 2);
}

#[test]
fn routes_belong_to_a_scheme_child_map_and_persist_as_v4() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map_annotations.json");
    let mut store = AnnotationStore::empty(&path);
    let scheme = store
        .create_scheme("迷宫走法", cg_guide::AnnotationSchemeOrigin::Local, 1)
        .unwrap();
    store
        .add_route(
            &scheme,
            r"map\0\1.dat",
            cg_guide::MapRoute {
                id: "route:1:one".into(),
                name: "一层推荐走法".into(),
                note: "贴左墙".into(),
                waypoints: vec![Cell::new(1, 1), Cell::new(5, 2), Cell::new(8, 8)],
                direction: cg_guide::RouteDirection::Forward,
                style: cg_guide::RouteStyle::Recommended,
                visible: true,
                created_at: 1,
                updated_at: 1,
            },
        )
        .unwrap();
    assert_eq!(store.routes_for_map(&scheme, r"MAP\0\1.DAT").len(), 1);
    assert_eq!(store.for_map(r"map\0\1.dat").len(), 0);
    store.save().unwrap();
    let raw: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(raw["schema_version"], 4);
    assert_eq!(
        raw["schemes"][1]["maps"][r"map\0\1.dat"]["routes"][0]["waypoints"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let loaded = AnnotationStore::load(&path);
    assert_eq!(
        loaded.get_route("route:1:one").unwrap().name,
        "一层推荐走法"
    );
}
