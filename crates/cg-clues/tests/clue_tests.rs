use cg_clues::{
    find_farthest, find_farthest_excluding_arrival, parse_coordinate, ClueCache, CoordinateClue,
};
use cg_core::Cell;

#[test]
fn parses_direct_and_guide_coordinates() {
    assert_eq!(Some(Cell::new(123, 123)), parse_coordinate("123 123"));
    assert_eq!(Some(Cell::new(123, 123)), parse_coordinate("123,123"));
    assert_eq!(Some(Cell::new(123, 123)), parse_coordinate("123，123"));
    assert_eq!(
        Some(Cell::new(123, 456)),
        parse_coordinate("１２３　４５６")
    );
    assert_eq!(
        Some(Cell::new(561, 387)),
        parse_coordinate("與谷口守衛(561,387)說話 .")
    );
}

#[test]
fn rejects_bad_coordinate_text() {
    assert!(parse_coordinate("").is_none());
    assert!(parse_coordinate("123").is_none());
    assert!(parse_coordinate("123,456,789").is_none());
    assert!(parse_coordinate("-1,20").is_none());
}

#[test]
fn chooses_farthest_clue_by_squared_distance() {
    let clues = vec![
        CoordinateClue::new("近", 2, 2),
        CoordinateClue::new("最遠", 20, 30),
        CoordinateClue::new("中間", 0, 10),
    ];
    assert_eq!("最遠", find_farthest(&clues, Cell::new(0, 0)).unwrap().name);
}

#[test]
fn farthest_automatic_target_excludes_the_arrival_stair_and_its_neighbors() {
    let clues = vec![
        CoordinateClue::new("入口", 30, 30),
        CoordinateClue::new("入口相邻", 29, 29),
        CoordinateClue::new("更远的标点", 20, 0),
    ];

    let chosen =
        find_farthest_excluding_arrival(&clues, Cell::new(0, 0), Some(Cell::new(30, 30))).unwrap();

    assert_eq!("更远的标点", chosen.name);
    assert!(
        find_farthest_excluding_arrival(&clues[..2], Cell::new(0, 0), Some(Cell::new(30, 30)))
            .is_none()
    );
}

#[test]
fn isolates_clues_by_source_map_and_expires_after_four_hours() {
    let mut cache = ClueCache::new();
    cache.upsert_batch(
        r"map\1\1\100.dat",
        "雲煙之谷",
        &[CoordinateClue::new("入口", 1, 2)],
        1_000,
    );
    cache.upsert_batch(
        r"map\1\1\101.dat",
        "雲煙山嶺",
        &[CoordinateClue::new("出口", 3, 4)],
        1_000,
    );
    assert_eq!(1, cache.for_source_map(r"map\1\1\100.dat", 1_000).len());
    assert!(cache.for_source_map(r"map\1\1\999.dat", 1_000).is_empty());
    assert!(cache.for_source_map(r"map\1\1\100.dat", 15_401).is_empty());
}

#[test]
fn keeps_same_name_different_positions_and_replaces_older_batch() {
    let mut cache = ClueCache::new();
    cache.upsert_batch(
        r"map\1\1\100.dat",
        "地圖",
        &[
            CoordinateClue::new("樓梯", 1, 2),
            CoordinateClue::new("樓梯", 5, 6),
        ],
        1_000,
    );
    assert_eq!(2, cache.records(1_000).len());
    cache.upsert_batch(
        r"map\1\1\100.dat",
        "地圖",
        &[CoordinateClue::new("新樓梯", 9, 10)],
        1_003,
    );
    let current = cache.for_source_map(r"map\1\1\100.dat", 1_003);
    assert_eq!(1, current.len());
    assert_eq!("新樓梯", current[0].name);
}
