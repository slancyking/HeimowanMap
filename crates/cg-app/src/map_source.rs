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
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> Result<LoadedMapBase, MapLoadError> {
    load_map_base_from_path(
        &game_dir.join(relative_path),
        game_dir,
        dark_mode,
        catalog_cache,
        collision_override,
    )
}

pub fn load_map_base_from_path(
    map_path: &Path,
    game_dir: &Path,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> Result<LoadedMapBase, MapLoadError> {
    let bytes = fs::read(map_path)?;
    let map = MapData::from_bytes(&bytes)?;
    Ok(build_map_base(
        game_dir,
        &map,
        dark_mode,
        catalog_cache,
        collision_override,
    ))
}

pub fn build_map_base(
    game_dir: &Path,
    map: &MapData,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> LoadedMapBase {
    let collision_mode = collision_override.unwrap_or_else(|| infer_collision_mode(map));
    let terrain = if collision_mode == CollisionMode::GraphicInfo {
        let catalog = Arc::new(catalog_cache.load_for_map(game_dir, map));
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
        let loaded = load_map_base(temp.path(), r"map\0\1.dat", false, &mut cache, None).unwrap();
        assert_eq!(loaded.terrain.width(), 1);
        assert_eq!(loaded.terrain.height(), 1);
        assert_eq!(loaded.pixels.width, 1);
        assert_eq!(loaded.pixels.height, 1);
    }

    #[test]
    fn missing_file_is_reported_without_panicking() {
        let temp = tempfile::tempdir().unwrap();
        let mut cache = GraphicCatalogCache::default();
        let error = load_map_base(temp.path(), r"map\0\404.dat", false, &mut cache, None)
            .err()
            .unwrap();
        assert!(matches!(error, MapLoadError::Io(_)));
    }
}
