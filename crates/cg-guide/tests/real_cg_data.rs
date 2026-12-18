use cg_guide::{GatheringPack, MapCatalog};
use cg_map::MapData;
use std::path::Path;

#[test]
fn bundled_names_and_coordinates_match_the_configured_game_installation() {
    let Ok(root) = std::env::var("CGSTAIRFINDER_CGDIR") else {
        return;
    };
    let root = Path::new(&root);
    let catalog = MapCatalog::bundled().unwrap();
    for entry in catalog.entries() {
        let relative = entry
            .binding_for_profile(catalog.profile())
            .expect("every bundled map has a BlueCG binding");
        assert!(
            root.join(relative).is_file(),
            "{} is missing at {}",
            entry.name,
            root.join(relative).display()
        );
    }

    let pack = GatheringPack::bundled().unwrap();
    for location in pack.locations() {
        assert!(
            pack.item(&location.item_id).is_some(),
            "{} references an unknown item",
            location.id
        );
        if location.map_id.starts_with("reference:") {
            assert!(location.cell().is_none());
            continue;
        }
        let entry = catalog
            .entry(&location.map_id)
            .unwrap_or_else(|| panic!("{} references an unknown map", location.id));
        let Some(cell) = location.cell() else {
            continue;
        };
        let relative = entry.binding_for_profile(catalog.profile()).unwrap();
        let map = MapData::load(root.join(relative)).unwrap();
        assert!(
            cell.east < map.width && cell.south < map.height,
            "{} is outside {} ({}x{})",
            location.id,
            entry.name,
            map.width,
            map.height
        );
    }
}
