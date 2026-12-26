use crate::{MapData, TerrainMap};
use cg_core::{Cell, CellKind};
use std::collections::BTreeSet;

const FLAG_STAIR: u16 = 0xC003;
const OBJECT_TELEPORT_STONE: u16 = 0x2E1B;
const TELEPORT_STONE_PATTERN: [[u16; 7]; 7] = [
    [0x04D1, 0x04D2, 0x04D3, 0x04D4, 0x04D5, 0x04D6, 0x04D7],
    [0x04D8, 0x04D9, 0x04DA, 0x04DB, 0x04DC, 0x04DD, 0x04DE],
    [0x04DF, 0x04E0, 0x04E1, 0x04E2, 0x04E3, 0x04E4, 0x04E5],
    [0x04E6, 0x04E7, 0x04E8, 0x04E9, 0x04EA, 0x04EB, 0x04EC],
    [0x04ED, 0x04EE, 0x04EF, 0x04F0, 0x04F1, 0x04F2, 0x04F3],
    [0x04F4, 0x04F5, 0x04F6, 0x04F7, 0x04F8, 0x04F9, 0x04FA],
    [0x04FB, 0x04FC, 0x04FD, 0x04FE, 0x04FF, 0x0500, 0x0501],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkerKind {
    StairUp,
    StairDown,
    StairJump,
    StairUnknown,
    CaveEntrance,
    TeleportStone,
    Teleport,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TeleportGroup {
    pub anchor: Cell,
    pub cells: Vec<Cell>,
    pub center: [f32; 2],
    /// Optional destination label supplied by a client-specific static map
    /// relation. Terrain detection itself stays client-neutral and leaves this
    /// empty until the application enriches the group.
    pub name: Option<String>,
    /// Optional numeric destination-map IDs from the same static relation.
    pub destination_maps: Vec<i32>,
}

pub fn find_stairs(map: &MapData) -> Vec<(Cell, MarkerKind)> {
    let mut result = Vec::new();
    for south in 0..map.height {
        for east in 0..map.width {
            let index = map.index(east, south).expect("map scan stays in bounds");
            if is_teleport_stone_center(map, east, south) {
                result.push((Cell::new(east, south), MarkerKind::TeleportStone));
                continue;
            }
            if map.flags[index] != FLAG_STAIR {
                continue;
            }
            let object = map.objects[index];
            result.push((
                Cell::new(east, south),
                if matches!(
                    object,
                    12000
                        | 12001
                        | 13268
                        | 13270
                        | 13272
                        | 13274
                        | 13996
                        | 13998
                        | 15561
                        | 15887
                        | 15889
                        | 15891
                        | 16610
                        | 16611
                        | 16626
                        | 16627
                        | 16628
                        | 16629
                ) || ((17952..=17998).contains(&object) && object.is_multiple_of(2))
                {
                    MarkerKind::StairUp
                } else if matches!(
                    object,
                    12002
                        | 12003
                        | 13269
                        | 13271
                        | 13273
                        | 13275
                        | 13997
                        | 13999
                        | 15562
                        | 15888
                        | 15890
                        | 15892
                        | 16612
                        | 16613
                        | 16614
                        | 16615
                ) || ((17953..=17999).contains(&object) && !object.is_multiple_of(2))
                {
                    MarkerKind::StairDown
                } else if matches!(object, 0 | 14676) {
                    MarkerKind::StairJump
                } else {
                    MarkerKind::StairUnknown
                },
            ));
        }
    }
    result
}

fn is_teleport_stone_center(map: &MapData, east: i32, south: i32) -> bool {
    if east < 3 || south < 3 || east + 3 >= map.width || south + 3 >= map.height {
        return false;
    }
    if map.object_at(east, south) != OBJECT_TELEPORT_STONE {
        return false;
    }
    for (row, values) in TELEPORT_STONE_PATTERN.iter().enumerate() {
        for (column, expected) in values.iter().enumerate() {
            let x = east + i32::try_from(column).expect("pattern column") - 3;
            let y = south + i32::try_from(row).expect("pattern row") - 3;
            if map.ground_at(x, y) != *expected {
                return false;
            }
        }
    }
    true
}

pub fn find_teleports(terrain: &TerrainMap) -> Vec<TeleportGroup> {
    let mut remaining = BTreeSet::new();
    for south in 0..terrain.height() {
        for east in 0..terrain.width() {
            if terrain.kind_at(east, south) == CellKind::Teleport {
                remaining.insert(Cell::new(east, south));
            }
        }
    }

    let mut result = Vec::new();
    while let Some(start) = remaining.pop_first() {
        let mut stack = vec![start];
        let mut cells = Vec::new();
        while let Some(cell) = stack.pop() {
            cells.push(cell);
            for south_offset in -1..=1 {
                for east_offset in -1..=1 {
                    if east_offset == 0 && south_offset == 0 {
                        continue;
                    }
                    let neighbor = Cell::new(cell.east + east_offset, cell.south + south_offset);
                    if remaining.remove(&neighbor) {
                        stack.push(neighbor);
                    }
                }
            }
        }
        cells.sort_by_key(|cell| (cell.south, cell.east));
        let center_east =
            cells.iter().map(|cell| cell.east as f64 + 0.5).sum::<f64>() / cells.len() as f64;
        let center_south = cells
            .iter()
            .map(|cell| cell.south as f64 + 0.5)
            .sum::<f64>()
            / cells.len() as f64;
        let anchor = cells
            .iter()
            .copied()
            .min_by(|left, right| {
                let distance = |cell: &Cell| {
                    let east = cell.east as f64 + 0.5 - center_east;
                    let south = cell.south as f64 + 0.5 - center_south;
                    east * east + south * south
                };
                distance(left)
                    .total_cmp(&distance(right))
                    .then_with(|| left.south.cmp(&right.south))
                    .then_with(|| left.east.cmp(&right.east))
            })
            .expect("a teleport group always has at least one cell");
        result.push(TeleportGroup {
            anchor,
            cells,
            center: [center_east as f32, center_south as f32],
            name: None,
            destination_maps: Vec::new(),
        });
    }
    result.sort_by_key(|group| (group.anchor.south, group.anchor.east));
    result
}
