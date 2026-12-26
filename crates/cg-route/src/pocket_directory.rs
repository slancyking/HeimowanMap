use crate::world_graph::{map_graph_id_from_key, MapNodeKind, WorldMapGraph};
use cg_core::chinese::{convert, ChineseScript};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::OnceLock;

const MAGIC: &[u8; 8] = b"HMWPMDIR";
const FORMAT_VERSION: u32 = 1;
const HEADER_LEN: usize = 16;
const NO_STRING: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PocketStorageKind {
    Travel,
    PackRoom,
    PackDirect,
}

impl PocketStorageKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Travel => "travel",
            Self::PackRoom => "pack_room",
            Self::PackDirect => "pack_direct",
        }
    }

    fn code(self) -> u8 {
        match self {
            Self::Travel => 0,
            Self::PackRoom => 1,
            Self::PackDirect => 2,
        }
    }

    fn from_code(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Travel),
            1 => Some(Self::PackRoom),
            2 => Some(Self::PackDirect),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PocketMatchStatus {
    NumericIdAndExistingBinding,
    NumericIdWithNewCanonicalBinding,
    TraditionalToSimplifiedNameOnly,
    AmbiguousNameNotGuessed,
    Unmatched,
}

impl PocketMatchStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NumericIdAndExistingBinding => "numeric_id_and_existing_binding",
            Self::NumericIdWithNewCanonicalBinding => "numeric_id_with_new_canonical_binding",
            Self::TraditionalToSimplifiedNameOnly => "traditional_to_simplified_name_only",
            Self::AmbiguousNameNotGuessed => "ambiguous_name_not_guessed",
            Self::Unmatched => "unmatched",
        }
    }

    pub const fn has_binding(self) -> bool {
        matches!(
            self,
            Self::NumericIdAndExistingBinding | Self::NumericIdWithNewCanonicalBinding
        )
    }

    fn code(self) -> u8 {
        match self {
            Self::NumericIdAndExistingBinding => 0,
            Self::NumericIdWithNewCanonicalBinding => 1,
            Self::TraditionalToSimplifiedNameOnly => 2,
            Self::AmbiguousNameNotGuessed => 3,
            Self::Unmatched => 4,
        }
    }

    fn from_code(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::NumericIdAndExistingBinding),
            1 => Some(Self::NumericIdWithNewCanonicalBinding),
            2 => Some(Self::TraditionalToSimplifiedNameOnly),
            3 => Some(Self::AmbiguousNameNotGuessed),
            4 => Some(Self::Unmatched),
            _ => None,
        }
    }
}

impl fmt::Display for PocketStorageKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl fmt::Display for PocketMatchStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Storage and matching metadata that is not already present in
/// `WorldMapGraph`. Names, dimensions and node kinds stay single-sourced in the
/// graph and are joined by numeric ID when a descriptor is requested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticMapDirectoryRecord {
    pub id: i32,
    pub storage_kind: PocketStorageKind,
    pub pack: Option<String>,
    pub web_file: String,
    pub relative_path: Option<String>,
    pub match_status: PocketMatchStatus,
    pub existing_catalog_id: Option<String>,
    pub catalog_candidates: Vec<String>,
    pub aliases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PocketStaticMapDescriptor {
    pub id: i32,
    pub web_name: String,
    pub storage_kind: PocketStorageKind,
    pub pack: Option<String>,
    pub room: Option<i32>,
    pub width: i32,
    pub height: i32,
    pub web_file: String,
    pub relative_path: Option<String>,
    pub match_status: PocketMatchStatus,
    pub existing_catalog_id: Option<String>,
    pub catalog_candidates: Vec<String>,
    pub aliases: Vec<String>,
}

impl PocketStaticMapDescriptor {
    /// Repository convention: bundled BlueCG catalog display names are
    /// simplified, while `web_name` retains the traditional source text.
    pub fn suggested_display_name(&self) -> String {
        convert(
            &self.web_name,
            ChineseScript::Traditional,
            ChineseScript::Simplified,
        )
    }

    pub fn canonical_catalog_id(&self) -> String {
        self.existing_catalog_id
            .clone()
            .unwrap_or_else(|| format!("bluecg:map/0/{}.dat", self.id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NameLookup {
    pub query: String,
    pub candidates: Vec<PocketStaticMapDescriptor>,
}

impl NameLookup {
    pub fn is_ambiguous(&self) -> bool {
        self.candidates.len() > 1
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogMapReference {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// BlueCG profile bindings only. Other client bindings cannot match a
    /// BlueCG Pocket static map.
    pub bindings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StaticMapMatchDecision {
    pub status: PocketMatchStatus,
    pub relative_path: Option<String>,
    pub existing_catalog_id: Option<String>,
    pub catalog_candidates: Vec<String>,
}

/// Applies the stable matching policy to one static node.
///
/// Numeric IDs and canonical bindings always win. Name matching is considered
/// only when no canonical path is known, and it never fabricates a path: zero,
/// one and several candidates map to unmatched, name-only and ambiguous
/// respectively.
pub fn classify_static_map(
    id: i32,
    web_name: &str,
    canonical_relative_path: Option<&str>,
    catalog: &[CatalogMapReference],
) -> StaticMapMatchDecision {
    let canonical = canonical_relative_path
        .map(normalize_relative_path)
        .filter(|path| !path.is_empty());
    let numeric_entry = catalog.iter().find(|entry| {
        map_graph_id_from_key(&entry.id) == Some(id)
            || entry
                .bindings
                .iter()
                .any(|binding| map_graph_id_from_key(binding) == Some(id))
    });

    if let Some(canonical) = canonical {
        if let Some(entry) = numeric_entry {
            if let Some(binding) = entry
                .bindings
                .iter()
                .find(|binding| normalize_relative_path(binding) == canonical)
            {
                return StaticMapMatchDecision {
                    status: PocketMatchStatus::NumericIdAndExistingBinding,
                    relative_path: Some(binding.clone()),
                    existing_catalog_id: Some(entry.id.clone()),
                    catalog_candidates: Vec::new(),
                };
            }
        }
        if let Some((entry, binding)) = catalog.iter().find_map(|entry| {
            entry
                .bindings
                .iter()
                .find(|binding| normalize_relative_path(binding) == canonical)
                .map(|binding| (entry, binding))
        }) {
            return StaticMapMatchDecision {
                status: PocketMatchStatus::NumericIdAndExistingBinding,
                relative_path: Some(binding.clone()),
                existing_catalog_id: Some(entry.id.clone()),
                catalog_candidates: Vec::new(),
            };
        }
        return StaticMapMatchDecision {
            status: PocketMatchStatus::NumericIdWithNewCanonicalBinding,
            relative_path: Some(
                canonical_relative_path
                    .expect("canonical path was present")
                    .to_owned(),
            ),
            existing_catalog_id: numeric_entry.map(|entry| entry.id.clone()),
            catalog_candidates: Vec::new(),
        };
    }

    if let Some((entry, binding)) =
        numeric_entry.and_then(|entry| entry.bindings.first().map(|binding| (entry, binding)))
    {
        return StaticMapMatchDecision {
            status: PocketMatchStatus::NumericIdAndExistingBinding,
            relative_path: Some(binding.clone()),
            existing_catalog_id: Some(entry.id.clone()),
            catalog_candidates: Vec::new(),
        };
    }

    let target_terms = name_terms(web_name);
    let mut candidates = Vec::new();
    for entry in catalog {
        let matches = std::iter::once(&entry.name)
            .chain(entry.aliases.iter())
            .any(|candidate| {
                name_terms(candidate)
                    .iter()
                    .any(|term| target_terms.contains(term))
            });
        if matches && !candidates.contains(&entry.id) {
            candidates.push(entry.id.clone());
        }
    }
    candidates.sort();
    match candidates.as_slice() {
        [] => StaticMapMatchDecision {
            status: PocketMatchStatus::Unmatched,
            relative_path: None,
            existing_catalog_id: None,
            catalog_candidates: Vec::new(),
        },
        [only] => StaticMapMatchDecision {
            status: PocketMatchStatus::TraditionalToSimplifiedNameOnly,
            relative_path: None,
            existing_catalog_id: Some(only.clone()),
            catalog_candidates: candidates,
        },
        _ => StaticMapMatchDecision {
            status: PocketMatchStatus::AmbiguousNameNotGuessed,
            relative_path: None,
            existing_catalog_id: None,
            catalog_candidates: candidates,
        },
    }
}

/// Offline static directory joined to `WorldMapGraph` at read time.
pub struct StaticMapDirectory {
    records: Vec<StaticMapDirectoryRecord>,
    by_id: HashMap<i32, usize>,
    by_catalog_id: HashMap<String, usize>,
}

impl StaticMapDirectory {
    pub fn bundled() -> &'static Self {
        #[cfg(feature = "bundled-bluecg-static-data")]
        {
            static DIRECTORY: OnceLock<StaticMapDirectory> = OnceLock::new();
            DIRECTORY.get_or_init(|| {
                Self::from_bytes(include_bytes!(
                    "../data/bluecg-static-map-directory.hmmatch"
                ))
                .expect("the compiled BlueCG static map directory is valid")
            })
        }
        #[cfg(not(feature = "bundled-bluecg-static-data"))]
        {
            static DIRECTORY: OnceLock<StaticMapDirectory> = OnceLock::new();
            DIRECTORY.get_or_init(|| {
                Self::from_records(Vec::new()).expect("an empty directory is valid")
            })
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DirectoryError> {
        let records = decode_records(bytes)?;
        Self::from_records(records)
    }

    fn from_records(records: Vec<StaticMapDirectoryRecord>) -> Result<Self, DirectoryError> {
        let mut by_id = HashMap::with_capacity(records.len());
        let mut by_catalog_id = HashMap::new();
        for (index, record) in records.iter().enumerate() {
            if by_id.insert(record.id, index).is_some() {
                return Err(DirectoryError::DuplicateId(record.id));
            }
            let canonical = format!("bluecg:map/0/{}.dat", record.id);
            by_catalog_id.insert(canonical.to_ascii_lowercase(), index);
            if let Some(catalog_id) = record.existing_catalog_id.as_deref() {
                by_catalog_id.insert(catalog_id.to_ascii_lowercase(), index);
            }
        }
        Ok(Self {
            records,
            by_id,
            by_catalog_id,
        })
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn records(&self) -> &[StaticMapDirectoryRecord] {
        &self.records
    }

    pub fn get(&self, id: i32) -> Option<PocketStaticMapDescriptor> {
        let record = self.records.get(*self.by_id.get(&id)?)?;
        descriptor_for(record)
    }

    pub fn get_by_catalog_id(&self, catalog_id: &str) -> Option<PocketStaticMapDescriptor> {
        if let Some(index) = self.by_catalog_id.get(&catalog_id.to_ascii_lowercase()) {
            return self.records.get(*index).and_then(descriptor_for);
        }
        self.get(map_graph_id_from_key(catalog_id)?)
    }

    pub fn entries(&self) -> impl Iterator<Item = PocketStaticMapDescriptor> + '_ {
        self.records.iter().filter_map(descriptor_for)
    }

    /// Returns every numeric-ID candidate. Duplicate names are never collapsed
    /// into one result; callers can inspect `NameLookup::is_ambiguous`.
    pub fn lookup_name(&self, query: &str) -> NameLookup {
        let query_terms = name_terms(query);
        let wildcard = query_terms.iter().all(String::is_empty);
        let mut candidates = Vec::new();
        for record in &self.records {
            let Some(node) = WorldMapGraph::bundled().node(record.id) else {
                continue;
            };
            let mut terms = name_terms(&node.name);
            for alias in &record.aliases {
                terms.extend(name_terms(alias));
            }
            terms.sort();
            terms.dedup();
            let matches = wildcard
                || query_terms
                    .iter()
                    .filter(|term| !term.is_empty())
                    .any(|query| terms.iter().any(|term| term.contains(query)));
            if matches {
                if let Some(descriptor) = descriptor_for(record) {
                    candidates.push(descriptor);
                }
            }
        }
        NameLookup {
            query: query.to_owned(),
            candidates,
        }
    }
}

fn descriptor_for(record: &StaticMapDirectoryRecord) -> Option<PocketStaticMapDescriptor> {
    let node = WorldMapGraph::bundled().node(record.id)?;
    let storage_matches = matches!(
        (record.storage_kind, node.kind),
        (PocketStorageKind::Travel, MapNodeKind::Travel)
            | (PocketStorageKind::PackRoom, MapNodeKind::Room)
            | (PocketStorageKind::PackDirect, MapNodeKind::Direct)
    );
    if !storage_matches {
        return None;
    }
    Some(PocketStaticMapDescriptor {
        id: record.id,
        web_name: node.name.clone(),
        storage_kind: record.storage_kind,
        pack: record.pack.clone(),
        room: (record.storage_kind == PocketStorageKind::PackRoom).then_some(record.id),
        width: node.width,
        height: node.height,
        web_file: record.web_file.clone(),
        relative_path: record.relative_path.clone(),
        match_status: record.match_status,
        existing_catalog_id: record.existing_catalog_id.clone(),
        catalog_candidates: record.catalog_candidates.clone(),
        aliases: record.aliases.clone(),
    })
}

fn name_terms(text: &str) -> Vec<String> {
    let simplified = convert(text, ChineseScript::Traditional, ChineseScript::Simplified);
    let mut terms = vec![normalize_name(text), normalize_name(&simplified)];
    terms.sort();
    terms.dedup();
    terms
}

fn normalize_name(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter(|value| !value.is_whitespace() && !matches!(value, '_' | '-' | '|'))
        .collect()
}

fn normalize_relative_path(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

#[derive(Default)]
pub struct StaticMapDirectoryBuilder {
    records: BTreeMap<i32, StaticMapDirectoryRecord>,
}

impl StaticMapDirectoryBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    pub fn add(&mut self, record: StaticMapDirectoryRecord) -> Result<(), DirectoryError> {
        validate_record(&record)?;
        if self.records.contains_key(&record.id) {
            return Err(DirectoryError::DuplicateId(record.id));
        }
        self.records.insert(record.id, record);
        Ok(())
    }

    pub fn finish(self) -> Result<Vec<u8>, DirectoryError> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        bytes.extend_from_slice(
            &u32::try_from(self.records.len())
                .map_err(|_| DirectoryError::Format("record count exceeds u32".to_owned()))?
                .to_le_bytes(),
        );
        for record in self.records.values() {
            bytes.extend_from_slice(&record.id.to_le_bytes());
            bytes.push(record.storage_kind.code());
            bytes.push(record.match_status.code());
            bytes.extend_from_slice(&0_u16.to_le_bytes());
            write_string(&mut bytes, record.pack.as_deref().unwrap_or(""))?;
            write_string(&mut bytes, &record.web_file)?;
            write_optional_string(&mut bytes, record.relative_path.as_deref())?;
            write_optional_string(&mut bytes, record.existing_catalog_id.as_deref())?;
            write_string_list(&mut bytes, &record.catalog_candidates)?;
            write_string_list(&mut bytes, &record.aliases)?;
        }
        Ok(bytes)
    }
}

fn validate_record(record: &StaticMapDirectoryRecord) -> Result<(), DirectoryError> {
    if record.id < 0 {
        return Err(DirectoryError::Format("negative map id".to_owned()));
    }
    if record.web_file.trim().is_empty() {
        return Err(DirectoryError::Format(format!(
            "map {} has an empty web file",
            record.id
        )));
    }
    if record.storage_kind == PocketStorageKind::PackRoom && record.pack.is_none() {
        return Err(DirectoryError::Format(format!(
            "pack room {} has no pack",
            record.id
        )));
    }
    let has_path = record
        .relative_path
        .as_deref()
        .is_some_and(|path| !path.trim().is_empty());
    if record.match_status.has_binding() != has_path {
        return Err(DirectoryError::Format(format!(
            "map {} status {} disagrees with relative_path",
            record.id, record.match_status
        )));
    }
    match record.match_status {
        PocketMatchStatus::AmbiguousNameNotGuessed if record.catalog_candidates.len() < 2 => {
            return Err(DirectoryError::Format(format!(
                "ambiguous map {} has fewer than two candidates",
                record.id
            )));
        }
        PocketMatchStatus::TraditionalToSimplifiedNameOnly
            if record.existing_catalog_id.is_none() =>
        {
            return Err(DirectoryError::Format(format!(
                "name-only map {} has no catalog candidate",
                record.id
            )));
        }
        PocketMatchStatus::Unmatched
            if record.existing_catalog_id.is_some() || !record.catalog_candidates.is_empty() =>
        {
            return Err(DirectoryError::Format(format!(
                "unmatched map {} contains catalog candidates",
                record.id
            )));
        }
        _ => {}
    }
    Ok(())
}

fn write_string(bytes: &mut Vec<u8>, value: &str) -> Result<(), DirectoryError> {
    let len = u16::try_from(value.len())
        .ok()
        .filter(|len| *len != NO_STRING)
        .ok_or_else(|| DirectoryError::Format("string exceeds table limit".to_owned()))?;
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

fn write_optional_string(bytes: &mut Vec<u8>, value: Option<&str>) -> Result<(), DirectoryError> {
    match value {
        Some(value) => write_string(bytes, value),
        None => {
            bytes.extend_from_slice(&NO_STRING.to_le_bytes());
            Ok(())
        }
    }
}

fn write_string_list(bytes: &mut Vec<u8>, values: &[String]) -> Result<(), DirectoryError> {
    let len = u16::try_from(values.len())
        .map_err(|_| DirectoryError::Format("string list exceeds table limit".to_owned()))?;
    bytes.extend_from_slice(&len.to_le_bytes());
    for value in values {
        write_string(bytes, value)?;
    }
    Ok(())
}

fn decode_records(bytes: &[u8]) -> Result<Vec<StaticMapDirectoryRecord>, DirectoryError> {
    if bytes.len() < HEADER_LEN || &bytes[..8] != MAGIC {
        return Err(DirectoryError::Format(
            "header or magic is invalid".to_owned(),
        ));
    }
    if read_u32(bytes, 8) != Some(FORMAT_VERSION) {
        return Err(DirectoryError::Format(
            "format version is unsupported".to_owned(),
        ));
    }
    let count = read_u32(bytes, 12)
        .ok_or_else(|| DirectoryError::Format("record count is missing".to_owned()))?
        as usize;
    let mut cursor = HEADER_LEN;
    let mut records = Vec::with_capacity(count.min(65_536));
    for _ in 0..count {
        let id = take_i32(bytes, &mut cursor)?;
        if id < 0 {
            return Err(DirectoryError::Format("negative map id".to_owned()));
        }
        let kind = take_u8(bytes, &mut cursor)?;
        let storage_kind = PocketStorageKind::from_code(kind)
            .ok_or_else(|| DirectoryError::Format("unknown storage kind".to_owned()))?;
        let status_code = take_u8(bytes, &mut cursor)?;
        let match_status = PocketMatchStatus::from_code(status_code)
            .ok_or_else(|| DirectoryError::Format("unknown match status".to_owned()))?;
        if take_u16(bytes, &mut cursor)? != 0 {
            return Err(DirectoryError::Format(
                "reserved field is non-zero".to_owned(),
            ));
        }
        let pack = take_string(bytes, &mut cursor)?;
        let web_file = take_string(bytes, &mut cursor)?;
        let relative_path = take_optional_string(bytes, &mut cursor)?;
        let existing_catalog_id = take_optional_string(bytes, &mut cursor)?;
        let catalog_candidates = take_string_list(bytes, &mut cursor)?;
        let aliases = take_string_list(bytes, &mut cursor)?;
        let record = StaticMapDirectoryRecord {
            id,
            storage_kind,
            pack: (!pack.is_empty()).then_some(pack),
            web_file,
            relative_path,
            match_status,
            existing_catalog_id,
            catalog_candidates,
            aliases,
        };
        validate_record(&record)?;
        records.push(record);
    }
    if cursor != bytes.len() {
        return Err(DirectoryError::Format("trailing bytes in table".to_owned()));
    }
    records.sort_by_key(|record| record.id);
    Ok(records)
}

fn take<'a>(bytes: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], DirectoryError> {
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| DirectoryError::Format("field length overflowed".to_owned()))?;
    let value = bytes
        .get(*cursor..end)
        .ok_or_else(|| DirectoryError::Format("table is truncated".to_owned()))?;
    *cursor = end;
    Ok(value)
}

fn take_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8, DirectoryError> {
    Ok(take(bytes, cursor, 1)?[0])
}

fn take_u16(bytes: &[u8], cursor: &mut usize) -> Result<u16, DirectoryError> {
    let value = take(bytes, cursor, 2)?;
    Ok(u16::from_le_bytes([value[0], value[1]]))
}

fn take_i32(bytes: &[u8], cursor: &mut usize) -> Result<i32, DirectoryError> {
    let value = take(bytes, cursor, 4)?;
    Ok(i32::from_le_bytes(value.try_into().unwrap()))
}

fn take_string(bytes: &[u8], cursor: &mut usize) -> Result<String, DirectoryError> {
    let len = take_u16(bytes, cursor)?;
    if len == NO_STRING {
        return Err(DirectoryError::Format(
            "required string uses the absent sentinel".to_owned(),
        ));
    }
    let value = take(bytes, cursor, len as usize)?;
    std::str::from_utf8(value)
        .map(str::to_owned)
        .map_err(|_| DirectoryError::Format("string is not UTF-8".to_owned()))
}

fn take_optional_string(
    bytes: &[u8],
    cursor: &mut usize,
) -> Result<Option<String>, DirectoryError> {
    let len = take_u16(bytes, cursor)?;
    if len == NO_STRING {
        return Ok(None);
    }
    let value = take(bytes, cursor, len as usize)?;
    std::str::from_utf8(value)
        .map(|value| Some(value.to_owned()))
        .map_err(|_| DirectoryError::Format("string is not UTF-8".to_owned()))
}

fn take_string_list(bytes: &[u8], cursor: &mut usize) -> Result<Vec<String>, DirectoryError> {
    let count = take_u16(bytes, cursor)? as usize;
    let mut values = Vec::with_capacity(count.min(1024));
    for _ in 0..count {
        values.push(take_string(bytes, cursor)?);
    }
    Ok(values)
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        bytes.get(offset..offset + 4)?.try_into().ok()?,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryError {
    DuplicateId(i32),
    Format(String),
}

impl fmt::Display for DirectoryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateId(id) => write!(formatter, "duplicate static map id {id}"),
            Self::Format(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for DirectoryError {}
