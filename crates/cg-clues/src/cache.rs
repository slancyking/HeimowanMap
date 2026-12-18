use cg_core::Cell;
use serde::{Deserialize, Serialize};

pub const CLUE_TTL_SECONDS: i64 = 4 * 60 * 60;
const SAME_BATCH_SECONDS: i64 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoordinateClue {
    pub name: String,
    pub east: i32,
    pub south: i32,
}

impl CoordinateClue {
    pub fn new(name: impl Into<String>, east: i32, south: i32) -> Self {
        Self {
            name: name.into(),
            east,
            south,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapClue {
    pub name: String,
    pub east: i32,
    pub south: i32,
    pub source_map_path: String,
    pub source_map_name: String,
    pub observed_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClueCache {
    records: Vec<MapClue>,
}

impl ClueCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_records(records: Vec<MapClue>) -> Self {
        Self { records }
    }

    pub fn upsert_batch(
        &mut self,
        source_map_path: &str,
        source_map_name: &str,
        clues: &[CoordinateClue],
        observed_at: i64,
    ) {
        self.records.retain(|clue| {
            !clue.source_map_path.eq_ignore_ascii_case(source_map_path)
                || clue.observed_at >= observed_at - SAME_BATCH_SECONDS
        });
        for clue in clues {
            let existing = self.records.iter_mut().find(|record| {
                record.source_map_path.eq_ignore_ascii_case(source_map_path)
                    && record.east == clue.east
                    && record.south == clue.south
                    && record.name == clue.name
            });
            if let Some(record) = existing {
                record.observed_at = observed_at;
                record.source_map_name = source_map_name.to_owned();
            } else {
                self.records.push(MapClue {
                    name: clue.name.clone(),
                    east: clue.east,
                    south: clue.south,
                    source_map_path: source_map_path.to_owned(),
                    source_map_name: source_map_name.to_owned(),
                    observed_at,
                });
            }
        }
    }

    pub fn for_source_map(&self, source_map_path: &str, now: i64) -> Vec<MapClue> {
        self.records
            .iter()
            .filter(|clue| {
                clue.source_map_path.eq_ignore_ascii_case(source_map_path) && is_active(clue, now)
            })
            .cloned()
            .collect()
    }

    pub fn records(&self, now: i64) -> Vec<MapClue> {
        self.records
            .iter()
            .filter(|clue| is_active(clue, now))
            .cloned()
            .collect()
    }
}

fn is_active(clue: &MapClue, now: i64) -> bool {
    now >= clue.observed_at && now - clue.observed_at < CLUE_TTL_SECONDS
}

pub fn find_farthest(clues: &[CoordinateClue], player: Cell) -> Option<&CoordinateClue> {
    clues.iter().max_by_key(|clue| {
        let east = i64::from(clue.east) - i64::from(player.east);
        let south = i64::from(clue.south) - i64::from(player.south);
        east * east + south * south
    })
}

pub fn find_farthest_excluding_arrival(
    clues: &[CoordinateClue],
    player: Cell,
    arrival: Option<Cell>,
) -> Option<&CoordinateClue> {
    clues
        .iter()
        .filter(|clue| {
            arrival.is_none_or(|arrival| {
                (clue.east - arrival.east)
                    .abs()
                    .max((clue.south - arrival.south).abs())
                    > 1
            })
        })
        .max_by_key(|clue| {
            let east = i64::from(clue.east) - i64::from(player.east);
            let south = i64::from(clue.south) - i64::from(player.south);
            east * east + south * south
        })
}
