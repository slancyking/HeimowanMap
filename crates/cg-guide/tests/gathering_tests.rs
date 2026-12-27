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
fn paused_mainland_classic_profile_has_an_empty_gathering_pack() {
    let pack = GatheringPack::bundled_for_profile(cg_guide::MAINLAND_CLASSIC_PROFILE).unwrap();
    assert!(pack.sources().is_empty());
    assert!(pack.items().is_empty());
    assert!(pack.locations().is_empty());
    assert!(pack.available_skills().is_empty());
}

#[test]
fn bundled_guides_and_hunting_supplement_keep_the_four_skills() {
    let pack = GatheringPack::bundled().unwrap();
    assert_eq!(pack.schema_version(), 1);
    assert_eq!(pack.items().len(), 109);
    assert_eq!(pack.locations().len(), 274);

    for (skill, item_count, location_count) in [
        (GatheringSkill::Mining, 20, 72),
        (GatheringSkill::Hunting, 52, 96),
        (GatheringSkill::Logging, 26, 80),
        (GatheringSkill::Cutting, 11, 26),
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
            "guide-cutting",
            "bluecg-wiki-hunting",
            "bluecg-wiki-mining",
            "bluecg-wiki-wood",
            "bluecg-wiki-flowers",
            "bluecg-wiki-textile"
        ]
    );
    assert!(pack.items().iter().all(|item| !item.special));
    for removed in ["冰凍愛麗絲", "孟宗竹", "竹子", "鋼騎之礦", "太古的道具"] {
        assert!(
            pack.items().iter().all(|item| item.name != removed),
            "old Wiki-only item {removed} leaked into the replacement pack"
        );
    }
}

#[test]
fn bluecg_wiki_supplement_adds_task_items_and_missed_cooking_coordinates() {
    let pack = GatheringPack::bundled().unwrap();
    assert!(pack
        .items_by_skill(GatheringSkill::Hunting)
        .iter()
        .any(|item| item.id == "hunting:soybean" && item.name == "大豆"));
    for (item, map, east, south) in [
        ("peach-striped-snake", 45001, 27, 30),
        ("peach-mite", 45002, 27, 30),
        ("peach-crest", 45003, 27, 30),
        ("black-bream", 33000, 674, 387),
        ("moss-lizard", 300, 528, 326),
        ("devil-fish", 300, 282, 404),
        ("well-frog", 13001, 135, 5),
        ("sesame-doll", 59502, 198, 128),
        ("giant-black-shrimp", 59500, 170, 150),
        ("salmon", 59502, 173, 134),
    ] {
        let location = only_location(
            &pack,
            &format!("hunting:{item}"),
            &format!("bluecg:map/0/{map}.dat"),
        );
        assert_eq!((location.east, location.south), (Some(east), Some(south)));
        assert_eq!(location.precision, CoordinatePrecision::Exact);
    }

    let mackerel: Vec<_> = locations(&pack, "hunting:horse-mackerel")
        .into_iter()
        .map(|location| location.cell().unwrap())
        .collect();
    assert_eq!(
        mackerel,
        [
            Cell::new(608, 308),
            Cell::new(514, 196),
            Cell::new(547, 14),
            Cell::new(683, 76),
            Cell::new(644, 61),
        ]
    );
    let apple = only_location(&pack, "hunting:love-apple", "bluecg:map/0/400.dat");
    assert_eq!(apple.precision, CoordinatePrecision::Nearby);
    assert_eq!(apple.cell(), Some(Cell::new(267, 558)));
    assert!(!apple.can_navigate());
    let bat = only_location(&pack, "hunting:bat", "bluecg:map/0/1152.dat");
    assert_eq!(bat.precision, CoordinatePrecision::Area);
    assert_eq!(bat.cell(), None);
    assert!(bat.note.contains("變身卡製作配方"));
    let wyrm = only_location(&pack, "hunting:wyrm", "bluecg:map/0/100.dat");
    assert_eq!(wyrm.precision, CoordinatePrecision::Area);
    assert_eq!(wyrm.place, "芙蕾雅島全域");

    let soybean = only_location(&pack, "hunting:soybean", "bluecg:map/0/59510.dat");
    assert_eq!(soybean.cell(), Some(Cell::new(111, 54)));
    let egg = only_location(&pack, "hunting:egg", "bluecg:map/0/15203.dat");
    assert_eq!(egg.cell(), Some(Cell::new(80, 38)));
    let butter = only_location(&pack, "hunting:premium-butter", "bluecg:map/0/43000.dat");
    assert_eq!(butter.cell(), Some(Cell::new(467, 669)));
    let onion: Vec<_> = locations(&pack, "hunting:onion-special")
        .into_iter()
        .filter(|location| location.map_id == "bluecg:map/0/43000.dat")
        .collect();
    assert_eq!(onion.len(), 2);
    assert!(onion
        .iter()
        .any(|location| location.precision == CoordinatePrecision::Area));
    assert!(pack.source("bluecg-wiki-hunting").is_some());
}

#[test]
fn bluecg_wiki_collect_supplement_adds_mining_logging_and_textile_rows() {
    let pack = GatheringPack::bundled().unwrap();
    let dragon = only_location(&pack, "mining:blue-dragon-scale", "bluecg:map/0/4409.dat");
    assert_eq!(dragon.cell(), Some(Cell::new(63, 36)));
    assert!(dragon.note.contains("魔法大學的測驗"));
    assert!(dragon.note.contains("彩葉原之戀"));

    for (item, map, cell) in [
        ("mining:iron", 11004, Cell::new(48, 10)),
        ("mining:pure-silver", 11022, Cell::new(50, 53)),
        ("mining:damascus-ore", 46015, Cell::new(78, 35)),
        ("mining:crimson-ore", 34002, Cell::new(17, 4)),
        ("logging:yellow-moon", 100, Cell::new(625, 133)),
        ("logging:red-pine", 100, Cell::new(400, 550)),
        ("logging:cedar", 43000, Cell::new(433, 698)),
        ("logging:single-wood", 43000, Cell::new(501, 443)),
        ("cutting:wool", 30001, Cell::new(147, 348)),
        ("cutting:yarn", 30001, Cell::new(292, 574)),
    ] {
        assert!(
            locations(&pack, item)
                .into_iter()
                .any(
                    |location| location.map_id == format!("bluecg:map/0/{map}.dat")
                        && location.cell() == Some(cell)
                ),
            "{item} missing ({},{}) on {map}",
            cell.east,
            cell.south
        );
    }

    for (item, map, cell) in [
        ("logging:lemongrass", 100, Cell::new(632, 169)),
        ("logging:peachwood", 100, Cell::new(522, 126)),
        ("logging:thyme", 59503, Cell::new(150, 268)),
        ("logging:horse-chestnut", 59505, Cell::new(125, 189)),
        ("logging:fantasy-flower", 400, Cell::new(667, 320)),
        ("logging:fantasy-flower", 33000, Cell::new(623, 408)),
        ("logging:mandrake", 43000, Cell::new(607, 764)),
    ] {
        assert!(locations(&pack, item).into_iter().any(|location| {
            location.map_id == format!("bluecg:map/0/{map}.dat") && location.cell() == Some(cell)
        }));
    }

    let bridge = locations(&pack, "mining:mythril")
        .into_iter()
        .find(|location| {
            location.map_id == "bluecg:map/0/59503.dat"
                && location.cell() == Some(Cell::new(189, 130))
        })
        .unwrap();
    assert!(bridge.note.contains("混合幻之銀"));
    assert_eq!(
        locations(&pack, "mining:iron")
            .into_iter()
            .filter(|location| location.map_id == "bluecg:map/0/11000.dat")
            .count(),
        2
    );
    assert!(pack.source("bluecg-wiki-mining").is_some());
    assert!(pack.source("bluecg-wiki-wood").is_some());
    assert!(pack.source("bluecg-wiki-flowers").is_some());
    assert!(pack.source("bluecg-wiki-textile").is_some());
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
            "1A", "1B", "2", "3A", "3B", "3C", "4", "5A", "5B", "6", "7", "8A", "8B", "8C", "8",
            "9A", "9B", "10A", "10B", "11"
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
    assert_eq!(hemlock.len(), 4);
    assert_eq!(hemlock[0].note, "兩者距離、量產相近");
    assert_eq!(hemlock[1].note, "兩者距離、量產相近");
    assert_eq!(hemlock[2].note, "由玩家推薦 產量高");
    assert_eq!(hemlock[3].note, "");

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

    let fox = only_location(&pack, "hunting:fox-pelt", "bluecg:map/0/15568.dat");
    assert_eq!(fox.note.lines().count(), 8);
    assert!(fox.note.starts_with("混合腐欄的樹枝\n需持有米摩沙的弦樂器"));
    assert!(fox.note.contains("米摩沙的弦樂器可以放入BBS"));
    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| !location.note.is_empty())
            .count(),
        142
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
        // This regression covers authored ranges converted to walkable centers;
        // ordinary exact points imported from the Wiki are intentionally excluded.
        found.retain(|location| {
            location.precision == CoordinatePrecision::Exact && location.place.contains('~')
        });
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
        246
    );
    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| location.precision == CoordinatePrecision::Area)
            .count(),
        18
    );
    assert_eq!(
        pack.locations()
            .iter()
            .filter(|location| location.precision == CoordinatePrecision::Nearby)
            .count(),
        10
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

    let stairs = locations(&pack, "mining:iron")
        .into_iter()
        .find(|location| {
            location.map_id == "bluecg:map/0/11000.dat"
                && location.precision == CoordinatePrecision::Area
        })
        .unwrap();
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

    let fox = only_location(&pack, "hunting:fox-pelt", "bluecg:map/0/15568.dat");
    assert_eq!((fox.east, fox.south), (Some(65), Some(21)));
    assert_eq!(fox.place, "風之洞窟頂層 大風穴山頂(65.21)");
    assert!(pack
        .locations_for_item("hunting:fox-pelt")
        .iter()
        .all(|location| location.map_id == "bluecg:map/0/15568.dat"));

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

    let onion = locations(&pack, "hunting:onion-special")
        .into_iter()
        .find(|location| {
            location.map_id == "bluecg:map/0/43000.dat"
                && location.precision == CoordinatePrecision::Exact
        })
        .unwrap();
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
        .filter(|location| location.place.contains('~'))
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
        .filter(|location| location.place.contains('~'))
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
