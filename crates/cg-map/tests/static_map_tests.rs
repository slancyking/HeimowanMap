use cg_core::{Cell, CellKind, CollisionMode};
use cg_map::{
    decode_grid_layer, decode_walk_bitmap, GraphicCatalog, MapData, StaticGate, StaticMap,
    StaticMapArchive, StaticMapArchiveBuilder, StaticMapCache, StaticMapError, StaticMapKind,
    TerrainMap,
};

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = String::new();
    for chunk in bytes.chunks(3) {
        let a = chunk[0];
        let b = *chunk.get(1).unwrap_or(&0);
        let c = *chunk.get(2).unwrap_or(&0);
        output.push(ALPHABET[(a >> 2) as usize] as char);
        output.push(ALPHABET[(((a & 3) << 4) | (b >> 4)) as usize] as char);
        output.push(if chunk.len() > 1 {
            ALPHABET[(((b & 15) << 2) | (c >> 6)) as usize] as char
        } else {
            '='
        });
        output.push(if chunk.len() > 2 {
            ALPHABET[(c & 63) as usize] as char
        } else {
            '='
        });
    }
    output
}

fn encode_u16(values: &[u16]) -> String {
    let bytes: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    base64(&bytes)
}

fn sample_map(id: i32, line: u16, ground_first: u16) -> StaticMap {
    StaticMap::from_layers(
        id,
        line,
        if line == 0 {
            StaticMapKind::Travel
        } else {
            StaticMapKind::TravelVariant
        },
        format!("地图 {id}"),
        false,
        3,
        2,
        vec![ground_first, 2, 3, 4, 5, 6],
        vec![0, 0, 7, 0, 0, 0],
        vec![0b0010_0101, 0],
        Some(Cell::new(1, 1)),
        vec![StaticGate {
            cell: Cell::new(2, 0),
            destination_map: 100,
        }],
    )
    .unwrap()
}

#[test]
fn static_layers_decode_plain_and_rle_with_little_endian_u16() {
    let ground = encode_u16(&[1, 2, 3, 4, 5, 6]);
    assert_eq!(
        decode_grid_layer(&ground, 3, 2).unwrap(),
        vec![1, 2, 3, 4, 5, 6]
    );

    // Pairs are (count, value): two 7s followed by four 9s.
    let rle_pairs = [2_u16, 7, 4, 9];
    let rle = format!("~{}", encode_u16(&rle_pairs));
    assert_eq!(
        decode_grid_layer(&rle, 3, 2).unwrap(),
        vec![7, 7, 9, 9, 9, 9]
    );

    // Bit i maps to walk[i >> 3] & (1 << (i & 7)), with x + y * w ordering.
    let walk = base64(&[0b0010_1101]);
    let bitmap = decode_walk_bitmap(&walk, 3, 2).unwrap();
    assert_eq!(bitmap, vec![0b0010_1101]);
    let map = StaticMap::from_layers(
        2100,
        0,
        StaticMapKind::Travel,
        "维诺亚村".to_owned(),
        false,
        3,
        2,
        vec![1; 6],
        vec![0; 6],
        bitmap,
        None,
        Vec::new(),
    )
    .unwrap();
    assert!(map.is_walkable(0, 0));
    assert!(!map.is_walkable(1, 0));
    assert!(map.is_walkable(2, 0));
    assert!(map.is_walkable(0, 1));
    assert!(!map.is_walkable(1, 1));
    assert!(map.is_walkable(2, 1));
}

#[test]
fn malformed_static_layers_are_rejected_instead_of_shifting_cells() {
    let short_plain = encode_u16(&[1, 2, 3]);
    assert!(matches!(
        decode_grid_layer(&short_plain, 2, 2),
        Err(StaticMapError::GridLength { .. })
    ));

    let short_rle = format!("~{}", encode_u16(&[2, 1, 1, 2]));
    assert!(matches!(
        decode_grid_layer(&short_rle, 2, 2),
        Err(StaticMapError::GridLength { .. })
    ));

    let overflowing_rle = format!("~{}", encode_u16(&[5, 1]));
    assert!(matches!(
        decode_grid_layer(&overflowing_rle, 2, 2),
        Err(StaticMapError::Rle { .. })
    ));
    assert!(matches!(
        decode_walk_bitmap(&base64(&[0]), 9, 1),
        Err(StaticMapError::WalkLength { .. })
    ));
    assert!(matches!(
        decode_walk_bitmap("not base64!", 1, 1),
        Err(StaticMapError::Base64 { .. })
    ));
}

#[test]
fn compiled_archive_is_lazy_indexed_and_cache_residency_is_bounded() {
    let mut builder = StaticMapArchiveBuilder::new();
    builder.add(sample_map(1, 0, 10)).unwrap();
    builder.add(sample_map(1, 2, 20)).unwrap();
    builder.add(sample_map(2, 0, 30)).unwrap();
    let bytes = builder.finish();
    let archive = StaticMapArchive::from_bytes(bytes).unwrap();

    assert_eq!(archive.len(), 3);
    assert_eq!(archive.canonical_line(1), Some(2));
    assert_eq!(archive.load(1).unwrap().ground()[0], 20);
    assert_eq!(archive.load_variant(1, 0).unwrap().ground()[0], 10);
    assert_eq!(archive.load_variant(1, 2).unwrap().ground()[0], 20);
    assert_eq!(archive.load(2).unwrap().ground()[0], 30);
    assert!(matches!(
        archive.load(99),
        Err(StaticMapError::NotFound { id: 99, .. })
    ));

    let mut cache = StaticMapCache::new(std::sync::Arc::new(archive), 2);
    let first = cache.load(1).unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &cache.load(1).unwrap()));
    assert_eq!(first.line(), 2);
    cache.load_variant(1, 0).unwrap();
    cache.load(2).unwrap();
    assert_eq!(cache.cached_len(), 2);
    // Map 1 was least recently used and is decoded again rather than retained.
    assert!(!std::sync::Arc::ptr_eq(&first, &cache.load(1).unwrap()));
    assert_eq!(cache.cached_len(), 2);
}

#[test]
fn corrupt_archive_is_rejected_at_the_index_or_entry_boundary() {
    let mut builder = StaticMapArchiveBuilder::new();
    builder.add(sample_map(1, 0, 10)).unwrap();
    let bytes = builder.finish();
    let mut bad_magic = bytes.clone();
    bad_magic[0] ^= 0xff;
    assert!(StaticMapArchive::from_bytes(bad_magic).is_err());
    assert!(StaticMapArchive::from_bytes(bytes[..20].to_vec()).is_err());

    let mut corrupt_payload = bytes;
    *corrupt_payload.last_mut().unwrap() ^= 0xff;
    let archive = StaticMapArchive::from_bytes(corrupt_payload).unwrap();
    assert!(archive.load(1).is_err());
}

#[test]
fn native_overlay_only_replaces_cells_with_nonzero_high_flag_bytes() {
    let static_map = StaticMap::from_layers(
        1,
        0,
        StaticMapKind::Travel,
        "fixture".to_owned(),
        false,
        4,
        1,
        vec![10, 11, 12, 100],
        vec![1, 2, 3, 4],
        vec![0b0000_0101],
        None,
        Vec::new(),
    )
    .unwrap();
    let native = MapData {
        width: 4,
        height: 1,
        ground: vec![90, 91, 92, 93],
        objects: vec![50, 51, 52, 53],
        flags: vec![0, 0, 0xC000, 0],
    };
    let native_terrain =
        TerrainMap::classify_with_mode(&native, &GraphicCatalog::new(), CollisionMode::Flags);
    let composite = static_map.overlay_native(&native, &native_terrain).unwrap();

    // Cells 0/1/3 have a zero high flag byte and retain all static layers,
    // including the static walk bit even where the native zero-filled data
    // would have implied something else.
    assert_eq!(composite.ground(), &[10, 11, 92, 100]);
    assert_eq!(composite.objects(), &[1, 2, 52, 4]);
    assert_eq!(composite.flags(), &[0, 0, 0xC000, 0]);
    assert_eq!(composite.explored_cells(), 1);
    assert!(!composite.is_native_at(0, 0));
    assert!(composite.is_native_at(2, 0));
    assert_eq!(composite.terrain().kind_at(0, 0), CellKind::Walkable);
    assert_eq!(composite.terrain().kind_at(1, 0), CellKind::Wall);
    assert_eq!(composite.terrain().kind_at(2, 0), CellKind::Walkable);
    assert_eq!(composite.terrain().kind_at(3, 0), CellKind::WallInterior);

    // The native GraphicInfo/flag collision result wins on an explored cell,
    // even when static walk said the cell was open.
    let mut blocked = native.clone();
    blocked.flags[2] = 0xC100;
    let blocked_terrain =
        TerrainMap::classify_with_mode(&blocked, &GraphicCatalog::new(), CollisionMode::Flags);
    let blocked_composite = static_map
        .overlay_native(&blocked, &blocked_terrain)
        .unwrap();
    assert_eq!(blocked_composite.terrain().kind_at(2, 0), CellKind::Wall);
    assert_eq!(blocked_composite.ground()[2], 92);

    let wrong_size = MapData {
        width: 2,
        height: 1,
        ground: vec![1, 2],
        objects: vec![0, 0],
        flags: vec![0xC000, 0xC000],
    };
    assert!(static_map
        .overlay_native(&wrong_size, &wrong_size_terrain())
        .is_none());
    assert_eq!(static_map.compose(None), static_map.static_only());
}

fn wrong_size_terrain() -> TerrainMap {
    let wrong = MapData {
        width: 2,
        height: 1,
        ground: vec![1, 1],
        objects: vec![0, 0],
        flags: vec![0, 0],
    };
    TerrainMap::classify_with_mode(&wrong, &GraphicCatalog::new(), CollisionMode::Flags)
}
