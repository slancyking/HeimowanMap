#![cfg(feature = "bundled-mainland-classic-guides")]

use cg_core::Cell;
use cg_guide::{
    CoordinatePrecision, GatheringPack, GatheringSkill, MapCatalog, MAINLAND_CLASSIC_PROFILE,
};
use std::collections::BTreeSet;

fn location<'a>(
    pack: &'a GatheringPack,
    item_id: &str,
    map_suffix: &str,
) -> &'a cg_guide::GatheringLocation {
    let map_id = format!("mainland-classic-3000:map/0/{map_suffix}.dat");
    pack.locations()
        .iter()
        .find(|location| location.item_id == item_id && location.map_id == map_id)
        .unwrap_or_else(|| panic!("missing {item_id} on {map_suffix}"))
}

#[test]
fn client_profiles_load_disjoint_gathering_packs() {
    let classic = GatheringPack::bundled_for_profile(MAINLAND_CLASSIC_PROFILE).unwrap();
    let bluecg = GatheringPack::bundled().unwrap();

    assert_eq!(classic.items().len(), 66);
    assert_eq!(classic.locations().len(), 118);
    assert_eq!(classic.sources().len(), 2);
    assert_eq!(
        classic.available_skills(),
        vec![
            GatheringSkill::Mining,
            GatheringSkill::Hunting,
            GatheringSkill::Logging,
        ]
    );
    assert!(classic
        .locations()
        .iter()
        .all(|location| location.map_id.starts_with("mainland-classic-3000:")));
    assert!(classic
        .items()
        .iter()
        .all(|item| item.source_id.starts_with("molibaike-classic-")));
    for location in classic.locations() {
        assert!(classic.item(&location.item_id).is_some());
        assert!(classic.source(&location.source_id).is_some());
    }

    assert_eq!(bluecg.items().len(), 109);
    assert_eq!(bluecg.locations().len(), 274);
    assert_eq!(
        bluecg.available_skills(),
        vec![
            GatheringSkill::Mining,
            GatheringSkill::Hunting,
            GatheringSkill::Logging,
            GatheringSkill::Cutting,
        ]
    );
    assert!(bluecg
        .locations()
        .iter()
        .all(|location| location.map_id.starts_with("bluecg:")));

    let classic_ids: BTreeSet<_> = classic
        .items()
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    let bluecg_ids: BTreeSet<_> = bluecg.items().iter().map(|item| item.id.as_str()).collect();
    let shared: Vec<_> = classic_ids.intersection(&bluecg_ids).copied().collect();
    let classic_only: Vec<_> = classic_ids.difference(&bluecg_ids).copied().collect();
    assert_eq!(shared.len(), 64);
    assert_eq!(
        classic_only,
        vec!["logging:cecil-leaf", "logging:long-wood"]
    );
    assert_eq!(classic.items_by_skill(GatheringSkill::Mining).len(), 12);
    assert_eq!(classic.items_by_skill(GatheringSkill::Hunting).len(), 30);
    assert_eq!(classic.items_by_skill(GatheringSkill::Logging).len(), 24);
    assert!(classic.items_by_skill(GatheringSkill::Cutting).is_empty());
}

#[test]
fn classic_locations_keep_original_coordinates_and_navigation_guards() {
    let pack = GatheringPack::bundled_for_profile(MAINLAND_CLASSIC_PROFILE).unwrap();

    let gold = location(&pack, "mining:gold", "11000");
    assert_eq!(gold.cell(), Some(Cell::new(54, 9)));
    assert_eq!(
        pack.navigation_target(&gold.id, &gold.map_id).unwrap(),
        Cell::new(54, 9)
    );

    let copper = location(&pack, "mining:copper", "11013");
    assert_eq!(copper.cell(), Some(Cell::new(12, 29)));
    assert_eq!(copper.precision, CoordinatePrecision::Nearby);
    assert!(!copper.can_navigate());
    assert_eq!(
        location(&pack, "mining:iron", "11501").cell(),
        Some(Cell::new(33, 30))
    );
    assert_eq!(
        location(&pack, "mining:silver", "11501").cell(),
        Some(Cell::new(26, 21))
    );
    assert!(pack
        .locations_for_item("mining:iron")
        .iter()
        .all(|location| !location.map_id.ends_with("/11502.dat")));
    assert_eq!(
        location(&pack, "mining:iron", "11501").precision,
        CoordinatePrecision::Nearby
    );
    assert_eq!(
        location(&pack, "mining:silver", "11501").precision,
        CoordinatePrecision::Nearby
    );

    assert_eq!(
        location(&pack, "mining:mythril", "15001").cell(),
        Some(Cell::new(43, 55))
    );
    assert_eq!(
        location(&pack, "mining:mithril", "15001").cell(),
        Some(Cell::new(12, 6))
    );
    assert!(pack
        .locations()
        .iter()
        .all(|location| !location.map_id.ends_with("/15006.dat")));
    assert_eq!(
        location(&pack, "mining:damascus-ore", "34001").cell(),
        Some(Cell::new(45, 25))
    );
    assert_eq!(
        location(&pack, "mining:damascus-ore", "34000").cell(),
        Some(Cell::new(9, 33))
    );
    assert_eq!(
        location(&pack, "mining:damascus-ore", "33200").cell(),
        Some(Cell::new(157, 208))
    );
    assert_eq!(
        location(&pack, "mining:damascus-ore", "46005").cell(),
        Some(Cell::new(150, 132))
    );
    for item in ["mining:damascus-ore", "mining:serhatium"] {
        for map in ["33200", "46005"] {
            let exchange = location(&pack, item, map);
            assert_eq!(exchange.precision, CoordinatePrecision::Nearby);
            assert!(exchange.note.contains("工房兑换"));
        }
    }
    assert_eq!(
        location(&pack, "mining:serhatium", "34013").cell(),
        Some(Cell::new(44, 44))
    );

    let area = location(&pack, "logging:lightwood", "100");
    assert_eq!(area.precision, CoordinatePrecision::Area);
    assert_eq!(area.cell(), None);
    assert!(!area.can_navigate());

    let nearby = pack
        .locations_for_item("hunting:pepper")
        .into_iter()
        .find(|location| location.map_id.ends_with("/43000.dat"))
        .unwrap();
    assert_eq!(nearby.precision, CoordinatePrecision::Nearby);
    assert_eq!(nearby.cell(), Some(Cell::new(461, 889)));
    assert!(!nearby.can_navigate());
    assert_eq!(
        pack.navigation_target(&nearby.id, &nearby.map_id),
        Err(cg_guide::NavigationRejection::Imprecise)
    );

    let sugar = pack.locations_for_item("hunting:sugar").remove(0);
    assert_eq!(sugar.precision, CoordinatePrecision::Area);
    assert!(sugar.note.contains("NPC"));
    assert!(!sugar.can_navigate());

    let counts = |precision| {
        pack.locations()
            .iter()
            .filter(|location| location.precision == precision)
            .count()
    };
    assert_eq!(counts(CoordinatePrecision::Exact), 85);
    assert_eq!(counts(CoordinatePrecision::Nearby), 22);
    assert_eq!(counts(CoordinatePrecision::Area), 11);
    assert_eq!(pack.locations().len(), 85 + 22 + 11);

    let catalog = MapCatalog::mainland_classic_bundled().unwrap();
    for location in pack.locations() {
        assert!(
            catalog.entry(&location.map_id).is_some(),
            "{} has no classic map entry",
            location.map_id
        );
        assert_eq!(location.origin, cg_guide::MarkerOrigin::BuiltIn);
        if location.precision == CoordinatePrecision::Area {
            assert!(location.east.is_none() && location.south.is_none());
        } else {
            assert!(location.east.is_some_and(|east| east >= 0));
            assert!(location.south.is_some_and(|south| south >= 0));
        }
    }
}
