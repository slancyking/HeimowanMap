//! Local, transient evidence. Never derive samples from imported or composite maps.
use cg_core::{Cell, CellKind, ClientKind, CollisionMode};
use cg_map::{find_stairs, infer_collision_mode, GraphicCatalog, MapData, MarkerKind, TerrainMap};
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct MazeSample {
    pub profile: ClientKind,
    pub map: String,
    pub mode: String,
    pub width: i32,
    pub height: i32,
    pub cells: String,
    // Excluded special tiles are still locally explored and must never be repainted.
    #[serde(skip)]
    pub explored: Vec<bool>,
}

// Only remember stable failures for a paused session. File changes always
// bypass this gate, as do new maps and independent reads on a live connection.
#[derive(Clone, Copy)]
pub(crate) enum SampleWait {
    File,
    Collision(Option<CollisionMode>),
    Player(Cell, Option<CollisionMode>),
}

impl SampleWait {
    pub fn after_failure(
        native: &MapData,
        player: Cell,
        mode: Option<CollisionMode>,
        catalog: Option<&GraphicCatalog>,
    ) -> Self {
        if oversized(native) {
            Self::File
        } else if catalog.is_none()
            && mode.unwrap_or_else(|| infer_collision_mode(native)) == CollisionMode::GraphicInfo
        {
            // An imported flag map may have selected a different rendering mode.
            Self::Collision(mode)
        } else {
            Self::Player(player, mode)
        }
    }

    pub fn unchanged(self, player: Option<Cell>, mode: Option<CollisionMode>) -> bool {
        match self {
            Self::File => true,
            Self::Collision(previous) => previous == mode,
            Self::Player(previous, collision) => Some(previous) == player && collision == mode,
        }
    }
}

fn oversized(native: &MapData) -> bool {
    native.width > 512 || native.height > 512
}

pub(crate) fn exit_kind(tile: u8) -> Option<MarkerKind> {
    match tile {
        b'U' => Some(MarkerKind::StairUp),
        b'D' => Some(MarkerKind::StairDown),
        b'J' => Some(MarkerKind::StairJump),
        _ => None,
    }
}

// A nested runtime path is only a candidate. It may also be a permanent special map.
pub(crate) fn candidate_key(path: &str) -> Option<String> {
    let path = path.replace('\\', "/").to_ascii_lowercase();
    let mut parts = path.strip_prefix("map/")?.strip_suffix(".dat")?.split('/');
    let mut number = || {
        let value = parts.next()?;
        value
            .bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| value.parse::<i32>().ok())
            .flatten()
    };
    let (floor, sub, id) = (number()?, number()?, number()?);
    (floor > 0 && id > 0 && parts.next().is_none()).then(|| format!("{floor}/{sub}/{id}"))
}

// A BlueCG 2x3 blocking graphic extends east and north from its anchor.
// A road beside an unseen anchor can become a wall on the next read. Defer
// just that tentative road on the wire, without changing local exploration.
fn unseen_anchor(map: &MapData, i: usize) -> bool {
    let w = map.width as usize;
    let x = i % w;
    let y = i / w;
    (y..(y + 3).min(map.height as usize)).any(|row| {
        let p = row * w + x;
        map.flags[p] >> 8 == 0 || (x > 0 && map.flags[p - 1] >> 8 == 0)
    })
}

impl MazeSample {
    pub(crate) fn capture(
        client: ClientKind,
        path: &str,
        native: &MapData,
        player: Cell,
        mode: Option<CollisionMode>,
        catalog: Option<&GraphicCatalog>,
    ) -> Option<Self> {
        let map = candidate_key(path)?;
        let player_index = Self::player_index(native, player)?;
        let mode = mode.unwrap_or_else(|| infer_collision_mode(native));
        let empty = GraphicCatalog::new();
        let graphics = match mode {
            CollisionMode::GraphicInfo => catalog?,
            CollisionMode::Flags => &empty,
        };
        let terrain = TerrainMap::classify_with_mode(native, graphics, mode);
        Self::encode(
            client,
            map,
            native,
            player_index,
            mode,
            &terrain,
            &find_stairs(native),
        )
    }

    /// Both results must come from this exact native read and collision mode.
    /// Imported and shared surfaces must always use the separate capture path.
    pub(crate) fn capture_classified(
        client: ClientKind,
        path: &str,
        native: &MapData,
        player: Cell,
        mode: CollisionMode,
        terrain: &TerrainMap,
        stairs: &[(Cell, MarkerKind)],
    ) -> Option<Self> {
        let map = candidate_key(path)?;
        let player_index = Self::player_index(native, player)?;
        if terrain.width() != native.width || terrain.height() != native.height {
            return None;
        }
        Self::encode(client, map, native, player_index, mode, terrain, stairs)
    }

    fn player_index(native: &MapData, player: Cell) -> Option<usize> {
        let index = native.index(player.east, player.south)?;
        (!oversized(native) && native.flags[index] >> 8 != 0).then_some(index)
    }

    fn encode(
        client: ClientKind,
        map: String,
        native: &MapData,
        player_index: usize,
        mode: CollisionMode,
        terrain: &TerrainMap,
        stairs: &[(Cell, MarkerKind)],
    ) -> Option<Self> {
        let mut cells: Vec<u8> = terrain
            .kinds()
            .iter()
            .map(|kind| match kind {
                CellKind::Unexplored | CellKind::Teleport => b'?',
                CellKind::Walkable => b'.',
                CellKind::Wall | CellKind::WallInterior => b'#',
            })
            .collect();
        for &(cell, kind) in stairs {
            let index = native.index(cell.east, cell.south)?;
            cells[index] = match kind {
                MarkerKind::StairUp => b'U',
                MarkerKind::StairDown => b'D',
                MarkerKind::StairJump => b'J',
                _ => b'?',
            };
        }
        if cells[player_index] != b'.' && exit_kind(cells[player_index]).is_none() {
            return None;
        }
        // Validate the player and special tiles before deferring any terrain.
        let defer_edges = client == ClientKind::BlueCg && mode == CollisionMode::GraphicInfo;
        let mut explored = Vec::with_capacity(cells.len());
        for (i, tile) in cells.iter_mut().enumerate() {
            let known = native.flags[i] >> 8 != 0;
            explored.push(known);
            if !known || (defer_edges && *tile == b'.' && unseen_anchor(native, i)) {
                *tile = b'?';
            }
        }
        Some(Self {
            profile: client,
            map,
            width: native.width,
            height: native.height,
            mode: match mode {
                CollisionMode::Flags => "flags",
                CollisionMode::GraphicInfo => "graphic_info",
            }
            .into(),
            explored,
            cells: String::from_utf8(cells).expect("ASCII terrain"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graphic_info_defers_roads_until_their_possible_obstacle_anchors_are_visible() {
        let mut catalog = GraphicCatalog::new();
        catalog.insert_legacy(12220, 0, 2, 3);
        let mut map = MapData {
            width: 5,
            height: 4,
            ground: vec![1; 20],
            objects: vec![0; 20],
            flags: vec![0xc000; 20],
        };
        let capture = |map: &MapData, mode| {
            MazeSample::capture(
                ClientKind::BlueCg,
                "map/1/5/2857.dat",
                map,
                Cell::new(3, 1),
                Some(mode),
                Some(&catalog),
            )
            .unwrap()
        };
        // West column unseen. The object at (1,2) blocks both columns up to row 0.
        for i in [1, 6, 11] {
            map.flags[i] = 0;
        }
        let before = capture(&map, CollisionMode::GraphicInfo);
        let flags = capture(&map, CollisionMode::Flags);
        for i in [2, 7, 12] {
            assert!(before.explored[i]);
            assert_eq!(before.cells.as_bytes()[i], b'?');
            assert_eq!(flags.cells.as_bytes()[i], b'.');
        }
        assert_eq!(before.cells.as_bytes()[3], b'.');
        for i in [1, 6, 11] {
            map.flags[i] = 0xc000;
        }
        map.objects[11] = 12220;
        let after = capture(&map, CollisionMode::GraphicInfo);
        assert!(before
            .cells
            .bytes()
            .zip(after.cells.bytes())
            .all(|(a, b)| a == b'?' || a == b));
        for i in [1, 2, 6, 7, 11, 12] {
            assert_eq!(after.cells.as_bytes()[i], b'#');
        }
        map.objects[11] = 0;
        assert_eq!(
            capture(&map, CollisionMode::GraphicInfo).cells,
            ".".repeat(20)
        );
        map.flags[11] = 0;
        map.flags[12] = 0;
        map.flags[1] = 0xc003;
        let south = capture(&map, CollisionMode::GraphicInfo);
        assert_eq!(south.cells.as_bytes()[1], b'J');
        assert_eq!(south.cells.as_bytes()[2], b'?');
        assert_eq!(south.cells.as_bytes()[15], b'.');
    }

    #[test]
    fn maze_candidate_needs_complete_numeric_dynamic_path() {
        assert_eq!(candidate_key("MAP/1/03/42.DAT").as_deref(), Some("1/3/42"));
        for path in [
            r"map\0\42.dat",
            "map/0/1/42.dat",
            "map/1/../42.dat",
            "map/1/2/3/42.dat",
            "map/1/2/0.dat",
            r"C:\game\map\1\2\42.dat",
        ] {
            assert!(candidate_key(path).is_none());
        }
    }

    #[test]
    fn maze_serializes_native_grid_for_the_observation_endpoint() {
        let rows = [
            "##..#...", ".##.#..#", "..#.##..", "..U...#.", "#.....#.", "#..#..#.", "##.##...",
            "...#..D.",
        ];
        let cells = rows.concat();
        let mut native = MapData {
            width: 8,
            height: 8,
            ground: vec![1; 64],
            objects: vec![0; 64],
            flags: vec![0xc000; 64],
        };
        for (i, cell) in cells.bytes().enumerate() {
            match cell {
                b'#' => native.flags[i] = 0xc100,
                b'U' | b'D' => {
                    native.flags[i] = 0xc003;
                    native.objects[i] = if cell == b'U' { 12000 } else { 12002 };
                }
                _ => {}
            }
        }
        let sample = MazeSample::capture(
            ClientKind::BlueCg,
            r"map\1\3\2855.dat",
            &native,
            Cell::new(2, 3),
            Some(CollisionMode::Flags),
            None,
        )
        .unwrap();
        assert_eq!(
            serde_json::to_value(sample).unwrap(),
            serde_json::json!({
                "profile":"bluecg","map":"1/3/2855","mode":"flags","width":8,"height":8,
                "cells":"##..#....##.#..#..#.##....U...#.#.....#.#..#..#.##.##......#..D."
            })
        );
    }

    #[test]
    fn maze_sample_includes_known_jumps_but_excludes_unknown_exits_and_teleports() {
        let map = MapData {
            width: 8,
            height: 1,
            ground: vec![1, 100, 1, 1, 1, 1, 1, 1],
            objects: vec![0, 0, 12002, 0, 14676, 12345, 0, 0],
            flags: vec![0xc000, 0xc000, 0xc003, 0xc003, 0xc003, 0xc003, 0xc00a, 0],
        };
        let sample = MazeSample::capture(
            ClientKind::BlueCg,
            "map/1/2/42.dat",
            &map,
            Cell::new(3, 0),
            Some(CollisionMode::GraphicInfo),
            Some(&GraphicCatalog::new()),
        )
        .unwrap();
        assert_eq!(sample.cells, ".#DJJ???");
        assert!(MazeSample::capture(
            ClientKind::BlueCg,
            "map/1/2/42.dat",
            &map,
            Cell::new(5, 0),
            Some(CollisionMode::GraphicInfo),
            Some(&GraphicCatalog::new()),
        )
        .is_none());
        assert_eq!(
            serde_json::to_value(sample).unwrap(),
            serde_json::json!({
                "profile":"bluecg","map":"1/2/42","mode":"graphic_info","width":8,"height":1,"cells":".#DJJ???"
            })
        );
    }
}
