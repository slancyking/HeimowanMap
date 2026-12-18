use std::fs;
use std::path::Path;
use thiserror::Error;

const HEADER_LEN: usize = 20;

#[derive(Debug, Error)]
pub enum MapError {
    #[error("map file length is invalid")]
    InvalidLength,
    #[error("map dimensions are invalid")]
    InvalidDimensions,
    #[error("map header is invalid")]
    InvalidHeader,
    #[error("unable to read map file: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapData {
    pub width: i32,
    pub height: i32,
    pub ground: Vec<u16>,
    pub objects: Vec<u16>,
    pub flags: Vec<u16>,
}

impl MapData {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, MapError> {
        Self::from_bytes(&fs::read(path)?)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, MapError> {
        if bytes.len() < HEADER_LEN || &bytes[..3] != b"MAP" {
            return Err(MapError::InvalidHeader);
        }
        let width = i32::from_le_bytes(bytes[12..16].try_into().unwrap());
        let height = i32::from_le_bytes(bytes[16..20].try_into().unwrap());
        if width <= 0 || height <= 0 {
            return Err(MapError::InvalidDimensions);
        }
        let count = (width as usize)
            .checked_mul(height as usize)
            .ok_or(MapError::InvalidDimensions)?;
        let layer_bytes = count.checked_mul(2).ok_or(MapError::InvalidLength)?;
        let expected = HEADER_LEN
            .checked_add(layer_bytes.checked_mul(3).ok_or(MapError::InvalidLength)?)
            .ok_or(MapError::InvalidLength)?;
        if bytes.len() < expected {
            return Err(MapError::InvalidLength);
        }

        let first = HEADER_LEN;
        let second = first + layer_bytes;
        let third = second + layer_bytes;
        Ok(Self {
            width,
            height,
            ground: decode_layer(&bytes[first..second]),
            objects: decode_layer(&bytes[second..third]),
            flags: decode_layer(&bytes[third..third + layer_bytes]),
        })
    }

    pub fn len(&self) -> usize {
        self.ground.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ground.is_empty()
    }

    pub fn index(&self, east: i32, south: i32) -> Option<usize> {
        if east < 0 || south < 0 || east >= self.width || south >= self.height {
            return None;
        }
        Some(east as usize + south as usize * self.width as usize)
    }

    pub fn ground_at(&self, east: i32, south: i32) -> u16 {
        self.ground[self.index(east, south).expect("cell is inside map")]
    }

    pub fn object_at(&self, east: i32, south: i32) -> u16 {
        self.objects[self.index(east, south).expect("cell is inside map")]
    }

    pub fn flag_at(&self, east: i32, south: i32) -> u16 {
        self.flags[self.index(east, south).expect("cell is inside map")]
    }
}

fn decode_layer(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect()
}
