use crate::{MapData, StaticMap, TerrainMap};
use cg_core::CellKind;
use std::sync::Arc;

const STATIC_WALL_INTERIOR_GROUND: u16 = 100;

/// Per-cell composition of a complete static base with native terrain that the
/// local client has actually explored.
///
/// `ground`, `objects`, `flags` and `terrain` are all produced in one pass with
/// the same exploration predicate (`native.flags[index] >> 8 != 0`). Rendering
/// and pathfinding therefore consume exactly the same cells. Native object
/// IDs are retained verbatim; the schematic renderer never requires a static
/// frame entry for them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompositeMap {
    surface: MapData,
    terrain: Arc<TerrainMap>,
    native_cells: usize,
}

impl StaticMap {
    fn matches_surface(&self, map: &MapData) -> bool {
        map.width == self.width()
            && map.height == self.height()
            && map.ground.len() == self.cell_count()
            && map.objects.len() == self.cell_count()
            && map.flags.len() == self.cell_count()
    }

    /// Returns the baseline where every cell uses static terrain and static
    /// walkability. Static walls remain visually distinct from wall interiors
    /// using the same ground-code convention as native maps.
    pub fn static_only(&self) -> CompositeMap {
        self.compose_surface(self.select_surface(None), None)
            .expect("static surface matches its source")
    }

    /// Selects the raw ground/object/flag triple for each cell without running
    /// collision classification. Native cells are those with a non-zero high
    /// flag byte; their unexplored zero-filled surface never replaces static
    /// data.
    pub fn select_surface(&self, native: Option<&MapData>) -> MapData {
        let native = native.filter(|map| self.matches_surface(map));
        let mut ground = self.ground().to_vec();
        let mut objects = self.objects().to_vec();
        let mut flags = vec![0; self.cell_count()];
        if let Some(native) = native {
            for (index, native_flag) in native.flags.iter().copied().enumerate() {
                if native_flag >> 8 != 0 {
                    ground[index] = native.ground[index];
                    objects[index] = native.objects[index];
                    flags[index] = native_flag;
                }
            }
        }
        MapData {
            width: self.width(),
            height: self.height(),
            ground,
            objects,
            flags,
        }
    }

    /// Applies native data cell by cell. The supplied terrain must have been
    /// produced from the same native map using the existing GraphicInfo or flag
    /// collision rules. A dimension mismatch falls back to the full static
    /// baseline.
    pub fn overlay_native(
        &self,
        native: &MapData,
        native_terrain: &TerrainMap,
    ) -> Option<CompositeMap> {
        if !self.matches_surface(native) {
            return None;
        }
        self.compose_surface(self.select_surface(Some(native)), Some(native_terrain))
    }

    /// Reuse the exact surface returned by `select_surface` for cache fingerprints,
    /// graphic lookup and rendering. Pass the corresponding native classification
    /// for explored cells, or `None` for a purely static surface.
    pub fn compose_surface(
        &self,
        surface: MapData,
        native_terrain: Option<&TerrainMap>,
    ) -> Option<CompositeMap> {
        if !self.matches_surface(&surface)
            || native_terrain.is_some_and(|terrain| {
                terrain.width() != self.width()
                    || terrain.height() != self.height()
                    || terrain.kinds().len() != self.cell_count()
            })
        {
            return None;
        }
        let mut kinds = Vec::with_capacity(self.cell_count());
        let mut native_cells = 0;
        for (index, flag) in surface.flags.iter().copied().enumerate() {
            if flag >> 8 != 0 {
                native_cells += 1;
                let kind = native_terrain?.kinds()[index];
                if kind != CellKind::Unexplored {
                    kinds.push(kind);
                    continue;
                }
            }
            kinds.push(self.static_kind(index));
        }
        Some(CompositeMap {
            surface,
            terrain: Arc::new(TerrainMap::from_kinds(self.width(), self.height(), kinds)),
            native_cells,
        })
    }

    pub fn compose(&self, native: Option<(&MapData, &TerrainMap)>) -> CompositeMap {
        native
            .and_then(|(map, terrain)| self.overlay_native(map, terrain))
            .unwrap_or_else(|| self.static_only())
    }

    fn static_kind(&self, index: usize) -> CellKind {
        if self.is_walkable_index(index) {
            CellKind::Walkable
        } else if self.ground()[index] == STATIC_WALL_INTERIOR_GROUND {
            CellKind::WallInterior
        } else {
            CellKind::Wall
        }
    }
}

impl CompositeMap {
    pub fn width(&self) -> i32 {
        self.surface.width
    }

    pub fn height(&self) -> i32 {
        self.surface.height
    }

    pub fn ground(&self) -> &[u16] {
        &self.surface.ground
    }

    pub fn objects(&self) -> &[u16] {
        &self.surface.objects
    }

    pub fn flags(&self) -> &[u16] {
        &self.surface.flags
    }

    pub fn terrain(&self) -> &TerrainMap {
        &self.terrain
    }

    pub fn shared_terrain(&self) -> Arc<TerrainMap> {
        Arc::clone(&self.terrain)
    }

    pub fn surface(&self) -> &MapData {
        &self.surface
    }

    pub fn explored_cells(&self) -> usize {
        self.native_cells
    }

    pub fn is_native_cell(&self, index: usize) -> bool {
        self.flags().get(index).is_some_and(|flag| flag >> 8 != 0)
    }

    pub fn is_native_at(&self, east: i32, south: i32) -> bool {
        self.surface
            .index(east, south)
            .is_some_and(|index| self.is_native_cell(index))
    }

    pub fn as_map_data(&self) -> MapData {
        self.surface.clone()
    }
}
