use crate::{MapData, StaticMap, TerrainMap};
use cg_core::CellKind;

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
    width: i32,
    height: i32,
    ground: Vec<u16>,
    objects: Vec<u16>,
    flags: Vec<u16>,
    explored: Vec<bool>,
    terrain: TerrainMap,
    native_cells: usize,
}

impl StaticMap {
    /// Returns the baseline where every cell uses static terrain and static
    /// walkability. Static walls remain visually distinct from wall interiors
    /// using the same ground-code convention as native maps.
    pub fn static_only(&self) -> CompositeMap {
        let cells = self.cell_count();
        let kinds: Vec<CellKind> = (0..cells).map(|index| self.static_kind(index)).collect();
        CompositeMap {
            width: self.width(),
            height: self.height(),
            ground: self.ground().to_vec(),
            objects: self.objects().to_vec(),
            flags: vec![0; cells],
            explored: vec![false; cells],
            terrain: TerrainMap::from_kinds(self.width(), self.height(), kinds),
            native_cells: 0,
        }
    }

    /// Selects the raw ground/object/flag triple for each cell without running
    /// collision classification. Native cells are those with a non-zero high
    /// flag byte; their unexplored zero-filled surface never replaces static
    /// data.
    pub fn select_surface(&self, native: Option<&MapData>) -> MapData {
        let native = native.filter(|map| {
            map.width == self.width()
                && map.height == self.height()
                && map.ground.len() == self.cell_count()
                && map.objects.len() == self.cell_count()
                && map.flags.len() == self.cell_count()
        });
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
        if native.width != self.width()
            || native.height != self.height()
            || native.ground.len() != self.cell_count()
            || native.objects.len() != self.cell_count()
            || native.flags.len() != self.cell_count()
            || native_terrain.width() != self.width()
            || native_terrain.height() != self.height()
            || native_terrain.kinds().len() != self.cell_count()
        {
            return None;
        }
        let selected = self.select_surface(Some(native));
        let mut explored = vec![false; self.cell_count()];
        let mut kinds: Vec<CellKind> = (0..self.cell_count())
            .map(|index| self.static_kind(index))
            .collect();
        let mut native_cells = 0;
        for (index, flag) in native.flags.iter().copied().enumerate() {
            if flag >> 8 == 0 {
                continue;
            }
            explored[index] = true;
            native_cells += 1;
            let native_kind = native_terrain.kinds()[index];
            // An explored high byte should never classify as unexplored. Keep
            // the static result if a caller passes an inconsistent terrain.
            if native_kind != CellKind::Unexplored {
                kinds[index] = native_kind;
            }
        }
        Some(CompositeMap {
            width: self.width(),
            height: self.height(),
            ground: selected.ground,
            objects: selected.objects,
            flags: selected.flags,
            explored,
            terrain: TerrainMap::from_kinds(self.width(), self.height(), kinds),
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
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn ground(&self) -> &[u16] {
        &self.ground
    }

    pub fn objects(&self) -> &[u16] {
        &self.objects
    }

    pub fn flags(&self) -> &[u16] {
        &self.flags
    }

    pub fn terrain(&self) -> &TerrainMap {
        &self.terrain
    }

    pub fn explored_cells(&self) -> usize {
        self.native_cells
    }

    pub fn is_native_cell(&self, index: usize) -> bool {
        self.explored.get(index).copied().unwrap_or(false)
    }

    pub fn is_native_at(&self, east: i32, south: i32) -> bool {
        if east < 0 || south < 0 || east >= self.width || south >= self.height {
            return false;
        }
        self.is_native_cell(east as usize + south as usize * self.width as usize)
    }

    pub fn as_map_data(&self) -> MapData {
        MapData {
            width: self.width,
            height: self.height,
            ground: self.ground.clone(),
            objects: self.objects.clone(),
            flags: self.flags.clone(),
        }
    }
}
