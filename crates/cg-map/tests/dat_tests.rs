use cg_map::{MapData, MapError};

fn map_bytes(width: i32, height: i32, ground: &[u16], object: &[u16], flag: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"MAP");
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&width.to_le_bytes());
    bytes.extend_from_slice(&height.to_le_bytes());
    for value in ground.iter().chain(object).chain(flag) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn reads_ground_object_flag_layers() {
    let bytes = map_bytes(
        3,
        2,
        &[1, 2, 3, 4, 5, 6],
        &[7, 8, 9, 10, 11, 12],
        &[13, 14, 15, 16, 17, 18],
    );
    let map = MapData::from_bytes(&bytes).expect("valid map");
    assert_eq!((3, 2), (map.width, map.height));
    assert_eq!(6, map.ground_at(2, 1));
    assert_eq!(12, map.object_at(2, 1));
    assert_eq!(18, map.flag_at(2, 1));
}

#[test]
fn rejects_truncated_layers() {
    let mut bytes = map_bytes(3, 2, &[1; 6], &[2; 6], &[3; 6]);
    bytes.pop();
    assert!(matches!(
        MapData::from_bytes(&bytes),
        Err(MapError::InvalidLength)
    ));
}

#[test]
fn rejects_invalid_dimensions() {
    let bytes = map_bytes(0, 5, &[], &[], &[]);
    assert!(matches!(
        MapData::from_bytes(&bytes),
        Err(MapError::InvalidDimensions)
    ));
}
