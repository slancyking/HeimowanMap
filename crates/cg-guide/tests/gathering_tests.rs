use cg_core::Cell;
use cg_guide::gathering::{
    GatheringLibrary, GatheringLocation, GatheringPack, GatheringSkill, MarkerOrigin,
    NavigationRejection,
};

#[test]
fn bundled_pack_contains_all_four_skills_sorted_by_level() {
    let pack = GatheringPack::bundled().unwrap();
    for skill in GatheringSkill::ALL {
        let items = pack.items_by_skill(skill);
        assert!(!items.is_empty());
        assert!(items
            .windows(2)
            .all(|pair| { (pair[0].level, &pair[0].name) <= (pair[1].level, &pair[1].name) }));
    }
}

#[test]
fn special_quest_items_are_restored_without_marking_the_kitchen_exterior_as_bat() {
    let pack = GatheringPack::bundled().unwrap();
    let bat = pack.item("hunting:bat").unwrap();
    assert!(bat.special);
    assert!(!pack.item("hunting:tomato").unwrap().special);
    let locations = pack.locations_for_item(&bat.id);
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].place, "法蘭城畢夫魯家(206,37)的廚房");
    assert_eq!(locations[0].map_id, "reference:wiki");
    assert!(locations[0].cell().is_none());
    assert_eq!(pack.items().len(), 119);
    assert!(!pack.locations().iter().any(|location| {
        location.map_id == "bluecg:map/0/1000.dat"
            && location.east == Some(206)
            && location.south == Some(37)
    }));
}

#[test]
fn every_bundled_item_keeps_its_wiki_locations_including_unbound_references() {
    let pack = GatheringPack::bundled().unwrap();
    for item in pack.items() {
        assert!(
            !pack.locations_for_item(&item.id).is_empty(),
            "{} has no bundled Wiki location",
            item.name
        );
    }
    let exact = pack
        .locations()
        .iter()
        .filter(|location| location.precision == cg_guide::CoordinatePrecision::Exact)
        .count();
    let references = pack
        .locations()
        .iter()
        .filter(|location| location.map_id.starts_with("reference:"))
        .count();
    assert!(exact >= 250, "expected the reviewed Wiki pins, got {exact}");
    assert!(references > 0, "unbound Wiki rows must remain visible");
}

#[test]
fn exact_current_map_location_is_navigation_ready() {
    let pack = GatheringPack::bundled().unwrap();
    let item = pack.item("mining:iron").unwrap();
    assert_eq!(item.skill, GatheringSkill::Mining);
    let location = pack
        .locations_for_item(&item.id)
        .into_iter()
        .find(|location| location.id == "mining:iron:11013:16:12")
        .unwrap();
    assert_eq!(
        pack.navigation_target(&location.id, "bluecg:map/0/11013.dat")
            .unwrap(),
        Cell::new(16, 12)
    );
    assert_eq!(location.origin, MarkerOrigin::BuiltIn);
}

#[test]
fn vague_or_cross_map_locations_never_become_navigation_targets() {
    let pack = GatheringPack::bundled().unwrap();
    let nearby = GatheringLocation {
        id: "test-nearby".into(),
        item_id: "mining:iron".into(),
        map_id: "bluecg:map/0/11013.dat".into(),
        place: "测试".into(),
        east: Some(16),
        south: Some(12),
        precision: cg_guide::gathering::CoordinatePrecision::Nearby,
        note: "附近".into(),
        source_id: "test".into(),
        origin: MarkerOrigin::BuiltIn,
    };
    let mut library = GatheringLibrary::from_pack(pack);
    library.add_personal_location(nearby.clone()).unwrap();
    assert_eq!(
        library.navigation_target(&nearby.id, "bluecg:map/0/11013.dat"),
        Err(NavigationRejection::Imprecise)
    );
    assert_eq!(
        library.navigation_target("mining:iron:11013:16:12", "bluecg:map/0/59500.dat"),
        Err(NavigationRejection::DifferentMap)
    );
}

#[test]
fn approach_side_labels_do_not_override_the_real_dungeon_map() {
    let pack = GatheringPack::bundled().unwrap();
    let west_cave = pack
        .locations()
        .iter()
        .find(|location| location.place == "莎蓮娜西邊洞窟地下1樓(21.27)(阿巴尼斯村側)")
        .unwrap();
    assert_eq!(west_cave.map_id, "bluecg:map/0/14000.dat");
    assert_eq!((west_cave.east, west_cave.south), (Some(21), Some(27)));
    assert_eq!(west_cave.precision, cg_guide::CoordinatePrecision::Exact);

    let strait = pack
        .locations()
        .iter()
        .find(|location| location.place == "海峽通道地下一樓(34,38)附近(坎那貝拉村側)")
        .unwrap();
    assert_eq!(strait.map_id, "bluecg:map/0/34013.dat");
    assert_eq!((strait.east, strait.south), (Some(34), Some(38)));
    assert_eq!(strait.precision, cg_guide::CoordinatePrecision::Nearby);
}

#[test]
fn light_road_coordinates_belong_to_the_learned_bluecg_map() {
    let pack = GatheringPack::bundled().unwrap();
    let light_road: Vec<_> = pack
        .locations()
        .iter()
        .filter(|location| location.place.contains("光之路"))
        .collect();
    assert_eq!(light_road.len(), 10);
    for location in light_road {
        assert_eq!(location.map_id, "bluecg:map/0/59505.dat");
        assert_eq!(
            location.precision,
            cg_guide::CoordinatePrecision::Exact,
            "{} should be an exact coordinate",
            location.place
        );
        assert!(location.cell().is_some());
    }
    let ginger = pack
        .locations()
        .iter()
        .find(|location| location.place == "光之路(239,90)")
        .unwrap();
    assert_eq!((ginger.east, ginger.south), (Some(239), Some(90)));
}

#[test]
fn weaving_isle_feng_exit_and_collapse_bind_to_verified_maps() {
    let pack = GatheringPack::bundled().unwrap();
    let weaving: Vec<_> = pack
        .locations()
        .iter()
        .filter(|location| location.place.contains("織之島"))
        .collect();
    assert_eq!(weaving.len(), 9);
    assert_eq!(
        weaving
            .iter()
            .filter(|location| location.cell().is_some())
            .count(),
        8
    );
    for location in &weaving {
        assert_eq!(location.map_id, "bluecg:map/0/65448.dat");
    }
    let wool = weaving
        .iter()
        .find(|location| location.place == "織之島(34,34)")
        .unwrap();
    assert_eq!((wool.east, wool.south), (Some(34), Some(34)));

    let exit = pack
        .locations()
        .iter()
        .find(|location| location.place == "索奇亞島加納域洪恩大風穴出口附近(415.298)")
        .unwrap();
    assert_eq!(exit.map_id, "bluecg:map/0/300.dat");
    assert_eq!(exit.precision, cg_guide::CoordinatePrecision::Nearby);

    for (floor, expected) in [
        ("崩壞的入口地下1樓全域", "bluecg:map/0/59697.dat"),
        ("崩壞的入口地下2樓全域", "bluecg:map/0/59698.dat"),
    ] {
        let location = pack
            .locations()
            .iter()
            .find(|location| location.place == floor)
            .unwrap();
        assert_eq!(location.map_id, expected);
        assert_eq!(location.precision, cg_guide::CoordinatePrecision::Area);
        assert!(location.cell().is_none());
    }
}

#[test]
fn builtin_and_personal_locations_on_one_cell_remain_distinct() {
    let pack = GatheringPack::bundled().unwrap();
    let mut library = GatheringLibrary::from_pack(pack);
    let personal = GatheringLocation {
        id: "personal:iron:1".into(),
        item_id: "mining:iron".into(),
        map_id: "bluecg:map/0/11013.dat".into(),
        place: "个人备注".into(),
        east: Some(16),
        south: Some(12),
        precision: cg_guide::gathering::CoordinatePrecision::Exact,
        note: "效率更高".into(),
        source_id: "personal".into(),
        origin: MarkerOrigin::Personal,
    };
    library.add_personal_location(personal).unwrap();
    let at_cell: Vec<_> = library
        .markers_for_map("bluecg:map/0/11013.dat", None, Some("mining:iron"))
        .into_iter()
        .filter(|marker| marker.location.east == Some(16) && marker.location.south == Some(12))
        .collect();
    assert_eq!(at_cell.len(), 2);
    assert!(at_cell
        .iter()
        .any(|marker| marker.location.origin == MarkerOrigin::BuiltIn));
    assert!(at_cell
        .iter()
        .any(|marker| marker.location.origin == MarkerOrigin::Personal));
}
