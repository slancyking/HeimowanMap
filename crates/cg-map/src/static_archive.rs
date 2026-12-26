use crate::static_map::{StaticGate, StaticMap, StaticMapError, StaticMapKind};
use cg_core::Cell;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::sync::Arc;

const MAGIC: &[u8; 8] = b"HMWMAP01";
const FORMAT_VERSION: u32 = 1;
const HEADER_LEN: usize = 16;
const INDEX_ENTRY_LEN: usize = 32;
const MAX_ENTRY_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StaticMapKey {
    pub id: i32,
    pub line: u16,
}

impl StaticMapKey {
    pub const fn new(id: i32, line: u16) -> Self {
        Self { id, line }
    }

    pub const fn base(id: i32) -> Self {
        Self { id, line: 0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IndexEntry {
    key: StaticMapKey,
    width: u32,
    height: u32,
    payload_offset: u64,
    compressed_len: u32,
    uncompressed_len: u32,
}

enum ArchiveStorage {
    Static(&'static [u8]),
    Owned(Vec<u8>),
}

/// Read-only index over the compiled static map pack. Opening an archive parses
/// only its fixed-size index; each decoded map is inflated on demand.
pub struct StaticMapArchive {
    storage: ArchiveStorage,
    entries: Vec<IndexEntry>,
}

impl StaticMapArchive {
    pub fn from_static(bytes: &'static [u8]) -> Result<Self, StaticMapError> {
        Self::parse(ArchiveStorage::Static(bytes))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, StaticMapError> {
        Self::parse(ArchiveStorage::Owned(bytes))
    }

    fn parse(storage: ArchiveStorage) -> Result<Self, StaticMapError> {
        let bytes = storage.bytes();
        let header = bytes
            .get(..HEADER_LEN)
            .ok_or_else(|| archive_error("header is truncated"))?;
        if &header[..8] != MAGIC {
            return Err(archive_error("magic does not match HMWMAP01"));
        }
        if read_u32(header, 8) != FORMAT_VERSION {
            return Err(archive_error("unsupported format version"));
        }
        let count = read_u32(header, 12) as usize;
        let index_bytes = count
            .checked_mul(INDEX_ENTRY_LEN)
            .ok_or_else(|| archive_error("index size overflowed"))?;
        let index_end = HEADER_LEN
            .checked_add(index_bytes)
            .ok_or_else(|| archive_error("index size overflowed"))?;
        if index_end > bytes.len() {
            return Err(archive_error("index is truncated"));
        }
        let mut entries = Vec::with_capacity(count);
        let mut previous_key = None;
        for raw in bytes[HEADER_LEN..index_end]
            .as_chunks::<INDEX_ENTRY_LEN>()
            .0
        {
            let id = read_u32(raw, 0);
            let line = u16::from_le_bytes(raw[4..6].try_into().unwrap());
            if id > i32::MAX as u32 {
                return Err(archive_error("map ID exceeds i32"));
            }
            let key = StaticMapKey {
                id: id as i32,
                line,
            };
            if previous_key.is_some_and(|previous| previous >= key) {
                return Err(archive_error("index keys are not strictly sorted"));
            }
            previous_key = Some(key);
            if read_u16(raw, 6) != 0 {
                return Err(archive_error("index reserved field is non-zero"));
            }
            let width = read_u32(raw, 8);
            let height = read_u32(raw, 12);
            if width == 0 || height == 0 {
                return Err(archive_error("index contains zero dimensions"));
            }
            width
                .checked_mul(height)
                .ok_or_else(|| archive_error("cell count overflowed"))?;
            let payload_offset = read_u64(raw, 16);
            let compressed_len = read_u32(raw, 24);
            let uncompressed_len = read_u32(raw, 28);
            if compressed_len == 0 || uncompressed_len == 0 {
                return Err(archive_error("index contains an empty payload"));
            }
            if uncompressed_len as usize > MAX_ENTRY_BYTES {
                return Err(archive_error("entry exceeds decompression limit"));
            }
            let start = usize::try_from(payload_offset)
                .map_err(|_| archive_error("payload offset does not fit usize"))?;
            let end = start
                .checked_add(compressed_len as usize)
                .ok_or_else(|| archive_error("payload range overflowed"))?;
            if start < index_end || end > bytes.len() {
                return Err(archive_error("payload lies outside archive data"));
            }
            entries.push(IndexEntry {
                key,
                width,
                height,
                payload_offset,
                compressed_len,
                uncompressed_len,
            });
        }
        Ok(Self { storage, entries })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn contains(&self, key: StaticMapKey) -> bool {
        self.find(key).is_some()
    }

    pub fn keys(&self) -> impl Iterator<Item = StaticMapKey> + '_ {
        self.entries.iter().map(|entry| entry.key)
    }

    pub fn canonical_line(&self, id: i32) -> Option<u16> {
        // Variant documents are later server-line overrides of the same map
        // ID. The static catalog consequently records the last variant as the
        // canonical storage (for example 30001 uses line 6, whose layers and
        // walk bitmap differ from the base document). Base-only maps fall back
        // to line zero naturally.
        let end = self.entries.partition_point(|entry| entry.key.id <= id);
        end.checked_sub(1)
            .and_then(|index| self.entries.get(index))
            .filter(|entry| entry.key.id == id)
            .map(|entry| entry.key.line)
    }

    /// Loads the canonical document for `id`: the highest available server
    /// line when a variant exists, otherwise line zero. Use [`Self::load_variant`]
    /// to address a specific base or line document explicitly.
    pub fn load(&self, id: i32) -> Result<StaticMap, StaticMapError> {
        let line = self
            .canonical_line(id)
            .ok_or(StaticMapError::NotFound { id, line: 0 })?;
        self.load_key(StaticMapKey::new(id, line))
    }

    pub fn load_variant(&self, id: i32, line: u16) -> Result<StaticMap, StaticMapError> {
        self.load_key(StaticMapKey::new(id, line))
    }

    pub fn load_key(&self, key: StaticMapKey) -> Result<StaticMap, StaticMapError> {
        let entry = self.find(key).ok_or(StaticMapError::NotFound {
            id: key.id,
            line: key.line,
        })?;
        let bytes = self.storage.bytes();
        let start = entry.payload_offset as usize;
        let compressed = &bytes[start..start + entry.compressed_len as usize];
        let mut decoder = DeflateDecoder::new(compressed);
        let mut raw = Vec::with_capacity(entry.uncompressed_len as usize);
        decoder
            .by_ref()
            .take(entry.uncompressed_len as u64 + 1)
            .read_to_end(&mut raw)
            .map_err(|error| StaticMapError::Decompress(error.to_string()))?;
        if raw.len() != entry.uncompressed_len as usize {
            return Err(StaticMapError::Decompress(format!(
                "entry expanded to {} bytes; expected {}",
                raw.len(),
                entry.uncompressed_len
            )));
        }
        parse_payload(entry, &raw)
    }

    fn find(&self, key: StaticMapKey) -> Option<&IndexEntry> {
        self.entries
            .binary_search_by_key(&key, |entry| entry.key)
            .ok()
            .and_then(|index| self.entries.get(index))
    }
}

impl ArchiveStorage {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Static(bytes) => bytes,
            Self::Owned(bytes) => bytes,
        }
    }
}

/// Compiles already-decoded maps into the compact archive format. The builder
/// lives in the core crate so the runtime reader and build-time writer cannot
/// drift apart.
#[derive(Default)]
pub struct StaticMapArchiveBuilder {
    maps: BTreeMap<StaticMapKey, StaticMap>,
}

impl StaticMapArchiveBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.maps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    pub fn add(&mut self, map: StaticMap) -> Result<(), StaticMapError> {
        let key = StaticMapKey::new(map.id(), map.line());
        if self.maps.contains_key(&key) {
            return Err(StaticMapError::Duplicate {
                id: key.id,
                line: key.line,
            });
        }
        self.maps.insert(key, map);
        Ok(())
    }

    pub fn finish(self) -> Vec<u8> {
        let mut compressed = Vec::with_capacity(self.maps.len());
        let index_len = HEADER_LEN + self.maps.len() * INDEX_ENTRY_LEN;
        let mut next_offset = index_len as u64;
        for map in self.maps.values() {
            let raw = encode_payload(map);
            let mut encoder = DeflateEncoder::new(Vec::new(), Compression::best());
            encoder.write_all(&raw).expect("writing to Vec cannot fail");
            let payload = encoder.finish().expect("finishing Vec cannot fail");
            let compressed_len = u32::try_from(payload.len()).expect("entry fits u32");
            let uncompressed_len = u32::try_from(raw.len()).expect("entry fits u32");
            compressed.push((map, next_offset, compressed_len, uncompressed_len, payload));
            next_offset = next_offset
                .checked_add(compressed_len as u64)
                .expect("archive size fits u64");
        }
        let mut archive = Vec::with_capacity(next_offset as usize);
        archive.extend_from_slice(MAGIC);
        archive.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        archive.extend_from_slice(
            &u32::try_from(self.maps.len())
                .expect("entry count fits u32")
                .to_le_bytes(),
        );
        for (map, offset, compressed_len, uncompressed_len, _) in &compressed {
            archive.extend_from_slice(&(map.id() as u32).to_le_bytes());
            archive.extend_from_slice(&map.line().to_le_bytes());
            archive.extend_from_slice(&0_u16.to_le_bytes());
            archive.extend_from_slice(&(map.width() as u32).to_le_bytes());
            archive.extend_from_slice(&(map.height() as u32).to_le_bytes());
            archive.extend_from_slice(&offset.to_le_bytes());
            archive.extend_from_slice(&compressed_len.to_le_bytes());
            archive.extend_from_slice(&uncompressed_len.to_le_bytes());
        }
        for (_, _, _, _, payload) in compressed {
            archive.extend_from_slice(&payload);
        }
        archive
    }
}

/// Bounded, insertion-order cache used by application views. It is deliberately
/// small: a 1000x1020 map expands to millions of bytes and residency must stay
/// proportional to the maps currently in use rather than the whole corpus.
pub struct StaticMapCache {
    archive: Arc<StaticMapArchive>,
    capacity: usize,
    order: VecDeque<StaticMapKey>,
    maps: HashMap<StaticMapKey, Arc<StaticMap>>,
}

impl StaticMapCache {
    pub fn new(archive: Arc<StaticMapArchive>, capacity: usize) -> Self {
        Self {
            archive,
            capacity: capacity.max(1),
            order: VecDeque::new(),
            maps: HashMap::new(),
        }
    }

    pub fn archive(&self) -> &Arc<StaticMapArchive> {
        &self.archive
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn cached_len(&self) -> usize {
        self.maps.len()
    }

    pub fn load(&mut self, id: i32) -> Result<Arc<StaticMap>, StaticMapError> {
        let line = self
            .archive
            .canonical_line(id)
            .ok_or(StaticMapError::NotFound { id, line: 0 })?;
        self.load_key(StaticMapKey::new(id, line))
    }

    pub fn load_variant(&mut self, id: i32, line: u16) -> Result<Arc<StaticMap>, StaticMapError> {
        self.load_key(StaticMapKey::new(id, line))
    }

    pub fn load_key(&mut self, key: StaticMapKey) -> Result<Arc<StaticMap>, StaticMapError> {
        if let Some(map) = self.maps.get(&key).cloned() {
            self.touch(key);
            return Ok(map);
        }
        let map = Arc::new(self.archive.load_key(key)?);
        self.maps.insert(key, Arc::clone(&map));
        self.order.push_back(key);
        while self.order.len() > self.capacity {
            if let Some(evicted) = self.order.pop_front() {
                self.maps.remove(&evicted);
            }
        }
        Ok(map)
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.maps.clear();
    }

    fn touch(&mut self, key: StaticMapKey) {
        if let Some(index) = self.order.iter().position(|candidate| *candidate == key) {
            self.order.remove(index);
            self.order.push_back(key);
        }
    }
}

#[cfg(feature = "bundled-bluecg-static-maps")]
pub fn bundled_bluecg_static_maps() -> Arc<StaticMapArchive> {
    static ARCHIVE: std::sync::OnceLock<Arc<StaticMapArchive>> = std::sync::OnceLock::new();
    Arc::clone(ARCHIVE.get_or_init(|| {
        let archive =
            StaticMapArchive::from_static(include_bytes!("../data/bluecg-static-maps.hmapack"))
                .expect("the compiled BlueCG static map archive is valid");
        Arc::new(archive)
    }))
}

fn encode_payload(map: &StaticMap) -> Vec<u8> {
    let cells = map.cell_count();
    let estimated = 8
        + 4
        + 4
        + 8
        + 4
        + map.gates().len() * 12
        + 4
        + map.name().len()
        + cells * 4
        + cells.div_ceil(8);
    let mut raw = Vec::with_capacity(estimated);
    raw.extend_from_slice(&(map.width() as u32).to_le_bytes());
    raw.extend_from_slice(&(map.height() as u32).to_le_bytes());
    raw.push(map.kind().to_byte());
    raw.push(u8::from(map.puk()));
    raw.extend_from_slice(&0_u16.to_le_bytes());
    match map.enter() {
        Some(cell) => {
            raw.extend_from_slice(&cell.east.to_le_bytes());
            raw.extend_from_slice(&cell.south.to_le_bytes());
        }
        None => {
            raw.extend_from_slice(&(-1_i32).to_le_bytes());
            raw.extend_from_slice(&(-1_i32).to_le_bytes());
        }
    }
    raw.extend_from_slice(&(map.gates().len() as u32).to_le_bytes());
    for gate in map.gates() {
        raw.extend_from_slice(&gate.cell.east.to_le_bytes());
        raw.extend_from_slice(&gate.cell.south.to_le_bytes());
        raw.extend_from_slice(&gate.destination_map.to_le_bytes());
    }
    raw.extend_from_slice(&(map.name().len() as u32).to_le_bytes());
    raw.extend_from_slice(map.name().as_bytes());
    for value in map.ground() {
        raw.extend_from_slice(&value.to_le_bytes());
    }
    for value in map.objects() {
        raw.extend_from_slice(&value.to_le_bytes());
    }
    raw.extend_from_slice(map.walk_bitmap());
    raw
}

fn parse_payload(entry: &IndexEntry, raw: &[u8]) -> Result<StaticMap, StaticMapError> {
    let mut cursor = 0_usize;
    let width = take_u32(raw, &mut cursor)?;
    let height = take_u32(raw, &mut cursor)?;
    if width != entry.width || height != entry.height {
        return Err(archive_error("payload dimensions disagree with index"));
    }
    let kind = take_byte(raw, &mut cursor)?;
    let kind = StaticMapKind::from_byte(kind).ok_or_else(|| archive_error("unknown map kind"))?;
    let puk = match take_byte(raw, &mut cursor)? {
        0 => false,
        1 => true,
        _ => return Err(archive_error("invalid puk flag")),
    };
    if take_u16(raw, &mut cursor)? != 0 {
        return Err(archive_error("payload reserved field is non-zero"));
    }
    let enter_x = take_i32(raw, &mut cursor)?;
    let enter_y = take_i32(raw, &mut cursor)?;
    let enter = if enter_x < 0 || enter_y < 0 {
        None
    } else {
        Some(Cell::new(enter_x, enter_y))
    };
    let gate_count = take_u32(raw, &mut cursor)? as usize;
    let gate_bytes = gate_count
        .checked_mul(12)
        .ok_or_else(|| archive_error("gate table size overflowed"))?;
    if gate_bytes > raw.len().saturating_sub(cursor) {
        return Err(archive_error("gate table is truncated"));
    }
    let mut gates = Vec::with_capacity(gate_count);
    for _ in 0..gate_count {
        gates.push(StaticGate {
            cell: Cell::new(take_i32(raw, &mut cursor)?, take_i32(raw, &mut cursor)?),
            destination_map: take_i32(raw, &mut cursor)?,
        });
    }
    let name_len = take_u32(raw, &mut cursor)? as usize;
    let name_bytes = take(raw, &mut cursor, name_len)?;
    let name = std::str::from_utf8(name_bytes)
        .map(str::to_owned)
        .map_err(|_| archive_error("map name is not UTF-8"))?;

    let cells = (width as usize)
        .checked_mul(height as usize)
        .ok_or(StaticMapError::InvalidDimensions)?;
    let grid_bytes = cells
        .checked_mul(2)
        .ok_or(StaticMapError::InvalidDimensions)?;
    let ground_bytes = take(raw, &mut cursor, grid_bytes)?;
    let ground = ground_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let object_bytes = take(raw, &mut cursor, grid_bytes)?;
    let objects = object_bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let walk_bytes = take(raw, &mut cursor, cells.div_ceil(8))?;
    if cursor != raw.len() {
        return Err(archive_error("payload contains trailing bytes"));
    }
    StaticMap::from_layers(
        entry.key.id,
        entry.key.line,
        kind,
        name,
        puk,
        width,
        height,
        ground,
        objects,
        walk_bytes.to_vec(),
        enter,
        gates,
    )
}

fn take<'a>(raw: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], StaticMapError> {
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| archive_error("field size overflowed"))?;
    let value = raw
        .get(*cursor..end)
        .ok_or_else(|| archive_error("payload is truncated"))?;
    *cursor = end;
    Ok(value)
}

fn take_u32(raw: &[u8], cursor: &mut usize) -> Result<u32, StaticMapError> {
    let bytes = take(raw, cursor, 4)?;
    Ok(read_u32(bytes, 0))
}

fn take_u16(raw: &[u8], cursor: &mut usize) -> Result<u16, StaticMapError> {
    let bytes = take(raw, cursor, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn take_i32(raw: &[u8], cursor: &mut usize) -> Result<i32, StaticMapError> {
    let bytes = take(raw, cursor, 4)?;
    Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
}

fn take_byte(raw: &[u8], cursor: &mut usize) -> Result<u8, StaticMapError> {
    Ok(take(raw, cursor, 1)?[0])
}

fn read_u16(raw: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(raw[offset..offset + 2].try_into().unwrap())
}

fn read_u32(raw: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(raw[offset..offset + 4].try_into().unwrap())
}

fn read_u64(raw: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(raw[offset..offset + 8].try_into().unwrap())
}

fn archive_error(message: impl Into<String>) -> StaticMapError {
    StaticMapError::Archive(message.into())
}
