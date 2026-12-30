use cg_adapter_api::ResourceProfile;
use cg_core::{Cell, CollisionMode};
use cg_map::{
    find_stairs, find_teleports, infer_collision_mode, CompositeMap, GraphicCatalog,
    GraphicCatalogCache, MapColors, MapData, MapError, MapPixels, MarkerKind, StaticMap,
    StaticMapKey, TeleportGroup, TerrainMap,
};
use cg_route::WorldMapGraph;
use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStamp {
    pub length: u64,
    pub modified: Option<SystemTime>,
}

pub fn file_stamp(path: &Path) -> Option<FileStamp> {
    let metadata = fs::metadata(path).ok()?;
    Some(FileStamp {
        length: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

/// Cache identity for a native explored overlay. The path, byte length and
/// modification time are all part of the key, as are the static map variant,
/// collision mode and optional imported-map file stamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayCacheKey {
    pub map_path: PathBuf,
    pub local_stamp: Option<FileStamp>,
    pub imported_stamp: Option<FileStamp>,
    pub static_key: StaticMapKey,
    pub collision_mode: CollisionMode,
}

impl OverlayCacheKey {
    pub fn new(
        map_path: &Path,
        local_stamp: Option<FileStamp>,
        imported_stamp: Option<FileStamp>,
        static_map: &StaticMap,
        collision_mode: CollisionMode,
    ) -> Self {
        Self {
            map_path: normalize_cache_path(map_path),
            local_stamp,
            imported_stamp,
            static_key: StaticMapKey::new(static_map.id(), static_map.line()),
            collision_mode,
        }
    }
}

#[derive(Clone)]
pub struct CachedOverlay {
    pub composite: Arc<CompositeMap>,
    pub catalog: Option<Arc<GraphicCatalog>>,
}

struct OverlayCacheEntry {
    key: OverlayCacheKey,
    value: CachedOverlay,
}

/// Small per-process cache. Updating one `.dat` replaces only that path's
/// entry; sibling maps remain reusable. Capacity is intentionally bounded so
/// switching between several large maps cannot retain the whole corpus.
pub struct OverlayCache {
    capacity: usize,
    order: VecDeque<PathBuf>,
    entries: HashMap<PathBuf, OverlayCacheEntry>,
}

impl Default for OverlayCache {
    fn default() -> Self {
        Self::new(2)
    }
}

impl OverlayCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&mut self, key: &OverlayCacheKey) -> Option<CachedOverlay> {
        let entry = self.entries.get(&key.map_path)?;
        if entry.key != *key {
            return None;
        }
        let value = entry.value.clone();
        self.touch(&key.map_path);
        Some(value)
    }

    pub fn insert(
        &mut self,
        key: OverlayCacheKey,
        composite: Arc<CompositeMap>,
        catalog: Option<Arc<GraphicCatalog>>,
    ) {
        let path = key.map_path.clone();
        self.entries.insert(
            path.clone(),
            OverlayCacheEntry {
                key,
                value: CachedOverlay { composite, catalog },
            },
        );
        if let Some(index) = self.order.iter().position(|item| *item == path) {
            self.order.remove(index);
        }
        self.order.push_back(path);
        while self.order.len() > self.capacity {
            if let Some(evicted) = self.order.pop_front() {
                self.entries.remove(&evicted);
            }
        }
    }

    fn touch(&mut self, path: &Path) {
        if let Some(index) = self.order.iter().position(|item| item == path) {
            self.order.remove(index);
            self.order.push_back(path.to_path_buf());
        }
    }
}

fn normalize_cache_path(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_ascii_lowercase())
    } else {
        path.to_path_buf()
    }
}

pub fn map_colors(dark_mode: bool) -> MapColors {
    let theme = cg_ui::theme::Theme::for_dark_mode(dark_mode);
    MapColors {
        walkable: theme.walkable.to_array(),
        wall: theme.wall.to_array(),
        wall_interior: theme.wall_interior.to_array(),
        unexplored: theme.unexplored.to_array(),
        teleport: theme.teleport.to_array(),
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
    let (terrain, _) =
        classify_native_map(game_dir, map, resources, catalog_cache, collision_override);
    base_from_terrain(map, terrain, dark_mode)
}

pub fn classify_native_map(
    game_dir: &Path,
    map: &MapData,
    resources: Option<&ResourceProfile>,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> (TerrainMap, Option<Arc<GraphicCatalog>>) {
    classify_with_surface(
        game_dir,
        map,
        map,
        resources,
        catalog_cache,
        collision_override,
    )
}

fn classify_with_surface(
    game_dir: &Path,
    map: &MapData,
    surface: &MapData,
    resources: Option<&ResourceProfile>,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> (TerrainMap, Option<Arc<GraphicCatalog>>) {
    let collision_mode = collision_override.unwrap_or_else(|| infer_collision_mode(map));
    if collision_mode == CollisionMode::GraphicInfo {
        let catalog = Arc::new(if let Some(resources) = resources {
            catalog_cache.load_for_map(game_dir, surface, resources)
        } else {
            GraphicCatalog::new()
        });
        (
            TerrainMap::classify_with_mode(map, catalog.as_ref(), collision_mode),
            Some(catalog),
        )
    } else {
        (
            TerrainMap::classify_with_mode(map, &GraphicCatalog::new(), collision_mode),
            None,
        )
    }
}

fn base_from_terrain(map: &MapData, terrain: TerrainMap, dark_mode: bool) -> LoadedMapBase {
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

/// Chooses the surface that can carry native exploration. An imported map, when
/// present, forms the exploration baseline and live local cells replace its
/// explored cells. Without a usable imported map, the local map itself is the
/// candidate. Dimensions must match the static document; otherwise no native
/// cell is allowed to touch the static base.
pub fn select_static_overlay_source<'a>(
    static_map: &StaticMap,
    local: Option<&'a MapData>,
    imported: Option<&'a MapData>,
) -> Option<Cow<'a, MapData>> {
    let matches = |map: &&MapData| {
        map.width == static_map.width()
            && map.height == static_map.height()
            && map.ground.len() == static_map.cell_count()
            && map.objects.len() == static_map.cell_count()
            && map.flags.len() == static_map.cell_count()
    };
    let imported = imported.filter(matches);
    let local = local.filter(matches);
    match (local, imported) {
        (Some(local), Some(imported)) => {
            merge_live_updates_into_imported(local, imported).map(Cow::Owned)
        }
        (None, Some(map)) | (Some(map), None) => Some(Cow::Borrowed(map)),
        (None, None) => None,
    }
}

/// Loads a static BlueCG map, overlays only locally explored native cells and
/// returns the same renderable terrain shape used by the live controller.
#[allow(clippy::too_many_arguments)]
pub fn build_static_map_base(
    static_map: &StaticMap,
    local: Option<&MapData>,
    imported: Option<&MapData>,
    game_dir: &Path,
    resources: Option<&ResourceProfile>,
    dark_mode: bool,
    catalog_cache: &mut GraphicCatalogCache,
    collision_override: Option<CollisionMode>,
) -> LoadedMapBase {
    let native = select_static_overlay_source(static_map, local, imported);
    let composite = match native.as_deref() {
        Some(native) => {
            let surface = static_map.select_surface(Some(native));
            let (terrain, _) = classify_with_surface(
                game_dir,
                native,
                &surface,
                resources,
                catalog_cache,
                collision_override,
            );
            static_map
                .compose_surface(surface, Some(&terrain))
                .unwrap_or_else(|| static_map.static_only())
        }
        None => static_map.static_only(),
    };
    build_static_composite_base(static_map, &composite, dark_mode)
}

pub fn build_static_composite_base(
    static_map: &StaticMap,
    composite: &CompositeMap,
    dark_mode: bool,
) -> LoadedMapBase {
    let terrain = composite.shared_terrain();
    let pixels = MapPixels::from_kinds(
        terrain.width() as usize,
        terrain.height() as usize,
        terrain.kinds(),
        map_colors(dark_mode),
    );
    let mut teleports = find_teleports(&terrain);
    enrich_teleports_for_map(static_map.id(), Some(static_map), &mut teleports);
    LoadedMapBase {
        pixels: Arc::new(pixels),
        terrain,
        stairs: find_stairs(composite.surface()),
        teleports,
    }
}

/// Adds static gate hints, including corridor-only relation entries, without
/// dropping runtime teleport cells discovered in the local explored flags.
pub fn enrich_teleports_for_map(
    map_id: i32,
    static_map: Option<&StaticMap>,
    teleports: &mut Vec<TeleportGroup>,
) {
    let graph = WorldMapGraph::bundled();
    let covered: HashSet<Cell> = teleports
        .iter()
        .flat_map(|group| group.cells.iter().copied())
        .collect();
    let mut supplemental = BTreeSet::new();
    for edge in graph.outgoing(map_id) {
        if !covered.contains(&edge.cell) {
            supplemental.insert(edge.cell);
        }
    }
    if let Some(static_map) = static_map {
        for gate in static_map.gates() {
            if !covered.contains(&gate.cell) {
                supplemental.insert(gate.cell);
            }
        }
    }
    teleports.extend(supplemental.into_iter().map(|cell| TeleportGroup {
        anchor: cell,
        cells: vec![cell],
        center: [cell.east as f32, cell.south as f32],
        name: None,
        destination_maps: Vec::new(),
    }));
    graph.name_teleports(map_id, teleports);
    if let Some(static_map) = static_map {
        for gate in static_map.gates() {
            let Some(group) = teleports
                .iter_mut()
                .find(|group| group.cells.contains(&gate.cell))
            else {
                continue;
            };
            if gate.destination_map != map_id
                && !group.destination_maps.contains(&gate.destination_map)
            {
                group.destination_maps.push(gate.destination_map);
                group.destination_maps.sort_unstable();
            }
            if group.name.is_none() && gate.destination_map != map_id {
                group.name = graph
                    .node(gate.destination_map)
                    .map(|node| node.name.clone());
            }
        }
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

    #[test]
    fn static_overlay_borrows_single_sources_and_shares_the_selected_layers() {
        let base = StaticMap::from_layers(
            999_999,
            0,
            cg_map::StaticMapKind::Travel,
            "fixture".to_owned(),
            false,
            3,
            1,
            vec![10, 11, 12],
            vec![0; 3],
            vec![0b101],
            None,
            Vec::new(),
        )
        .unwrap();
        let local = MapData {
            width: 3,
            height: 1,
            ground: vec![1, 0, 0],
            objects: vec![0; 3],
            flags: vec![0xc100, 0, 0],
        };
        let imported = MapData {
            width: 3,
            height: 1,
            ground: vec![2, 3, 0],
            objects: vec![0, 12000, 0],
            flags: vec![0xc000, 0xc003, 0],
        };
        assert!(select_static_overlay_source(&base, None, None).is_none());
        for (live, shared, expected) in [
            (Some(&local), None, &local),
            (None, Some(&imported), &imported),
        ] {
            let source = select_static_overlay_source(&base, live, shared).unwrap();
            assert!(std::ptr::eq(source.as_ref(), expected));
        }
        let merged = select_static_overlay_source(&base, Some(&local), Some(&imported)).unwrap();
        let terrain =
            TerrainMap::classify_with_mode(&merged, &GraphicCatalog::new(), CollisionMode::Flags);
        let surface = base.select_surface(Some(&merged));
        let pointers = (
            surface.ground.as_ptr(),
            surface.objects.as_ptr(),
            surface.flags.as_ptr(),
        );
        let composite = base.compose_surface(surface, Some(&terrain)).unwrap();
        assert_eq!(
            pointers,
            (
                composite.ground().as_ptr(),
                composite.objects().as_ptr(),
                composite.flags().as_ptr()
            )
        );
        assert_eq!(composite.ground(), &[1, 3, 12]);
        assert_eq!(composite.flags(), &[0xc100, 0xc003, 0]);
        assert_eq!(composite.explored_cells(), 2);
        let loaded = build_static_composite_base(&base, &composite, false);
        assert!(std::ptr::eq(loaded.terrain.as_ref(), composite.terrain()));
        assert_eq!(loaded.stairs, vec![(Cell::new(1, 0), MarkerKind::StairUp)]);
        use cg_core::CellKind::{Walkable, Wall};
        assert_eq!(loaded.terrain.kinds(), &[Wall, Walkable, Walkable]);
        assert_eq!(
            base.static_only().terrain().kinds(),
            &[Walkable, Wall, Walkable]
        );
    }

    #[test]
    fn overlay_cache_invalidates_on_path_size_or_modified_time_changes() {
        let static_map = StaticMap::from_layers(
            2100,
            0,
            cg_map::StaticMapKind::Travel,
            "fixture".to_owned(),
            false,
            1,
            1,
            vec![1],
            vec![0],
            vec![1],
            None,
            Vec::new(),
        )
        .unwrap();
        let path = PathBuf::from(r"C:\game\map\0\2100.dat");
        let original_stamp = FileStamp {
            length: 26,
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(10)),
        };
        let original_key = OverlayCacheKey::new(
            &path,
            Some(original_stamp),
            None,
            &static_map,
            CollisionMode::Flags,
        );
        let original = Arc::new(static_map.static_only());
        let mut cache = OverlayCache::new(2);
        cache.insert(original_key.clone(), Arc::clone(&original), None);
        assert!(Arc::ptr_eq(
            &cache.get(&original_key).unwrap().composite,
            &original
        ));

        let changed_mtime = OverlayCacheKey::new(
            &path,
            Some(FileStamp {
                length: 26,
                modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(11)),
            }),
            None,
            &static_map,
            CollisionMode::Flags,
        );
        assert!(cache.get(&changed_mtime).is_none());
        let changed_size = OverlayCacheKey::new(
            &path,
            Some(FileStamp {
                length: 28,
                modified: original_stamp.modified,
            }),
            None,
            &static_map,
            CollisionMode::Flags,
        );
        assert!(cache.get(&changed_size).is_none());
        let changed_path = OverlayCacheKey::new(
            Path::new(r"C:\game\map\0\2101.dat"),
            Some(original_stamp),
            None,
            &static_map,
            CollisionMode::Flags,
        );
        assert!(cache.get(&changed_path).is_none());

        // Replacing the same path removes only its old fingerprint.
        let refreshed = Arc::new(static_map.static_only());
        cache.insert(changed_size.clone(), Arc::clone(&refreshed), None);
        assert!(cache.get(&changed_size).is_some());
        assert!(cache.get(&original_key).is_none());
        assert_eq!(cache.len(), 1);
    }
}
