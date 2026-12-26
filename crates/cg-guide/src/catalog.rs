use cg_core::chinese::{convert, ui_text, ChineseScript};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub const BLUECG_PROFILE: &str = "bluecg";
pub const MAINLAND_CLASSIC_PROFILE: &str = "mainland-classic-3000";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapBinding {
    pub profile: String,
    pub relative_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapEntry {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub bindings: Vec<MapBinding>,
}

impl MapEntry {
    pub fn display_name(&self, script: ChineseScript) -> String {
        ui_text(&self.name, script)
    }

    pub fn binding_for_profile(&self, profile: &str) -> Option<&str> {
        self.bindings
            .iter()
            .find(|binding| binding.profile.eq_ignore_ascii_case(profile))
            .map(|binding| binding.relative_path.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct MapCatalog {
    schema_version: u32,
    profile: String,
    entries: Vec<MapEntry>,
    id_index: HashMap<String, usize>,
    path_index: HashMap<String, usize>,
}

#[derive(Deserialize)]
struct MapCatalogFile {
    schema_version: u32,
    profile: String,
    maps: Vec<MapEntry>,
}

#[derive(Deserialize)]
struct MapExtrasFile {
    maps: Vec<MapEntry>,
}

impl MapCatalog {
    #[cfg(feature = "bundled-bluecg-guides")]
    pub fn bundled() -> Result<Self, serde_json::Error> {
        let mut catalog = Self::from_json(include_str!("../data/bluecg_maps.json"))?;
        for source in [
            include_str!("../data/bluecg_wiki_maps.json"),
            include_str!("../data/gmsv_maps.json"),
        ] {
            let extra: MapExtrasFile = serde_json::from_str(source)?;
            for entry in extra.maps {
                if !catalog
                    .entries
                    .iter()
                    .any(|existing| existing.id == entry.id)
                {
                    catalog.entries.push(entry);
                }
            }
        }
        catalog.rebuild_indexes();
        Ok(catalog)
    }

    #[cfg(not(feature = "bundled-bluecg-guides"))]
    pub fn bundled() -> Result<Self, serde_json::Error> {
        Self::from_json(r#"{"schema_version":1,"profile":"bluecg","maps":[]}"#)
    }

    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        let file: MapCatalogFile = serde_json::from_str(text)?;
        let mut catalog = Self {
            schema_version: file.schema_version,
            profile: file.profile,
            entries: file.maps,
            id_index: HashMap::new(),
            path_index: HashMap::new(),
        };
        catalog.rebuild_indexes();
        Ok(catalog)
    }

    /// The mainland 3.0 client only ships map files. Its searchable library is
    /// built from the neutral local asset scan plus the classic official names
    /// already carried by the GMSV name table.
    #[cfg(feature = "bundled-mainland-classic-guides")]
    pub fn mainland_classic_bundled() -> Result<Self, serde_json::Error> {
        let extras: MapExtrasFile = serde_json::from_str(include_str!("../data/gmsv_maps.json"))?;
        let mut catalog = Self {
            schema_version: 1,
            profile: MAINLAND_CLASSIC_PROFILE.to_owned(),
            entries: Vec::new(),
            id_index: HashMap::new(),
            path_index: HashMap::new(),
        };
        for mut entry in extras.maps {
            if let Some(suffix) = entry.id.strip_prefix("bluecg:") {
                entry.id = format!("{MAINLAND_CLASSIC_PROFILE}:{suffix}");
            }
            entry.bindings.retain(|binding| {
                binding.profile.eq_ignore_ascii_case(BLUECG_PROFILE)
                    || binding
                        .profile
                        .eq_ignore_ascii_case(MAINLAND_CLASSIC_PROFILE)
            });
            for binding in &mut entry.bindings {
                binding.profile = MAINLAND_CLASSIC_PROFILE.to_owned();
            }
            if entry.category.is_empty() {
                entry.category = "经典地图".to_owned();
            }
            catalog.entries.push(entry);
        }
        catalog.rebuild_indexes();

        // Hand-reviewed classic bindings (including gathering maps whose
        // fixed-map IDs differ from later BlueCG tables) take precedence over
        // the bulk GMSV import while keeping the old name as a search alias.
        let curated = Self::from_json(include_str!("../data/mainland_classic_maps.json"))?;
        for mut entry in curated.entries {
            if let Some(index) = catalog.id_index.get(&entry.id).copied() {
                let existing = &catalog.entries[index];
                for alias in
                    std::iter::once(existing.name.clone()).chain(existing.aliases.iter().cloned())
                {
                    if alias != entry.name && !entry.aliases.contains(&alias) {
                        entry.aliases.push(alias);
                    }
                }
                if entry.category.is_empty() {
                    entry.category = existing.category.clone();
                }
                if entry.region.is_empty() {
                    entry.region = existing.region.clone();
                }
                catalog.entries[index] = entry;
            } else {
                catalog.insert_indexed(entry);
            }
        }
        catalog.rebuild_indexes();
        Ok(catalog)
    }

    #[cfg(not(feature = "bundled-mainland-classic-guides"))]
    pub fn mainland_classic_bundled() -> Result<Self, serde_json::Error> {
        Self::from_json(r#"{"schema_version":1,"profile":"mainland-classic-3000","maps":[]}"#)
    }

    pub fn bundled_for_profile(profile: &str) -> Result<Self, serde_json::Error> {
        if profile.eq_ignore_ascii_case(MAINLAND_CLASSIC_PROFILE) {
            Self::mainland_classic_bundled()
        } else {
            Self::bundled()
        }
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn entries(&self) -> &[MapEntry] {
        &self.entries
    }

    pub fn entry(&self, id: &str) -> Option<&MapEntry> {
        self.id_index
            .get(id)
            .and_then(|index| self.entries.get(*index))
    }

    pub fn path_for(&self, id: &str) -> Option<Option<&str>> {
        self.entry(id)
            .map(|entry| entry.binding_for_profile(&self.profile))
    }

    pub fn map_id_for_path(&self, relative_path: &Path) -> Option<&str> {
        let wanted = normalize_path(&relative_path.to_string_lossy());
        self.path_index
            .get(&wanted)
            .and_then(|index| self.entries.get(*index))
            .map(|entry| entry.id.as_str())
    }

    pub fn search(&self, query: &str) -> Vec<&MapEntry> {
        let query = query.trim();
        if query.is_empty() {
            return self.entries.iter().collect();
        }
        let query_terms = search_variants(query);
        let mut matches: Vec<(u8, &MapEntry)> = self
            .entries
            .iter()
            .filter_map(|entry| {
                let mut terms = Vec::new();
                terms.extend(search_variants(&entry.name));
                terms.extend(search_variants(&entry.id));
                terms.extend(search_variants(&entry.category));
                terms.extend(search_variants(&entry.region));
                for alias in &entry.aliases {
                    terms.extend(search_variants(alias));
                }
                for binding in &entry.bindings {
                    terms.extend(search_variants(&binding.relative_path));
                }
                let rank = query_terms
                    .iter()
                    .flat_map(|query| {
                        terms.iter().map(move |term| {
                            if term == query {
                                0
                            } else if term.starts_with(query) {
                                1
                            } else if term.contains(query) {
                                2
                            } else {
                                3
                            }
                        })
                    })
                    .min()?;
                (rank < 3).then_some((rank, entry))
            })
            .collect();
        matches.sort_by(|left, right| {
            (left.0, &left.1.name, &left.1.id).cmp(&(right.0, &right.1.name, &right.1.id))
        });
        matches.into_iter().map(|(_, entry)| entry).collect()
    }

    pub fn with_learned(&self, learned: &LearnedMapStore) -> Self {
        let mut merged = self.clone();
        for learned_entry in learned.entries() {
            // 动态路径并不等于随机迷宫：不少常驻特殊地图也存放在 map\1\...
            // 运行时只展示楼层 0 的地图以免目录膨胀，但用户明确导入的全量包
            // 必须全部可查、可打开。
            if !is_fixed_runtime_path(&learned_entry.relative_path) && !learned_entry.imported {
                continue;
            }
            let normalized = normalize_path(&learned_entry.relative_path);
            if let Some(index) = merged.path_index.get(&normalized).copied() {
                if learned_entry.runtime_confirmed && !learned_entry.name.trim().is_empty() {
                    let confirmed_name = convert(
                        learned_entry.name.trim(),
                        ChineseScript::Traditional,
                        ChineseScript::Simplified,
                    );
                    let entry = &mut merged.entries[index];
                    if entry.name != confirmed_name {
                        let previous_name = entry.name.clone();
                        if !entry.aliases.contains(&previous_name) {
                            entry.aliases.push(previous_name);
                        }
                        entry.name = confirmed_name;
                    }
                    let original_name = learned_entry.name.trim().to_owned();
                    if original_name != entry.name && !entry.aliases.contains(&original_name) {
                        entry.aliases.push(original_name);
                    }
                }
                continue;
            }
            let entry = MapEntry {
                id: if merged.profile.eq_ignore_ascii_case(BLUECG_PROFILE) {
                    format!("learned:{normalized}")
                } else {
                    format!(
                        "{}:learned:{}",
                        merged.profile,
                        normalized.replace('\\', "/")
                    )
                },
                name: convert(
                    &learned_entry.name,
                    ChineseScript::Traditional,
                    ChineseScript::Simplified,
                ),
                aliases: vec![learned_entry.name.clone()],
                category: if learned_entry.imported {
                    "已导入地图".to_owned()
                } else {
                    "已识别地图".to_owned()
                },
                region: String::new(),
                bindings: vec![MapBinding {
                    profile: merged.profile.clone(),
                    relative_path: learned_entry.relative_path.clone(),
                }],
            };
            merged.insert_indexed(entry);
        }
        merged
    }

    /// Adds an entry to this catalog and its indexes. Existing identities are
    /// left untouched, so a base name pack always wins over a generated
    /// filename placeholder.
    pub fn add_entry(&mut self, entry: MapEntry) -> bool {
        if self.id_index.contains_key(&entry.id)
            || entry.bindings.iter().any(|binding| {
                binding.profile.eq_ignore_ascii_case(&self.profile)
                    && self
                        .path_index
                        .contains_key(&normalize_path(&binding.relative_path))
            })
        {
            return false;
        }
        self.insert_indexed(entry);
        true
    }

    /// Adds a search alias without replacing the audited display name or any
    /// other metadata on an existing identity.
    pub fn add_alias(&mut self, id: &str, alias: &str) -> bool {
        let Some(index) = self.id_index.get(id).copied() else {
            return false;
        };
        let alias = alias.trim();
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        if alias.is_empty() || alias == entry.name || entry.aliases.iter().any(|item| item == alias)
        {
            return false;
        }
        entry.aliases.push(alias.to_owned());
        true
    }

    /// Adds a missing client binding to an existing identity. A path already
    /// owned by another entry is never reassigned.
    pub fn add_binding(&mut self, id: &str, profile: &str, relative_path: &str) -> bool {
        let Some(index) = self.id_index.get(id).copied() else {
            return false;
        };
        let normalized = normalize_path(relative_path);
        if relative_path.trim().is_empty()
            || self.entries.get(index).is_some_and(|entry| {
                entry.bindings.iter().any(|binding| {
                    binding.profile.eq_ignore_ascii_case(profile)
                        && normalize_path(&binding.relative_path) == normalized
                })
            })
            || self
                .path_index
                .get(&normalized)
                .is_some_and(|existing| *existing != index)
        {
            return false;
        }
        let Some(entry) = self.entries.get_mut(index) else {
            return false;
        };
        entry.bindings.push(MapBinding {
            profile: profile.to_owned(),
            relative_path: relative_path.to_owned(),
        });
        self.path_index.insert(normalized, index);
        true
    }

    /// Rebuilds both indexes after the caller filters a catalog to an installed
    /// asset set.
    pub fn retain_entries(&mut self, predicate: impl FnMut(&MapEntry) -> bool) {
        self.entries.retain(predicate);
        self.rebuild_indexes();
    }

    fn rebuild_indexes(&mut self) {
        self.id_index.clear();
        self.path_index.clear();
        for (index, entry) in self.entries.iter().enumerate() {
            self.id_index.entry(entry.id.clone()).or_insert(index);
            for binding in &entry.bindings {
                if binding.profile.eq_ignore_ascii_case(&self.profile) {
                    self.path_index
                        .entry(normalize_path(&binding.relative_path))
                        .or_insert(index);
                }
            }
        }
    }

    fn insert_indexed(&mut self, entry: MapEntry) {
        let index = self.entries.len();
        self.id_index.entry(entry.id.clone()).or_insert(index);
        for binding in &entry.bindings {
            if binding.profile.eq_ignore_ascii_case(&self.profile) {
                self.path_index
                    .entry(normalize_path(&binding.relative_path))
                    .or_insert(index);
            }
        }
        self.entries.push(entry);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnedMap {
    pub relative_path: String,
    pub name: String,
    pub learned_at: i64,
    #[serde(default)]
    pub first_seen_at: i64,
    #[serde(default)]
    pub last_seen_at: i64,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default)]
    pub file_size: Option<u64>,
    #[serde(default)]
    pub imported: bool,
    /// True only when the name was observed from the running BlueCG client.
    /// Imported package names and automatic `地图 <id>` placeholders are not
    /// authoritative enough to overwrite a bundled or hand-reviewed name.
    #[serde(default)]
    pub runtime_confirmed: bool,
}

#[derive(Clone, Debug)]
pub struct LearnedMapStore {
    path: PathBuf,
    entries: Vec<LearnedMap>,
}

#[derive(Default, Serialize, Deserialize)]
struct LearnedMapFile {
    schema_version: u32,
    maps: Vec<LearnedMap>,
}

impl LearnedMapStore {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let file = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<LearnedMapFile>(&text).ok())
            .filter(|file| file.schema_version == 1)
            .unwrap_or_default();
        Self {
            path,
            entries: file
                .maps
                .into_iter()
                .map(|mut entry| {
                    // Entries written by older versions without this field were
                    // runtime observations unless they had been marked imported.
                    if !entry.imported {
                        entry.runtime_confirmed = true;
                    }
                    entry
                })
                .collect(),
        }
    }

    pub fn empty(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            entries: Vec::new(),
        }
    }

    pub fn entries(&self) -> &[LearnedMap] {
        &self.entries
    }

    pub fn learn(&mut self, relative_path: &str, name: &str, learned_at: i64) -> bool {
        self.observe(relative_path, name, learned_at, None)
    }

    pub fn observe(
        &mut self,
        relative_path: &str,
        name: &str,
        observed_at: i64,
        map_info: Option<(i32, i32, u64)>,
    ) -> bool {
        self.observe_with_origin(relative_path, name, observed_at, map_info, true)
    }

    pub fn observe_imported(
        &mut self,
        relative_path: &str,
        name: &str,
        observed_at: i64,
        map_info: Option<(i32, i32, u64)>,
    ) -> bool {
        self.observe_with_origin(relative_path, name, observed_at, map_info, false)
    }

    fn observe_with_origin(
        &mut self,
        relative_path: &str,
        name: &str,
        observed_at: i64,
        map_info: Option<(i32, i32, u64)>,
        runtime_confirmed: bool,
    ) -> bool {
        if !is_runtime_map_path(relative_path) || name.trim().is_empty() {
            return false;
        }
        let normalized = normalize_path(relative_path);
        let name = name.trim();
        let (width, height, file_size) = match map_info {
            Some((width, height, file_size)) => (Some(width), Some(height), Some(file_size)),
            None => (None, None, None),
        };
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|entry| normalize_path(&entry.relative_path) == normalized)
        {
            let mut changed = false;
            if existing.first_seen_at == 0 {
                existing.first_seen_at = observed_at;
                changed = true;
            }
            if existing.last_seen_at == 0
                || observed_at.saturating_sub(existing.last_seen_at) >= 3600
            {
                existing.last_seen_at = observed_at;
                changed = true;
            }
            if runtime_confirmed && !existing.runtime_confirmed {
                existing.runtime_confirmed = true;
                changed = true;
            }
            // A name observed from the running client wins.  Imported names
            // may fill an unknown map or an unconfirmed legacy entry, but must
            // not replace a client-confirmed or curated name.
            if existing.name != name && (runtime_confirmed || !existing.runtime_confirmed) {
                existing.name = name.to_owned();
                existing.learned_at = observed_at;
                changed = true;
            }
            if width.is_some()
                && (existing.width, existing.height, existing.file_size)
                    != (width, height, file_size)
            {
                existing.width = width;
                existing.height = height;
                existing.file_size = file_size;
                changed = true;
            }
            return changed;
        }
        self.entries.push(LearnedMap {
            relative_path: relative_path.replace('/', "\\"),
            name: name.to_owned(),
            learned_at: observed_at,
            first_seen_at: observed_at,
            last_seen_at: observed_at,
            width,
            height,
            file_size,
            imported: false,
            runtime_confirmed,
        });
        true
    }

    /// 标记地图来自用户明确导入的地图包。与运行时路过的随机地图不同，
    /// 导入的全量包需要完整进入地图库，不能按路径启发式再次过滤。
    pub fn mark_imported(&mut self, relative_path: &str) -> bool {
        let normalized = normalize_path(relative_path);
        let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| normalize_path(&entry.relative_path) == normalized)
        else {
            return false;
        };
        if entry.imported {
            return false;
        }
        entry.imported = true;
        true
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = LearnedMapFile {
            schema_version: 1,
            maps: self.entries.clone(),
        };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let temp = self.path.with_extension("json.tmp");
        let mut output = fs::File::create(&temp)?;
        output.write_all(text.as_bytes())?;
        output.sync_all()?;
        drop(output);
        fs::rename(temp, &self.path)
    }
}

fn is_fixed_runtime_path(path: &str) -> bool {
    let path = normalize_path(path);
    let mut parts = path.split('\\');
    parts.next() == Some("map")
        && parts.next() == Some("0")
        && parts.next().is_some_and(|file| {
            file.strip_suffix(".dat")
                .is_some_and(|id| !id.is_empty() && id.chars().all(|value| value.is_ascii_digit()))
        })
        && parts.next().is_none()
}

pub fn is_fixed_map_path(path: &str) -> bool {
    is_fixed_runtime_path(path)
}

pub fn is_runtime_map_path(path: &str) -> bool {
    let path = normalize_path(path);
    let parts: Vec<&str> = path.split('\\').collect();
    if parts.len() < 3 || parts.first() != Some(&"map") {
        return false;
    }
    let Some(file) = parts.last() else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".dat") else {
        return false;
    };
    !stem.is_empty()
        && parts[1..]
            .iter()
            .all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.contains(':'))
}

fn normalize_path(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_start_matches(".\\")
        .to_ascii_lowercase()
}

fn normalize_term(text: &str) -> String {
    text.trim()
        .to_lowercase()
        .chars()
        .filter(|value| !value.is_whitespace() && !matches!(value, '_' | '-' | '|'))
        .collect()
}

fn search_variants(text: &str) -> Vec<String> {
    let simplified = convert(text, ChineseScript::Traditional, ChineseScript::Simplified);
    let mut result = vec![normalize_term(text), normalize_term(&simplified)];
    result.sort();
    result.dedup();
    result
}
