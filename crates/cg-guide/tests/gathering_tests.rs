use cg_core::Cell;
use cg_guide::gathering::{
    CoordinatePrecision, GatheringLibrary, GatheringLocation, GatheringPack, GatheringSkill,
    MarkerOrigin, NavigationRejection,
};
use std::collections::BTreeSet;

fn locations<'a>(pack: &'a GatheringPack, item_id: &str) -> Vec<&'a GatheringLocation> {
    pack.locations_for_item(item_id)
}

fn only_location<'a>(
    pack: &'a GatheringPack,
    item_id: &str,
    map_id: &str,
) -> &'a GatheringLocation {
    let matches: Vec<_> = locations(pack, item_id)
        .into_iter()
        .filter(|location| location.map_id == map_id)
        .collect();
    assert_eq!(matches.len(), 1, "{item_id} on {map_id}");
    matches[0]
}

#[test]
fn bundled_guides_replace_the_wiki_pack_and_keep_the_four_skills() {
    let pack = GatheringPack::bundled().unwrap();
    assert_eq!(pack.schema_version(), 1);
    assert_eq!(pack.items().len(), 93);
    assert_eq!(pack.locations().len(), 161);

    for (skill, item_count, location_count) in [
        (GatheringSkill::Mining, 19, 34),
        (GatheringSkill::Hunting, 37, 59),
        (GatheringSkill::Logging, 26, 44),
        (GatheringSkill::Cutting, 11, 24),
    ] {
        let items = pack.items_by_skill(skill);
        assert_eq!(items.len(), item_count, "{skill:?} item count");
        assert!(items.windows(2).all(|pair| {
            (pair[0].level, pair[0].order, &pair[0].name, &pair[0].id)
                <= (pair[1].level, pair[1].order, &pair[1].name, &pair[1].id)
        }));
        let ids: BTreeSet<_> = items.iter().map(|item| item.id.as_str()).collect();
        let count = pack
            .locations()
            .iter()
            .filter(|location| ids.contains(location.item_id.as_str()))
            .count();
        assert_eq!(count, location_count, "{skill:?} location count");
    }

    let source_ids: Vec<_> = pack
        .sources()
        .iter()
        .map(|source| source.id.as_str())
        .collect();
    assert_eq!(
        source_ids,
        [
            "guide-mining",
            "guide-flowers",
            "guide-wood",
            "guide-hunting",
            "guide-cutting"
        ]
    );
    assert!(pack.items().iter().all(|item| !item.special));
    for removed in [
        "冰凍愛麗絲",
        "孟宗竹",
        "竹子",
        "鋼騎之礦",
        "蝙蝠",
        "太古的道具",
    ] {
        assert!(
            pack.items().iter().all(|item| item.name != removed),
            "old Wiki-only item {removed} leaked into the replacement pack"
        );
    }
}

#[test]
fn flowers_and_wood_are_both_logging_items_in_guide_order() {
    let pack = GatheringPack::bundled().unwrap();
    let logging = pack.items_by_skill(GatheringSkill::Logging);
    let names: Vec<_> = logging.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "蘋果薄荷",
            "印度輕木",
            "檸檬草",
            "樅",
            "蝴蝶花",
            "黃月木",
            "茱萸木",
            "果梨",
            "鐵杉",
            "桃木",
            "琵琶木",
            "番紅花",
            "赤松",
            "百里香",
            "朴",
            "瞿麥",
            "香草",
            "魔法紅蘿蔔",
            "杉",
            "單木",
            "茴香",
            "絲柏",
            "七葉樹",
            "幻想花",
            "梣",
            "曼德拉草",
        ]
    );
    assert_eq!(
        logging
            .iter()
            .filter(|item| item.source_id == "guide-flowers")
            .count(),
        14
    );
    assert_eq!(
        logging
            .iter()
            .filter(|item| item.source_id == "guide-wood")
            .count(),
        12
    );
    for flower_or_wood in ["蘋果薄荷", "幻想花", "曼德拉草", "印度輕木", "鐵杉", "梣"]
    {
        assert_eq!(
            pack.items()
                .iter()
                .find(|item| item.name == flower_or_wood)
                .unwrap()
                .skill,
            GatheringSkill::Logging
        );
    }
}

#[test]
fn guide_level_labels_and_cloth_aliases_are_preserved() {
    let pack = GatheringPack::bundled().unwrap();
    let mining_labels: Vec<_> = pack
        .items_by_skill(GatheringSkill::Mining)
        .into_iter()
        .map(|item| item.level_label.as_str())
        .collect();
    assert_eq!(
        mining_labels,
        [
            "1A", "1B", "2", "3A", "3B", "3C", "4", "5A", "5B", "6", "7", "8A", "8B", "8C", "9A",
            "9B", "10A", "10B", "11"
        ]
    );
    let cutting = pack.items_by_skill(GatheringSkill::Cutting);
    assert_eq!(
        cutting
            .iter()
            .map(|item| item.level_label.as_str())
            .collect::<Vec<_>>(),
        ["1", "2", "3", "4", "5", "6", "7", "8A", "8B", "9", "10"]
    );
    assert!(cutting.iter().all(|item| item.aliases.len() >= 2));
    assert_eq!(
        pack.item("cutting:hemp").unwrap().aliases,
        ["麻布", "亞麻布"]
    );
    assert_eq!(
        pack.item("cutting:abanis-cotton").unwrap().aliases,
        ["阿巴尼斯製的線", "阿巴尼斯製的布", "阿巴尼斯棉線"]
    );
    let carrot = pack.item("logging:magic-carrot").unwrap();
    assert_eq!(
        (carrot.skill, carrot.level, carrot.level_label.as_str()),
        (GatheringSkill::Logging, 8, "8C")
    );
}

#[test]
fn guide_notes_cover_independent_and_vertically_shared_cells() {
    let pack = GatheringPack::bundled().unwrap();
    let apple_mint = locations(&pack, "logging:apple-mint");
    assert_eq!(apple_mint.len(), 2);
    assert_eq!(apple_mint[0].note, "");
    assert_eq!(apple_mint[1].note, "由玩家提供 可回補");

    let hemlock = locations(&pack, "logging:hemlock");
    assert_eq!(hemlock.len(), 3);
    assert_eq!(hemlock[0].note, "兩者距離、量產相近");
    assert_eq!(hemlock[1].note, "兩者距離、量產相近");
    assert_eq!(hemlock[2].note, "由玩家推薦 產量高");

    let eel = locations(&pack, "hunting:conger-eel");
    assert_eq!(eel.len(), 2);
    assert!(eel
        .iter()
        .all(|location| location.note == "兩個採點均為約800MP 一箱\n數據由玩家提供"));

    let potato_notes: Vec<_> = locations(&pack, "hunting:potato")
        .into_iter()
        .map(|location| location.note.as_str())
        .collect();
    assert_eq!(
        potato_notes,
        [
            "兩個採點均為約800MP 一箱\n數據由玩家提供",
            "兩個採點均為約800MP 一箱\n數據由玩家提供",
            "兩個採點均為約800MP 一箱\n數據由玩家提供",
            "產量最高\n約572mp 一箱\n數據由玩家提供",
            "產量最高\n約572mp 一箱\n數據由玩家提供",
            "比較近 而產量中性\n約728mp 一箱\n數據由玩家提供",
        ]
    );

    let fox = only_location(&pack, "hunting:fox-pelt", "bluecg:map/0/13001.dat");
    assert_eq!(fox.note.lines().count(), 8);
    assert!(fox.note.starts_with("混合腐欄的樹枝\n需持有米摩沙的弦樂器"));
    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| !location.note.is_empty())
            .count(),
        111
    );
}

#[test]
fn exact_positions_can_navigate_only_on_their_bound_map() {
    let pack = GatheringPack::bundled().unwrap();
    let star_sand = only_location(&pack, "mining:star-sand", "bluecg:map/0/30002.dat");
    assert_eq!(star_sand.precision, CoordinatePrecision::Exact);
    assert_eq!(star_sand.cell(), Some(Cell::new(92, 246)));
    assert_eq!(star_sand.origin, MarkerOrigin::BuiltIn);
    assert_eq!(
        pack.navigation_target(&star_sand.id, "bluecg:map/0/30002.dat"),
        Ok(Cell::new(92, 246))
    );
    assert_eq!(
        pack.navigation_target(&star_sand.id, "bluecg:map/0/100.dat"),
        Err(NavigationRejection::DifferentMap)
    );

    let ice = only_location(&pack, "mining:eternal-ice-stone", "bluecg:map/0/4405.dat");
    assert_eq!((ice.east, ice.south), (Some(22), Some(24)));
    assert_eq!(ice.note, "任意鑰匙到達的位置");
    assert_eq!(
        pack.navigation_target(&ice.id, "bluecg:map/0/4405.dat"),
        Ok(Cell::new(22, 24))
    );

    let melon = only_location(&pack, "hunting:abanis-melon", "bluecg:map/0/4400.dat");
    assert_eq!(
        (melon.east, melon.south, melon.precision),
        (Some(88), Some(76), CoordinatePrecision::Exact)
    );
    assert_eq!(
        pack.navigation_target(&melon.id, "bluecg:map/0/4400.dat"),
        Ok(Cell::new(88, 76))
    );

    let viper = only_location(&pack, "hunting:wetland-viper", "bluecg:map/0/4457.dat");
    assert_eq!(
        (viper.east, viper.south, viper.precision),
        (Some(37), Some(49), CoordinatePrecision::Exact)
    );
    assert_eq!(
        pack.navigation_target(&viper.id, "bluecg:map/0/4457.dat"),
        Ok(Cell::new(37, 49))
    );
}

#[test]
fn reviewed_range_points_are_navigation_ready() {
    let pack = GatheringPack::bundled().unwrap();
    let cases = [
        (
            "mining:crimson-ore",
            "bluecg:map/0/46014.dat",
            vec![Cell::new(145, 135)],
        ),
        (
            "logging:fantasy-flower",
            "bluecg:map/0/43000.dat",
            vec![Cell::new(308, 877)],
        ),
        (
            "logging:mandrake",
            "bluecg:map/0/43000.dat",
            vec![Cell::new(585, 500), Cell::new(665, 573)],
        ),
        (
            "logging:hemlock",
            "bluecg:map/0/30001.dat",
            vec![Cell::new(433, 109)],
        ),
        (
            "hunting:bamboo-shoot",
            "bluecg:map/0/30001.dat",
            vec![Cell::new(421, 91)],
        ),
        (
            "hunting:parchment",
            "bluecg:map/0/300.dat",
            vec![Cell::new(511, 231), Cell::new(580, 422)],
        ),
        (
            "hunting:onion-special",
            "bluecg:map/0/43000.dat",
            vec![Cell::new(745, 560)],
        ),
    ];
    for (item_id, map_id, expected_cells) in cases {
        let mut found: Vec<_> = locations(&pack, item_id)
            .into_iter()
            .filter(|location| location.map_id == map_id)
            .collect();
        if expected_cells.len() == 1 {
            // Hemlock and bamboo also have other locations on different maps.
            found.retain(|location| location.precision == CoordinatePrecision::Exact);
            if item_id == "hunting:onion-special" {
                found.truncate(1);
            }
        }
        let actual: Vec<_> = found
            .iter()
            .map(|location| location.cell().unwrap())
            .collect();
        assert_eq!(actual, expected_cells, "{item_id} range centers");
        for location in found {
            assert_eq!(location.precision, CoordinatePrecision::Exact);
            assert!(location.place.contains('~'), "authored range stays visible");
            assert_eq!(
                pack.navigation_target(&location.id, map_id),
                Ok(location.cell().unwrap())
            );
        }
    }

    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| location.precision == CoordinatePrecision::Exact)
            .count(),
        148
    );
    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| location.precision == CoordinatePrecision::Area)
            .count(),
        5
    );
}

#[test]
fn nearby_routes_and_unbounded_ranges_never_become_navigation_targets() {
    let pack = GatheringPack::bundled().unwrap();
    let nearby = only_location(&pack, "mining:iron", "bluecg:map/0/11501.dat");
    assert_eq!(nearby.precision, CoordinatePrecision::Nearby);
    assert_eq!(nearby.cell(), Some(Cell::new(33, 31)));
    assert!(!nearby.can_navigate());
    assert_eq!(
        pack.navigation_target(&nearby.id, "bluecg:map/0/11501.dat"),
        Err(NavigationRejection::Imprecise)
    );

    let stairs = only_location(&pack, "mining:iron", "bluecg:map/0/11000.dat");
    assert_eq!(stairs.precision, CoordinatePrecision::Area);
    assert_eq!(stairs.cell(), None);
    assert_eq!(stairs.note, "非礦工限定");

    // An entrance description with no numeric cell remains read-only.
    let copper = only_location(&pack, "mining:copper", "bluecg:map/0/11013.dat");
    assert_eq!(copper.precision, CoordinatePrecision::Area);
    assert_eq!(copper.cell(), None);
    assert_eq!(
        pack.navigation_target(&copper.id, "bluecg:map/0/11013.dat"),
        Err(NavigationRejection::Imprecise)
    );
}

#[test]
fn reviewed_place_names_bind_to_the_correct_map_files() {
    let pack = GatheringPack::bundled().unwrap();

    let tomato = locations(&pack, "hunting:tomato");
    assert_eq!(
        tomato
            .iter()
            .map(|location| location.map_id.as_str())
            .collect::<Vec<_>>(),
        ["bluecg:map/0/100.dat", "bluecg:map/0/30001.dat"]
    );
    assert!(tomato.iter().all(|location| location.cell().is_none()));

    let sand = only_location(&pack, "mining:star-sand", "bluecg:map/0/30002.dat");
    assert_eq!((sand.east, sand.south), (Some(92), Some(246)));
    assert!(sand.note.contains("3000MP 200粒"));

    let powder = only_location(&pack, "mining:light-powder", "bluecg:map/0/65200.dat");
    assert_eq!(
        (powder.east, powder.south, powder.precision),
        (Some(493), Some(605), CoordinatePrecision::Exact)
    );
    assert!(powder.note.contains("能量手套"));

    let aluminum = only_location(&pack, "mining:aluminum", "bluecg:map/0/32505.dat");
    assert_eq!((aluminum.east, aluminum.south), (Some(24), Some(7)));
    assert!(aluminum.note.contains("可回補 產量理想 推薦"));

    let curry = only_location(&pack, "hunting:curry-roux", "bluecg:map/0/30001.dat");
    assert_eq!((curry.east, curry.south), (Some(430), Some(49)));
    assert_eq!(curry.note, "由玩家推薦");

    let egg = only_location(&pack, "hunting:egg", "bluecg:map/0/59502.dat");
    assert_eq!((egg.east, egg.south), (Some(173), Some(134)));
    assert_eq!(egg.note, "法術系建議採點 不受傷");

    let fox = only_location(&pack, "hunting:fox-pelt", "bluecg:map/0/13001.dat");
    assert_eq!((fox.east, fox.south), (Some(65), Some(21)));

    let melon = only_location(&pack, "hunting:abanis-melon", "bluecg:map/0/4400.dat");
    assert_eq!((melon.east, melon.south), (Some(88), Some(76)));
    assert_eq!(melon.place, "魔法大學(88,76)");

    let viper = only_location(&pack, "hunting:wetland-viper", "bluecg:map/0/4457.dat");
    assert_eq!((viper.east, viper.south), (Some(37), Some(49)));
    assert!(viper.place.contains("地底湖地下2樓"));
    assert!(pack
        .locations_for_item("hunting:wetland-viper")
        .iter()
        .all(|location| location.map_id == "bluecg:map/0/4457.dat"));

    let onion = only_location(&pack, "hunting:onion-special", "bluecg:map/0/43000.dat");
    assert_eq!(onion.place, "庫魯克斯島 (740,555 ~ 750,565)");

    let crimson = only_location(&pack, "mining:crimson-ore", "bluecg:map/0/46014.dat");
    assert_eq!(
        crimson.place,
        "伊利斯礦山入口大坑道(145.135 ~ 155.140) 一帶"
    );
    assert_eq!((crimson.east, crimson.south), (Some(145), Some(135)));
    assert_eq!(crimson.precision, CoordinatePrecision::Exact);

    let fantasy = only_location(&pack, "logging:fantasy-flower", "bluecg:map/0/43000.dat");
    assert_eq!(fantasy.place, "庫魯克斯島 (307,875 ~ 310,880)");
    assert!(fantasy.note.contains("魯米那斯村的門口"));

    let mandrake_places: Vec<_> = locations(&pack, "logging:mandrake")
        .into_iter()
        .map(|location| location.place.as_str())
        .collect();
    assert_eq!(
        mandrake_places,
        [
            "庫魯克斯島 (582,498 ~ 588,503)",
            "庫魯克斯島 (660,571 ~ 670,576)",
        ]
    );
    assert!(locations(&pack, "logging:mandrake")
        .iter()
        .all(|location| location.map_id == "bluecg:map/0/43000.dat"));

    let bamboo = only_location(&pack, "hunting:bamboo-shoot", "bluecg:map/0/30001.dat");
    assert_eq!(bamboo.place, "德威特島(414-428.88~94)");
    assert_eq!(bamboo.note, "由玩家推薦");

    let parchment_places: Vec<_> = locations(&pack, "hunting:parchment")
        .into_iter()
        .map(|location| location.place.as_str())
        .collect();
    assert_eq!(
        parchment_places,
        ["索奇亞 (508,228 ~ 515,235)", "索奇亞 (578,420 ~ 583,425)",]
    );
    assert!(locations(&pack, "hunting:parchment")
        .iter()
        .all(|location| location.map_id == "bluecg:map/0/300.dat"
            && location.precision == CoordinatePrecision::Exact));

    let pork = only_location(&pack, "hunting:pork", "bluecg:map/0/100.dat");
    assert_eq!(
        (pork.east, pork.south, pork.precision),
        (Some(300), Some(440), CoordinatePrecision::Nearby)
    );
    assert_eq!(pork.note, "採集率提升");
}

#[test]
fn alternative_cells_expand_while_sparse_or_shared_locations_survive() {
    let pack = GatheringPack::bundled().unwrap();
    let satin = locations(&pack, "cutting:satin-silk");
    let cells: Vec<_> = satin
        .iter()
        .filter(|location| location.map_id == "bluecg:map/0/400.dat")
        .map(|location| (location.east.unwrap(), location.south.unwrap()))
        .collect();
    assert_eq!(cells, [(365, 439), (360, 460)]);
    let island_cells: Vec<_> = satin
        .iter()
        .filter(|location| location.map_id == "bluecg:map/0/65448.dat")
        .map(|location| (location.east.unwrap(), location.south.unwrap()))
        .collect();
    assert_eq!(island_cells, [(78, 88), (94, 92)]);

    let silver = locations(&pack, "mining:pure-silver");
    assert_eq!(
        silver
            .iter()
            .filter(|location| location.map_id == "bluecg:map/0/59503.dat"
                || location.map_id == "bluecg:map/0/59504.dat")
            .count(),
        2,
        "both highland terrain variants retain the reviewed pin"
    );

    assert!(pack
        .locations()
        .iter()
        .all(|location| match location.precision {
            CoordinatePrecision::Exact | CoordinatePrecision::Nearby => location.cell().is_some(),
            CoordinatePrecision::Area => location.cell().is_none(),
        }));
    let ids: BTreeSet<_> = pack
        .locations()
        .iter()
        .map(|location| location.id.as_str())
        .collect();
    assert_eq!(ids.len(), pack.locations().len());
    assert!(pack
        .locations()
        .iter()
        .all(|location| pack.item(&location.item_id).is_some()));
}

#[test]
fn builtin_and_personal_locations_on_one_cell_remain_distinct() {
    let pack = GatheringPack::bundled().unwrap();
    let mut library = GatheringLibrary::from_pack(pack);
    let personal = GatheringLocation {
        id: "personal:iron:1".into(),
        item_id: "mining:iron".into(),
        map_id: "bluecg:map/0/11501.dat".into(),
        place: "个人备注".into(),
        east: Some(33),
        south: Some(31),
        precision: CoordinatePrecision::Nearby,
        note: "效率更高".into(),
        source_id: "personal".into(),
        origin: MarkerOrigin::Personal,
    };
    library.add_personal_location(personal).unwrap();
    let at_cell: Vec<_> = library
        .markers_for_map("bluecg:map/0/11501.dat", None, Some("mining:iron"))
        .into_iter()
        .filter(|marker| marker.location.east == Some(33) && marker.location.south == Some(31))
        .collect();
    assert_eq!(at_cell.len(), 2);
    assert!(at_cell
        .iter()
        .any(|marker| marker.location.origin == MarkerOrigin::BuiltIn));
    assert!(at_cell
        .iter()
        .any(|marker| marker.location.origin == MarkerOrigin::Personal));
}
