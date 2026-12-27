use crate::graphic_info::{normalize_map_id, GraphicCatalog, GraphicRule};
use crate::MapData;
use cg_core::{CellKind, CollisionMode};

const FLAG_TRANSITION_LOW: u16 = 0x0A;
const GROUND_VOID: u16 = 100;

const COLLISION_WALKABLE: u8 = 0;
const COLLISION_BLOCKED: u8 = 1;
const COLLISION_OVERRIDE: u8 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerrainMap {
    width: i32,
    height: i32,
    kinds: Vec<CellKind>,
}

impl TerrainMap {
    /// Construct a terrain grid from row-major kinds. Panics on invalid dimensions.
    pub fn from_kinds(width: i32, height: i32, kinds: Vec<CellKind>) -> Self {
        assert!(
            width > 0 && height > 0 && width as usize * height as usize == kinds.len(),
            "terrain dimensions must match its cell kinds"
        );
        Self {
            width,
            height,
            kinds,
        }
    }

    pub fn classify(map: &MapData, catalog: &GraphicCatalog) -> Self {
        Self::classify_with_mode(map, catalog, infer_collision_mode(map))
    }

    /// Rebuilds the client's collision pass before mapping cells to UI kinds.
    ///
    /// `0x00466720` selects between two client paths:
    ///
    /// * `CollisionMode::GraphicInfo` calls `0x00462170`, which applies
    ///   GraphicInfo rules to both ground and object layers.
    /// * `CollisionMode::Flags` reads bit 0 of the high flag byte directly.
    ///
    /// The collision query in both cases is `0x00462590`. In the GraphicInfo
    /// path, `0x004540A0` reads the 16-bit walk word and the game uses:
    ///
    /// * 0: walkable
    /// * 1: blocked
    /// * 2: a higher-priority walkable override (bridges and similar objects)
    pub fn classify_with_mode(
        map: &MapData,
        catalog: &GraphicCatalog,
        mode: CollisionMode,
    ) -> Self {
        let kinds = match mode {
            CollisionMode::GraphicInfo => classify_graphic_info(map, catalog),
            CollisionMode::Flags => classify_flag_bits(map),
        };
        Self {
            width: map.width,
            height: map.height,
            kinds,
        }
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn contains(&self, east: i32, south: i32) -> bool {
        east >= 0 && south >= 0 && east < self.width && south < self.height
    }

    pub fn kind_at(&self, east: i32, south: i32) -> CellKind {
        assert!(self.contains(east, south), "cell is outside map");
        self.kinds[east as usize + south as usize * self.width as usize]
    }

    pub fn kinds(&self) -> &[CellKind] {
        &self.kinds
    }
}

pub fn infer_collision_mode(map: &MapData) -> CollisionMode {
    if map.flags.iter().any(|flag| (flag >> 8) & 1 != 0) {
        CollisionMode::Flags
    } else {
        CollisionMode::GraphicInfo
    }
}

fn classify_graphic_info(map: &MapData, catalog: &GraphicCatalog) -> Vec<CellKind> {
    let mut collision = vec![COLLISION_WALKABLE; map.len()];

    for south in 0..map.height {
        for east in 0..map.width {
            let index = map
                .index(east, south)
                .expect("map iteration stays in bounds");
            let graphic_id = normalize_map_id(map.ground[index]);
            if graphic_id > 999 || (60..=79).contains(&graphic_id) {
                let rule = catalog.rule_or_default_for_graphic_id(map.ground[index]);
                apply_cell_rule(&mut collision[index], rule);
            } else {
                match graphic_id {
                    // These low-number IDs use the direction/passage bit
                    // in the high byte of the map flag.
                    0 | 4 | 9 => {
                        if (map.flags[index] >> 8) & 0x40 != 0 {
                            mark_blocked(&mut collision[index]);
                        }
                    }
                    2 | 5 | 6 | 10 => mark_blocked(&mut collision[index]),
                    _ => {}
                }
            }
        }
    }

    for south in 0..map.height {
        for east in 0..map.width {
            let index = map
                .index(east, south)
                .expect("map iteration stays in bounds");
            let object_id = normalize_map_id(map.objects[index]);
            if object_id > 999 || (60..=79).contains(&object_id) {
                let rule = catalog.rule_or_default_for_graphic_id(map.objects[index]);
                apply_object_rule(&mut collision, map.width, map.height, east, south, rule);
            } else {
                match object_id {
                    2 | 5 | 6 | 9 => mark_blocked(&mut collision[index]),
                    4 => collision[index] = COLLISION_OVERRIDE,
                    _ => {}
                }
            }
        }
    }

    for (index, state) in collision.iter_mut().enumerate() {
        if map.objects[index] == 0 && map.ground[index] == 0 && *state == COLLISION_WALKABLE {
            *state = COLLISION_BLOCKED;
        }
        if map.flags[index] & 0xFF == 1 {
            *state = COLLISION_BLOCKED;
        }
    }

    (0..map.len())
        .map(|index| {
            let flag = map.flags[index];
            if flag >> 8 == 0 {
                CellKind::Unexplored
            } else if flag & 0xFF == FLAG_TRANSITION_LOW {
                CellKind::Teleport
            } else if map.ground[index] == GROUND_VOID {
                CellKind::WallInterior
            } else if collision[index] == COLLISION_BLOCKED {
                CellKind::Wall
            } else {
                CellKind::Walkable
            }
        })
        .collect()
}

fn classify_flag_bits(map: &MapData) -> Vec<CellKind> {
    map.flags
        .iter()
        .copied()
        .enumerate()
        .map(|(index, flag)| {
            let high = flag >> 8;
            if high == 0 {
                CellKind::Unexplored
            } else if flag & 0xFF == FLAG_TRANSITION_LOW {
                CellKind::Teleport
            } else if high & 1 != 0 {
                blocked_kind(map, index)
            } else {
                CellKind::Walkable
            }
        })
        .collect()
}

fn blocked_kind(map: &MapData, index: usize) -> CellKind {
    if map.ground[index] == GROUND_VOID {
        CellKind::WallInterior
    } else {
        CellKind::Wall
    }
}

fn apply_cell_rule(collision: &mut u8, rule: GraphicRule) {
    match rule.walk_mod {
        0 => mark_blocked(collision),
        2 => *collision = COLLISION_OVERRIDE,
        _ => {}
    }
}

fn apply_object_rule(
    collision: &mut [u8],
    width: i32,
    height: i32,
    east: i32,
    south: i32,
    rule: GraphicRule,
) {
    let value = match rule.walk_mod {
        0 => COLLISION_BLOCKED,
        2 => COLLISION_OVERRIDE,
        _ => return,
    };
    let end_east = (east + i32::from(rule.area_east)).min(width);
    let start_south = (south - i32::from(rule.area_south) + 1).max(0);
    for object_south in start_south..=south {
        for object_east in east..end_east {
            let index = (object_east + object_south * width) as usize;
            if value == COLLISION_OVERRIDE {
                collision[index] = COLLISION_OVERRIDE;
            } else {
                mark_blocked(&mut collision[index]);
            }
        }
    }
    debug_assert!(south < height, "object scan stays inside the map");
}

fn mark_blocked(collision: &mut u8) {
    if *collision != COLLISION_OVERRIDE {
        *collision = COLLISION_BLOCKED;
    }
}
