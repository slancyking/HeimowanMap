use cg_core::Cell;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

pub const PERSONAL_SCHEME_ID: &str = "personal";
const SCHEMA_VERSION: u32 = 4;
const MAX_SCHEME_NAME_CHARS: usize = 80;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Npc,
    Gathering,
    LevelOneMonster,
    SpecialEvent,
    Location,
}

impl AnnotationKind {
    pub const ALL: [Self; 5] = [
        Self::Npc,
        Self::Gathering,
        Self::LevelOneMonster,
        Self::SpecialEvent,
        Self::Location,
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationSchemeOrigin {
    #[default]
    Local,
    Personal,
    Imported,
}

fn personal_scheme_id() -> String {
    PERSONAL_SCHEME_ID.to_owned()
}

fn scheme_enabled_by_default() -> bool {
    true
}

fn map_active_by_default() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapAnnotation {
    pub id: String,
    /// Kept in memory for fast ownership checks; the serialized hierarchy owns it through
    /// `AnnotationScheme.maps`.
    #[serde(default = "personal_scheme_id", skip_serializing)]
    pub scheme_id: String,
    pub map_key: String,
    pub kind: AnnotationKind,
    pub cell: Cell,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// One map contained by a scheme. Hiding a child is independent from enabling/disabling the
/// whole scheme, so a multi-map scheme can remain loaded while one noisy map is muted.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationSchemeMap {
    #[serde(default = "map_active_by_default")]
    pub active: bool,
    #[serde(default)]
    pub annotations: Vec<MapAnnotation>,
    #[serde(default)]
    pub routes: Vec<MapRoute>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteDirection {
    #[default]
    None,
    Forward,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RouteStyle {
    #[default]
    Recommended,
    Alternative,
    Danger,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapRoute {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub waypoints: Vec<Cell>,
    #[serde(default)]
    pub direction: RouteDirection,
    #[serde(default)]
    pub style: RouteStyle,
    #[serde(default = "map_active_by_default")]
    pub visible: bool,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

/// Top-level marker package. A scheme owns its maps, and each map owns its markers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnnotationScheme {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub origin: AnnotationSchemeOrigin,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default = "scheme_enabled_by_default")]
    pub enabled: bool,
    /// Normalized map key -> child map and its markers.
    #[serde(default)]
    pub maps: BTreeMap<String, AnnotationSchemeMap>,
}

impl AnnotationScheme {
    pub fn annotation_count(&self) -> usize {
        self.maps.values().map(|map| map.annotations.len()).sum()
    }

    pub fn map_count(&self) -> usize {
        self.maps.len()
    }

    pub fn annotations_on_map(&self, map_key: &str) -> Option<&Vec<MapAnnotation>> {
        self.maps
            .get(&normalize_map_key(map_key))
            .map(|map| &map.annotations)
    }
}

#[derive(Clone, Debug)]
pub struct AnnotationStore {
    path: PathBuf,
    schemes: Vec<AnnotationScheme>,
}

#[derive(Serialize, Deserialize)]
struct AnnotationFile {
    schema_version: u32,
    schemes: Vec<AnnotationScheme>,
}

/// Version 1/2 kept annotations at the top level and a map -> scheme visibility map.
#[derive(Default, Deserialize)]
struct LegacyAnnotationFile {
    #[serde(default)]
    schemes: Vec<AnnotationScheme>,
    #[serde(default)]
    annotations: Vec<MapAnnotation>,
    #[serde(default)]
    visibility: BTreeMap<String, BTreeMap<String, bool>>,
}

impl AnnotationStore {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let Some(text) = fs::read_to_string(&path).ok() else {
            return Self::empty(path);
        };
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
            return Self::empty(path);
        };
        let version = value
            .get("schema_version")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or_default() as u32;
        if version == SCHEMA_VERSION {
            let Ok(mut file) = serde_json::from_value::<AnnotationFile>(value) else {
                return Self::empty(path);
            };
            let mut store = Self {
                path,
                schemes: std::mem::take(&mut file.schemes),
            };
            store.ensure_personal_scheme();
            store.rebind_annotation_owners();
            return store;
        }
        if (1..SCHEMA_VERSION).contains(&version) {
            let Ok(legacy) = serde_json::from_value::<LegacyAnnotationFile>(value) else {
                return Self::empty(path);
            };
            return Self::from_legacy(path, legacy);
        }
        Self::empty(path)
    }

    pub fn empty(path: impl Into<PathBuf>) -> Self {
        let mut store = Self {
            path: path.into(),
            schemes: Vec::new(),
        };
        store.ensure_personal_scheme();
        store
    }

    fn from_legacy(path: PathBuf, mut legacy: LegacyAnnotationFile) -> Self {
        let mut store = Self {
            path,
            schemes: std::mem::take(&mut legacy.schemes),
        };
        store.ensure_personal_scheme();
        let mut known_ids = HashSet::new();
        for annotation in legacy.annotations {
            if !known_ids.insert(annotation.id.clone()) {
                continue;
            }
            let Some(index) = store
                .schemes
                .iter()
                .position(|scheme| scheme.id == annotation.scheme_id)
            else {
                continue;
            };
            let normalized = normalize_map_key(&annotation.map_key);
            let scheme = &mut store.schemes[index];
            let default_active = scheme.origin != AnnotationSchemeOrigin::Imported;
            let active = legacy
                .visibility
                .get(&normalized)
                .and_then(|entries| entries.get(&annotation.scheme_id))
                .copied()
                .unwrap_or(default_active);
            scheme
                .maps
                .entry(normalized)
                .or_insert_with(|| AnnotationSchemeMap {
                    active,
                    annotations: Vec::new(),
                    routes: Vec::new(),
                })
                .annotations
                .push(annotation);
        }
        // Version 2 encoded import activation as an explicit true entry.
        for scheme in &mut store.schemes {
            scheme.enabled = true;
            for (map_key, map) in &mut scheme.maps {
                if scheme.origin == AnnotationSchemeOrigin::Imported {
                    map.active = legacy
                        .visibility
                        .get(map_key)
                        .and_then(|entries| entries.get(&scheme.id))
                        .copied()
                        .unwrap_or(false);
                } else if let Some(active) = legacy
                    .visibility
                    .get(map_key)
                    .and_then(|entries| entries.get(&scheme.id))
                {
                    map.active = *active;
                }
            }
        }
        store.rebind_annotation_owners();
        store
    }

    fn ensure_personal_scheme(&mut self) {
        if !self
            .schemes
            .iter()
            .any(|scheme| scheme.id == PERSONAL_SCHEME_ID)
        {
            self.schemes.insert(
                0,
                AnnotationScheme {
                    id: PERSONAL_SCHEME_ID.to_owned(),
                    name: "我的标注".to_owned(),
                    origin: AnnotationSchemeOrigin::Personal,
                    created_at: 0,
                    enabled: true,
                    maps: BTreeMap::new(),
                },
            );
        }
        self.schemes.retain(|scheme| !scheme.id.trim().is_empty());
        for scheme in &mut self.schemes {
            scheme.maps.retain(|map_key, _| !map_key.trim().is_empty());
        }
    }

    fn rebind_annotation_owners(&mut self) {
        let mut ids = HashSet::new();
        for scheme in &mut self.schemes {
            for (map_key, map) in &mut scheme.maps {
                map.annotations.retain_mut(|annotation| {
                    if !ids.insert(annotation.id.clone()) || annotation.name.trim().is_empty() {
                        return false;
                    }
                    annotation.scheme_id = scheme.id.clone();
                    annotation.map_key = map_key.clone();
                    true
                });
            }
        }
    }

    pub fn schemes(&self) -> &[AnnotationScheme] {
        &self.schemes
    }

    pub fn scheme(&self, id: &str) -> Option<&AnnotationScheme> {
        self.schemes.iter().find(|scheme| scheme.id == id)
    }

    pub fn create_scheme(
        &mut self,
        name: &str,
        origin: AnnotationSchemeOrigin,
        created_at: i64,
    ) -> Result<String, &'static str> {
        let name = name.trim();
        if name.is_empty() {
            return Err("方案名称不能为空");
        }
        if name.chars().count() > MAX_SCHEME_NAME_CHARS {
            return Err("方案名称过长");
        }
        if origin == AnnotationSchemeOrigin::Personal {
            return Err("不能新建个人方案");
        }
        if self
            .schemes
            .iter()
            .any(|scheme| names_equal(&scheme.name, name))
        {
            return Err("已有同名方案");
        }
        let mut suffix = self.schemes.len() + 1;
        let id = loop {
            let candidate = format!("scheme:{created_at}:{suffix}");
            if self.scheme(&candidate).is_none() {
                break candidate;
            }
            suffix += 1;
        };
        self.schemes.push(AnnotationScheme {
            id: id.clone(),
            name: name.to_owned(),
            origin,
            created_at,
            enabled: true,
            maps: BTreeMap::new(),
        });
        Ok(id)
    }

    pub fn available_scheme_name(&self, requested: &str) -> String {
        let requested = requested.trim();
        if !self
            .schemes
            .iter()
            .any(|scheme| names_equal(&scheme.name, requested))
        {
            return requested.to_owned();
        }
        for number in 2.. {
            let suffix = format!(" ({number})");
            let budget = MAX_SCHEME_NAME_CHARS.saturating_sub(suffix.chars().count());
            let base: String = requested.chars().take(budget).collect();
            let candidate = format!("{}{}", base.trim_end(), suffix);
            if !self
                .schemes
                .iter()
                .any(|scheme| names_equal(&scheme.name, &candidate))
            {
                return candidate;
            }
        }
        unreachable!("an unused suffix always exists")
    }

    pub fn rename_scheme(&mut self, id: &str, name: &str) -> Result<(), &'static str> {
        if id == PERSONAL_SCHEME_ID {
            return Err("个人方案不能重命名");
        }
        let name = name.trim();
        if name.is_empty() {
            return Err("方案名称不能为空");
        }
        if name.chars().count() > MAX_SCHEME_NAME_CHARS {
            return Err("方案名称过长");
        }
        if self
            .schemes
            .iter()
            .any(|scheme| scheme.id != id && names_equal(&scheme.name, name))
        {
            return Err("已有同名方案");
        }
        let scheme = self
            .schemes
            .iter_mut()
            .find(|scheme| scheme.id == id)
            .ok_or("方案不存在")?;
        scheme.name = name.to_owned();
        Ok(())
    }

    pub fn delete_scheme(&mut self, id: &str) -> Result<(), &'static str> {
        if id == PERSONAL_SCHEME_ID {
            return Err("个人方案不能删除");
        }
        let before = self.schemes.len();
        self.schemes.retain(|scheme| scheme.id != id);
        (self.schemes.len() != before)
            .then_some(())
            .ok_or("方案不存在")
    }

    pub fn all(&self) -> Vec<&MapAnnotation> {
        self.schemes
            .iter()
            .flat_map(|scheme| scheme.maps.values())
            .flat_map(|map| &map.annotations)
            .collect()
    }

    pub fn get(&self, id: &str) -> Option<&MapAnnotation> {
        self.schemes
            .iter()
            .flat_map(|scheme| scheme.maps.values())
            .flat_map(|map| &map.annotations)
            .find(|annotation| annotation.id == id)
    }

    pub fn for_scheme(&self, scheme_id: &str) -> Vec<&MapAnnotation> {
        self.scheme(scheme_id)
            .map(|scheme| {
                scheme
                    .maps
                    .values()
                    .flat_map(|map| &map.annotations)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn is_scheme_active(&self, scheme_id: &str) -> bool {
        self.scheme(scheme_id).is_some_and(|scheme| scheme.enabled)
    }

    pub fn set_scheme_active(&mut self, scheme_id: &str, active: bool) -> Result<(), &'static str> {
        let scheme = self
            .schemes
            .iter_mut()
            .find(|scheme| scheme.id == scheme_id)
            .ok_or("scheme not found")?;
        scheme.enabled = active;
        Ok(())
    }

    pub fn is_map_active(&self, scheme_id: &str, map_key: &str) -> bool {
        self.scheme(scheme_id).is_some_and(|scheme| {
            scheme.enabled
                && scheme
                    .maps
                    .get(&normalize_map_key(map_key))
                    .is_some_and(|map| map.active)
        })
    }

    pub fn set_map_active(
        &mut self,
        scheme_id: &str,
        map_key: &str,
        active: bool,
    ) -> Result<(), &'static str> {
        let scheme = self
            .schemes
            .iter_mut()
            .find(|scheme| scheme.id == scheme_id)
            .ok_or("scheme not found")?;
        let map = scheme
            .maps
            .get_mut(&normalize_map_key(map_key))
            .ok_or("scheme does not contain this map")?;
        map.active = active;
        Ok(())
    }

    /// Loaded schemes are projected onto a map. This is intentionally a lower-level view:
    /// schemes own maps; a map only asks which loaded schemes project markers onto it.
    pub fn for_map(&self, map_key: &str) -> Vec<&MapAnnotation> {
        let key = normalize_map_key(map_key);
        self.schemes
            .iter()
            .filter(|scheme| scheme.enabled)
            .filter_map(|scheme| scheme.maps.get(&key).map(|map| (scheme, map)))
            .filter(|(_, map)| map.active)
            .flat_map(|(_, map)| &map.annotations)
            .collect()
    }

    pub fn add(&mut self, scheme_id: &str, annotation: MapAnnotation) -> Result<(), &'static str> {
        if annotation.id.trim().is_empty()
            || annotation.map_key.trim().is_empty()
            || annotation.name.trim().is_empty()
            || self.get(&annotation.id).is_some()
        {
            return Err("invalid or duplicate annotation");
        }
        let normalized = normalize_map_key(&annotation.map_key);
        let scheme = self
            .schemes
            .iter_mut()
            .find(|scheme| scheme.id == scheme_id)
            .ok_or("scheme not found")?;
        scheme.enabled = true;
        let map = scheme
            .maps
            .entry(normalized.clone())
            .or_insert_with(|| AnnotationSchemeMap {
                active: true,
                annotations: Vec::new(),
                routes: Vec::new(),
            });
        map.active = true;
        let mut annotation = annotation;
        annotation.scheme_id = scheme_id.to_owned();
        annotation.map_key = normalized;
        map.annotations.push(annotation);
        Ok(())
    }

    pub fn update(
        &mut self,
        id: &str,
        kind: AnnotationKind,
        name: String,
        note: String,
        updated_at: i64,
    ) -> Result<(), &'static str> {
        if name.trim().is_empty() {
            return Err("annotation name is empty");
        }
        let annotation = self
            .schemes
            .iter_mut()
            .flat_map(|scheme| scheme.maps.values_mut())
            .flat_map(|map| &mut map.annotations)
            .find(|annotation| annotation.id == id)
            .ok_or("annotation not found")?;
        annotation.kind = kind;
        annotation.name = name.trim().to_owned();
        annotation.note = note.trim().to_owned();
        annotation.updated_at = updated_at;
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<(), &'static str> {
        for scheme in &mut self.schemes {
            for map in scheme.maps.values_mut() {
                let before = map.annotations.len();
                map.annotations.retain(|annotation| annotation.id != id);
                if map.annotations.len() != before {
                    return Ok(());
                }
            }
        }
        Err("annotation not found")
    }

    pub fn routes_for_map(&self, scheme_id: &str, map_key: &str) -> Vec<&MapRoute> {
        self.scheme(scheme_id)
            .and_then(|scheme| scheme.maps.get(&normalize_map_key(map_key)))
            .map(|map| map.routes.iter().collect())
            .unwrap_or_default()
    }

    pub fn get_route(&self, id: &str) -> Option<&MapRoute> {
        self.schemes
            .iter()
            .flat_map(|scheme| scheme.maps.values())
            .flat_map(|map| &map.routes)
            .find(|route| route.id == id)
    }

    pub fn route_count(&self) -> usize {
        self.schemes
            .iter()
            .flat_map(|scheme| scheme.maps.values())
            .map(|map| map.routes.len())
            .sum()
    }

    pub fn add_route(
        &mut self,
        scheme_id: &str,
        map_key: &str,
        mut route: MapRoute,
    ) -> Result<(), &'static str> {
        validate_route(&route)?;
        if self.get(&route.id).is_some() || self.get_route(&route.id).is_some() {
            return Err("duplicate route id");
        }
        let map_key = normalize_map_key(map_key);
        let scheme = self
            .schemes
            .iter_mut()
            .find(|scheme| scheme.id == scheme_id)
            .ok_or("scheme not found")?;
        scheme.enabled = true;
        let map = scheme
            .maps
            .entry(map_key)
            .or_insert_with(|| AnnotationSchemeMap {
                active: true,
                annotations: Vec::new(),
                routes: Vec::new(),
            });
        map.active = true;
        route.id = route.id.trim().to_owned();
        route.name = route.name.trim().to_owned();
        route.note = route.note.trim().to_owned();
        map.routes.push(route);
        Ok(())
    }

    pub fn update_route(&mut self, route: MapRoute) -> Result<(), &'static str> {
        validate_route(&route)?;
        let stored = self
            .schemes
            .iter_mut()
            .flat_map(|scheme| scheme.maps.values_mut())
            .flat_map(|map| &mut map.routes)
            .find(|stored| stored.id == route.id)
            .ok_or("route not found")?;
        *stored = MapRoute {
            name: route.name.trim().to_owned(),
            note: route.note.trim().to_owned(),
            ..route
        };
        Ok(())
    }

    pub fn delete_route(&mut self, id: &str) -> Result<(), &'static str> {
        for scheme in &mut self.schemes {
            for map in scheme.maps.values_mut() {
                let before = map.routes.len();
                map.routes.retain(|route| route.id != id);
                if map.routes.len() != before {
                    return Ok(());
                }
            }
        }
        Err("route not found")
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = AnnotationFile {
            schema_version: SCHEMA_VERSION,
            schemes: self.schemes.clone(),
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

fn names_equal(left: &str, right: &str) -> bool {
    left.trim().to_lowercase() == right.trim().to_lowercase()
}

fn validate_route(route: &MapRoute) -> Result<(), &'static str> {
    if route.id.trim().is_empty() || route.name.trim().is_empty() {
        return Err("route id and name are required");
    }
    if route.waypoints.len() < 2 || route.waypoints.len() > 20_000 {
        return Err("route needs at least two waypoints");
    }
    if route.waypoints.iter().any(|cell| {
        cell.east < 0 || cell.south < 0 || cell.east > 1_000_000 || cell.south > 1_000_000
    }) {
        return Err("route coordinate is invalid");
    }
    Ok(())
}

pub fn normalize_map_key(map_key: &str) -> String {
    map_key
        .trim()
        .replace('/', "\\")
        .trim_start_matches(".\\")
        .to_ascii_lowercase()
}

#[cfg(test)]
impl MapAnnotation {
    pub fn sample(id: &str, map_key: &str) -> Self {
        Self {
            id: id.into(),
            scheme_id: PERSONAL_SCHEME_ID.into(),
            map_key: map_key.into(),
            kind: AnnotationKind::SpecialEvent,
            cell: Cell::new(3, 4),
            name: "事件".into(),
            note: String::new(),
            created_at: 1,
            updated_at: 1,
        }
    }
}
