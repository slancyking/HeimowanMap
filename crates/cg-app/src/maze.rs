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
        let player_index = native.index(player.east, player.south)?;
        if native.width > 512 || native.height > 512 || native.flags[player_index] >> 8 == 0 {
            return None;
        }
        let mode = mode.unwrap_or_else(|| infer_collision_mode(native));
        let empty = GraphicCatalog::new();
        let graphics = match mode {
            CollisionMode::GraphicInfo => catalog?,
            CollisionMode::Flags => &empty,
        };
        let terrain = TerrainMap::classify_with_mode(native, graphics, mode);
        let mut cells: Vec<u8> = terrain
            .kinds()
            .iter()
            .map(|kind| match kind {
                CellKind::Unexplored | CellKind::Teleport => b'?',
                CellKind::Walkable => b'.',
                CellKind::Wall | CellKind::WallInterior => b'#',
            })
            .collect();
        for (cell, kind) in find_stairs(native) {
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
            explored: native.flags.iter().map(|v| v >> 8 != 0).collect(),
            cells: String::from_utf8(cells).expect("ASCII terrain"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(
            serde_json::to_value(sample).unwrap(),
            serde_json::json!({
                "profile":"bluecg","map":"1/2/42","mode":"graphic_info","width":8,"height":1,"cells":".#DJJ???"
            })
        );
    }
}
