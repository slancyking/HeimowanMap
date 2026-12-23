use cg_adapter_api::ResourceProfile;
use cg_core::{Cell, CollisionMode};
use cg_map::{
    find_stairs, find_teleports, infer_collision_mode, GraphicCatalog, GraphicCatalogCache,
    MapColors, MapData, MapError, MapPixels, MarkerKind, TeleportGroup, TerrainMap,
};
use std::fs;
use std::path::Path;
use std::sync::Arc;
use thiserror::Error;

#[derive(Clone)]
pub struct LoadedMapBase {
    pub pixels: Arc<MapPixels>,
    pub terrain: Arc<TerrainMap>,
    pub stairs: Vec<(Cell, MarkerKind)>,
    pub teleports: Vec<TeleportGroup>,
}

#[derive(Debug, Error)]
pub enum MapLoadError {
    #[error("unable to read map file: {0}")]
    Io(#[from] std::io::Error),
    #[error(transparent)]
    Map(#[from] MapError),
}

pub fn map_colors(dark_mode: bool) -> MapColors {
    if dark_mode {
        MapColors::default()
    } else {
        MapColors {
            walkable: [218, 226, 232, 255],
            wall: [91, 110, 127, 255],
            wall_interior: [32, 41, 54, 255],
            unexplored: [127, 141, 153, 255],
            teleport: [190, 88, 186, 255],
        }
    }
}

pub fn load_map_base(
    game_dir: &Path,
    relative_path: &str,
    resources: Option<&ResourceProfile>,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> Result<LoadedMapBase, MapLoadError> {
    load_map_base_from_path(
        &game_dir.join(relative_path),
        game_dir,
        resources,
        dark_mode,
        catalog_cache,
        collision_override,
    )
}

pub fn load_map_base_from_path(
    map_path: &Path,
    game_dir: &Path,
    resources: Option<&ResourceProfile>,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> Result<LoadedMapBase, MapLoadError> {
    let bytes = fs::read(map_path)?;
    let map = MapData::from_bytes(&bytes)?;
    Ok(build_map_base(
        game_dir,
        &map,
        resources,
        dark_mode,
        catalog_cache,
        collision_override,
    ))
}

pub fn build_map_base(
    game_dir: &Path,
    map: &MapData,
    resources: Option<&ResourceProfile>,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> LoadedMapBase {
    let collision_mode = collision_override.unwrap_or_else(|| infer_collision_mode(map));
    let terrain = if collision_mode == CollisionMode::GraphicInfo {
        let catalog = Arc::new(if let Some(resources) = resources {
            catalog_cache.load_for_map(game_dir, map, resources)
        } else {
            GraphicCatalog::new()
        });
        TerrainMap::classify_with_mode(map, catalog.as_ref(), collision_mode)
    } else {
        TerrainMap::classify_with_mode(map, &GraphicCatalog::new(), collision_mode)
    };
    let pixels = MapPixels::from_kinds(
        map.width as usize,
        map.height as usize,
        terrain.kinds(),
        map_colors(dark_mode),
    );
    LoadedMapBase {
        pixels: Arc::new(pixels),
        teleports: find_teleports(&terrain),
        terrain: Arc::new(terrain),
        stairs: find_stairs(map),
    }
}

/// Uses the imported map as the complete visual baseline, then replaces cells
/// that the running client has actually explored with real-time local data.
///
/// A zero high-byte flag means the local map has no explored data for that
/// cell yet, so it must not erase the imported terrain. Once the local client
/// learns a cell, its ground, object and flag values replace the imported cell
/// together; newly explored cells therefore keep overriding the baseline as
/// the player moves.
pub fn merge_live_updates_into_imported(local: &MapData, imported: &MapData) -> Option<MapData> {
    if local.width != imported.width || local.height != imported.height {
        return None;
    }
    let mut merged = imported.clone();
    for (index, local_flag) in local.flags.iter().copied().enumerate() {
        if local_flag >> 8 != 0 {
            merged.ground[index] = local.ground[index];
            merged.objects[index] = local.objects[index];
            merged.flags[index] = local_flag;
        }
    }
    Some(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_test_map(path: &std::path::Path) {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MAP");
        bytes.extend_from_slice(&[0_u8; 9]);
        bytes.extend_from_slice(&1_i32.to_le_bytes());
        bytes.extend_from_slice(&1_i32.to_le_bytes());
        bytes.extend_from_slice(&[0_u8; 6]);
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn map_source_needs_no_process_and_produces_the_shared_base() {
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("map/0")).unwrap();
        write_test_map(&temp.path().join("map/0/1.dat"));
        let mut cache = GraphicCatalogCache::default();
        let loaded =
            load_map_base(temp.path(), r"map\0\1.dat", None, false, &mut cache, None).unwrap();
        assert_eq!(loaded.terrain.width(), 1);
        assert_eq!(loaded.terrain.height(), 1);
        assert_eq!(loaded.pixels.width, 1);
        assert_eq!(loaded.pixels.height, 1);
    }

    #[test]
    fn missing_file_is_reported_without_panicking() {
        let temp = tempfile::tempdir().unwrap();
        let mut cache = GraphicCatalogCache::default();
        let error = load_map_base(temp.path(), r"map\0\404.dat", None, false, &mut cache, None)
            .err()
            .unwrap();
        assert!(matches!(error, MapLoadError::Io(_)));
    }

    #[test]
    fn imported_map_is_the_full_baseline_when_local_has_not_explored_cells() {
        let local = MapData {
            width: 5,
            height: 1,
            ground: vec![0, 0, 0, 0, 0],
            objects: vec![0, 0, 0, 0, 0],
            flags: vec![0, 0, 0, 0, 0],
        };
        let imported = MapData {
            width: 5,
            height: 1,
            ground: vec![1, 2, 100, 4, 5],
            objects: vec![0, 3, 0, 0, 7],
            flags: vec![0xC000, 0xC00A, 0xC100, 0, 0x8000],
        };

        let merged = merge_live_updates_into_imported(&local, &imported).unwrap();

        assert_eq!(merged, imported);
    }

    #[test]
    fn locally_explored_cells_replace_all_three_layers_from_the_imported_baseline() {
        let local = MapData {
            width: 5,
            height: 1,
            ground: vec![9, 3, 8, 2, 7],
            objects: vec![9, 7, 8, 0, 7],
            flags: vec![0xC000, 0xC00A, 0, 0, 0],
        };
        let imported = MapData {
            width: 5,
            height: 1,
            ground: vec![1, 1, 1, 1, 1],
            objects: vec![0, 0, 0, 5, 0],
            flags: vec![0xC000, 0xC000, 0, 0xC000, 0xC100],
        };

        let merged = merge_live_updates_into_imported(&local, &imported).unwrap();

        // Cells 0 and 1 are explored locally, so their full terrain profiles
        // replace the imported cells. Cell 0 has the same state flag as the
        // import but different ground/object data; cell 1 also changes state.
        assert_eq!(merged.flags, vec![0xC000, 0xC00A, 0, 0xC000, 0xC100]);
        assert_eq!(merged.ground, vec![9, 3, 1, 1, 1]);
        assert_eq!(merged.objects, vec![9, 7, 0, 5, 0]);
    }

    #[test]
    fn imported_exploration_requires_matching_dimensions() {
        let local = MapData {
            width: 1,
            height: 1,
            ground: vec![1],
            objects: vec![0],
            flags: vec![0],
        };
        let imported = MapData {
            width: 2,
            height: 1,
            ground: vec![1, 1],
            objects: vec![0, 0],
            flags: vec![0xC000, 0xC000],
        };

        assert!(merge_live_updates_into_imported(&local, &imported).is_none());
    }
}
