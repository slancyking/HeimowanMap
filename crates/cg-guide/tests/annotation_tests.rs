use cg_core::Cell;
use cg_guide::annotation::{AnnotationKind, AnnotationStore, MapAnnotation};

#[test]
fn annotations_round_trip_with_kind_name_and_note() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("map_annotations.json");
    let mut store = AnnotationStore::load(&path);
    store
        .add(MapAnnotation {
            id: "a1".into(),
            map_key: r"map\0\59500.dat".into(),
            kind: AnnotationKind::Npc,
            cell: Cell::new(12, 34),
            name: "任务 NPC".into(),
            note: "晚上出现，带解毒药".into(),
            created_at: 100,
            updated_at: 100,
        })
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
            .add(MapAnnotation {
                id: id.into(),
                map_key: map.into(),
                kind,
                cell: Cell::new(1, 2),
                name: id.into(),
                note: String::new(),
                created_at: 1,
                updated_at: 1,
            })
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
