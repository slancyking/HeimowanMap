use cg_core::Cell;
use std::fmt;
use thiserror::Error;

const MAX_DIMENSION: u32 = i32::MAX as u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StaticMapKind {
    Travel,
    TravelVariant,
    PackRoom,
    PackDirect,
}

impl StaticMapKind {
    pub(crate) fn to_byte(self) -> u8 {
        match self {
            Self::Travel => 0,
            Self::TravelVariant => 1,
            Self::PackRoom => 2,
            Self::PackDirect => 3,
        }
    }

    pub(crate) fn from_byte(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Travel),
            1 => Some(Self::TravelVariant),
            2 => Some(Self::PackRoom),
            3 => Some(Self::PackDirect),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StaticGate {
    pub cell: Cell,
    pub destination_map: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticMap {
    id: i32,
    line: u16,
    kind: StaticMapKind,
    name: String,
    puk: bool,
    width: i32,
    height: i32,
    ground: Vec<u16>,
    objects: Vec<u16>,
    /// One packed bit per logical cell, least-significant bit first. Bits past
    /// the final cell are ignored.
    walkable: Vec<u8>,
    enter: Option<Cell>,
    gates: Vec<StaticGate>,
}

impl StaticMap {
    #[allow(clippy::too_many_arguments)]
    pub fn from_layers(
        id: i32,
        line: u16,
        kind: StaticMapKind,
        name: String,
        puk: bool,
        width: u32,
        height: u32,
        ground: Vec<u16>,
        objects: Vec<u16>,
        walkable: Vec<u8>,
        enter: Option<Cell>,
        gates: Vec<StaticGate>,
    ) -> Result<Self, StaticMapError> {
        if id < 0 {
            return Err(StaticMapError::InvalidDimensions);
        }
        let cell_count = checked_cell_count(width, height)?;
        if ground.len() != cell_count {
            return Err(StaticMapError::GridLength {
                expected: cell_count,
                actual: ground.len(),
            });
        }
        if objects.len() != cell_count {
            return Err(StaticMapError::GridLength {
                expected: cell_count,
                actual: objects.len(),
            });
        }
        let walk_bytes = cell_count.div_ceil(8);
        if walkable.len() < walk_bytes {
            return Err(StaticMapError::WalkLength {
                expected: walk_bytes,
                actual: walkable.len(),
            });
        }
        let walkable = walkable[..walk_bytes].to_vec();
        Ok(Self {
            id,
            line,
            kind,
            name,
            puk,
            width: width as i32,
            height: height as i32,
            ground,
            objects,
            walkable,
            enter,
            gates,
        })
    }

    pub fn id(&self) -> i32 {
        self.id
    }

    /// Zero identifies the base travel document. Non-zero values identify a
    /// `travel/z<id>s<line>.json` server-line override; the highest line is the
    /// canonical document chosen by `StaticMapArchive::load`.
    pub fn line(&self) -> u16 {
        self.line
    }

    pub fn kind(&self) -> StaticMapKind {
        self.kind
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn puk(&self) -> bool {
        self.puk
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn cell_count(&self) -> usize {
        self.ground.len()
    }

    pub fn ground(&self) -> &[u16] {
        &self.ground
    }

    pub fn objects(&self) -> &[u16] {
        &self.objects
    }

    pub fn walk_bitmap(&self) -> &[u8] {
        &self.walkable
    }

    pub fn enter(&self) -> Option<Cell> {
        self.enter
    }

    pub fn gates(&self) -> &[StaticGate] {
        &self.gates
    }

    pub fn index(&self, east: i32, south: i32) -> Option<usize> {
        if east < 0 || south < 0 || east >= self.width || south >= self.height {
            return None;
        }
        Some(east as usize + south as usize * self.width as usize)
    }

    pub fn ground_at(&self, east: i32, south: i32) -> u16 {
        self.ground[self.index(east, south).expect("cell is inside static map")]
    }

    pub fn object_at(&self, east: i32, south: i32) -> u16 {
        self.objects[self.index(east, south).expect("cell is inside static map")]
    }

    pub fn is_walkable_index(&self, index: usize) -> bool {
        self.walkable
            .get(index >> 3)
            .is_some_and(|value| value & (1_u8 << (index & 7)) != 0)
    }

    pub fn is_walkable(&self, east: i32, south: i32) -> bool {
        self.index(east, south)
            .is_some_and(|index| self.is_walkable_index(index))
    }

    pub fn walkable_count(&self) -> usize {
        (0..self.cell_count())
            .filter(|index| self.is_walkable_index(*index))
            .count()
    }
}

#[derive(Debug, Error)]
pub enum StaticMapError {
    #[error("static map dimensions are invalid")]
    InvalidDimensions,
    #[error("static grid has {actual} cells; expected {expected}")]
    GridLength { expected: usize, actual: usize },
    #[error("static walk bitmap has {actual} bytes; expected at least {expected}")]
    WalkLength { expected: usize, actual: usize },
    #[error("{layer} base64 is invalid: {detail}")]
    Base64 { layer: &'static str, detail: String },
    #[error("{layer} RLE is invalid: {detail}")]
    Rle { layer: &'static str, detail: String },
    #[error("static map archive is invalid: {0}")]
    Archive(String),
    #[error("static map {id} (line {line}) was not found")]
    NotFound { id: i32, line: u16 },
    #[error("static map archive contains duplicate map {id} (line {line})")]
    Duplicate { id: i32, line: u16 },
    #[error("static map archive failed to decompress: {0}")]
    Decompress(String),
    #[error("static map archive I/O failed: {0}")]
    Io(String),
}

fn checked_cell_count(width: u32, height: u32) -> Result<usize, StaticMapError> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(StaticMapError::InvalidDimensions);
    }
    (width as usize)
        .checked_mul(height as usize)
        .ok_or(StaticMapError::InvalidDimensions)
}

/// Decodes a static `g` or `o` layer. Plain documents are little-endian Uint16
/// arrays in Base64; a leading `~` selects pairs of `(count, value)` Uint16
/// values that must expand to exactly `width * height` entries.
pub fn decode_grid_layer(
    encoded: &str,
    width: u32,
    height: u32,
) -> Result<Vec<u16>, StaticMapError> {
    const LAYER: &str = "grid";
    let expected = checked_cell_count(width, height)?;
    if let Some(rle) = encoded.strip_prefix('~') {
        let raw = decode_base64(rle, LAYER)?;
        if raw.len() % 4 != 0 {
            return Err(StaticMapError::Rle {
                layer: LAYER,
                detail: "byte length is not a multiple of two Uint16 pairs".to_owned(),
            });
        }
        let mut values = Vec::new();
        for pair in raw.as_chunks::<4>().0 {
            let count = usize::from(u16::from_le_bytes([pair[0], pair[1]]));
            let value = u16::from_le_bytes([pair[2], pair[3]]);
            let next_len = values
                .len()
                .checked_add(count)
                .ok_or_else(|| StaticMapError::Rle {
                    layer: LAYER,
                    detail: "expanded length overflowed".to_owned(),
                })?;
            if next_len > expected {
                return Err(StaticMapError::Rle {
                    layer: LAYER,
                    detail: format!("expanded length {next_len} exceeds {expected}"),
                });
            }
            values.resize(next_len, value);
        }
        if values.len() != expected {
            return Err(StaticMapError::GridLength {
                expected,
                actual: values.len(),
            });
        }
        return Ok(values);
    }

    let raw = decode_base64(encoded, LAYER)?;
    let expected_bytes = expected
        .checked_mul(2)
        .ok_or(StaticMapError::InvalidDimensions)?;
    if raw.len() != expected_bytes {
        return Err(StaticMapError::GridLength {
            expected,
            actual: raw.len() / 2,
        });
    }
    Ok(raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect())
}

/// Decodes the final static walk bitmap. The archive format stores at least
/// `ceil(width * height / 8)` bytes; unused high bits in the last byte are
/// ignored.
pub fn decode_walk_bitmap(
    encoded: &str,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, StaticMapError> {
    let cells = checked_cell_count(width, height)?;
    let expected = cells.div_ceil(8);
    let decoded = decode_base64(encoded, "walk")?;
    if decoded.len() < expected {
        return Err(StaticMapError::WalkLength {
            expected,
            actual: decoded.len(),
        });
    }
    Ok(decoded[..expected].to_vec())
}

fn decode_base64(encoded: &str, layer: &'static str) -> Result<Vec<u8>, StaticMapError> {
    let bytes = encoded.as_bytes();
    if !bytes.len().is_multiple_of(4) {
        return Err(StaticMapError::Base64 {
            layer,
            detail: "length is not a multiple of four".to_owned(),
        });
    }
    let mut decoded = Vec::with_capacity(bytes.len() / 4 * 3);
    for (chunk_index, chunk) in bytes.as_chunks::<4>().0.iter().enumerate() {
        let last = chunk_index + 1 == bytes.len() / 4;
        let a = base64_value(chunk[0]).ok_or_else(|| base64_error(layer))?;
        let b = base64_value(chunk[1]).ok_or_else(|| base64_error(layer))?;
        let c_padding = chunk[2] == b'=';
        let d_padding = chunk[3] == b'=';
        if (c_padding || d_padding) && !last {
            return Err(base64_error(layer));
        }
        if c_padding && !d_padding {
            return Err(base64_error(layer));
        }
        let c = if c_padding {
            0
        } else {
            base64_value(chunk[2]).ok_or_else(|| base64_error(layer))?
        };
        let d = if d_padding {
            0
        } else {
            base64_value(chunk[3]).ok_or_else(|| base64_error(layer))?
        };
        decoded.push((a << 2) | (b >> 4));
        if !c_padding {
            decoded.push((b << 4) | (c >> 2));
        }
        if !d_padding {
            decoded.push((c << 6) | d);
        }
    }
    Ok(decoded)
}

fn base64_value(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

fn base64_error(layer: &'static str) -> StaticMapError {
    StaticMapError::Base64 {
        layer,
        detail: "unexpected character or padding".to_owned(),
    }
}

impl fmt::Display for StaticMapKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Travel => "travel",
            Self::TravelVariant => "travel-variant",
            Self::PackRoom => "pack-room",
            Self::PackDirect => "pack-direct",
        })
    }
}
