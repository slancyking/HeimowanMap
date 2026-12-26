use crate::catalog::MAINLAND_CLASSIC_PROFILE;
use cg_core::chinese::{game_text, ChineseScript};
use cg_core::Cell;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use thiserror::Error;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum GatheringSkill {
    #[default]
    Mining,
    Hunting,
    Logging,
    Cutting,
}

impl GatheringSkill {
    pub const ALL: [Self; 4] = [Self::Mining, Self::Hunting, Self::Logging, Self::Cutting];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoordinatePrecision {
    Exact,
    Nearby,
    Area,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarkerOrigin {
    #[default]
    BuiltIn,
    Personal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatheringSource {
    pub id: String,
    pub title: String,
    pub url: String,
    pub retrieved_at: String,
    #[serde(default)]
    pub attribution: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatheringItem {
    pub id: String,
    pub name: String,
    pub skill: GatheringSkill,
    pub level: u8,
    /// Original branch label from the guide (for example `8A`, `8B`).
    /// `level` remains numeric for sorting and filtering.
    #[serde(default)]
    pub level_label: String,
    /// Guide row order within one skill, used to keep same-level alternatives
    /// in their authored order.
    #[serde(default = "default_item_order")]
    pub order: u16,
    #[serde(default)]
    pub aliases: Vec<String>,
    #[serde(default)]
    pub icon_key: Option<String>,
    #[serde(default = "default_color")]
    pub color: [u8; 3],
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub special: bool,
}

impl GatheringItem {
    pub fn display_name(&self, script: ChineseScript) -> String {
        game_text(&self.name, script)
    }
}

fn default_color() -> [u8; 3] {
    [90, 132, 168]
}

fn default_item_order() -> u16 {
    u16::MAX
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatheringLocation {
    pub id: String,
    pub item_id: String,
    pub map_id: String,
    #[serde(default)]
    pub place: String,
    #[serde(default)]
    pub east: Option<i32>,
    #[serde(default)]
    pub south: Option<i32>,
    pub precision: CoordinatePrecision,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub origin: MarkerOrigin,
}

impl GatheringLocation {
    pub fn cell(&self) -> Option<Cell> {
        match (self.east, self.south) {
            (Some(east), Some(south)) if east >= 0 && south >= 0 => Some(Cell::new(east, south)),
            _ => None,
        }
    }

    pub fn can_navigate(&self) -> bool {
        self.precision == CoordinatePrecision::Exact && self.cell().is_some()
    }
}

#[derive(Clone, Debug)]
pub struct GatheringPack {
    schema_version: u32,
    sources: Vec<GatheringSource>,
    items: Vec<GatheringItem>,
    locations: Vec<GatheringLocation>,
}

#[derive(Deserialize)]
struct GatheringPackFile {
    schema_version: u32,
    sources: Vec<GatheringSource>,
    items: Vec<GatheringItem>,
    locations: Vec<GatheringLocation>,
}

#[derive(Debug, Error)]
pub enum PackError {
    #[error("unable to decode gathering pack: {0}")]
    Json(#[from] serde_json::Error),
    #[error("unsupported gathering pack schema version {0}")]
    Schema(u32),
}

impl GatheringPack {
    /// BlueCG's complete multi-source gathering pack.
    #[cfg(feature = "bundled-bluecg-guides")]
    pub fn bundled() -> Result<Self, PackError> {
        let mut pack = Self::from_json(include_str!("../data/gathering.json"))?;
        let supplement = Self::from_json(include_str!("../data/bluecg_hunting.json"))?;
        pack.sources.extend(supplement.sources);
        pack.items.extend(supplement.items);
        pack.locations.extend(supplement.locations);
        let collect = Self::from_json(include_str!("../data/bluecg_wiki_gathering.json"))?;
        pack.sources.extend(collect.sources);
        pack.items.extend(collect.items);
        pack.locations.extend(collect.locations);
        Ok(pack)
    }

    #[cfg(not(feature = "bundled-bluecg-guides"))]
    pub fn bundled() -> Result<Self, PackError> {
        Self::from_json(r#"{"schema_version":1,"sources":[],"items":[],"locations":[]}"#)
    }

    /// Select the pack owned by one compiled client profile. Profiles never
    /// merge each other's items or locations.
    pub fn bundled_for_profile(profile: &str) -> Result<Self, PackError> {
        if profile.eq_ignore_ascii_case(MAINLAND_CLASSIC_PROFILE) {
            #[cfg(feature = "bundled-mainland-classic-guides")]
            {
                Self::from_json(include_str!("../data/mainland_classic_gathering.json"))
            }
            #[cfg(not(feature = "bundled-mainland-classic-guides"))]
            {
                Self::from_json(r#"{"schema_version":1,"sources":[],"items":[],"locations":[]}"#)
            }
        } else {
            Self::bundled()
        }
    }

    pub fn from_json(text: &str) -> Result<Self, PackError> {
        let file: GatheringPackFile = serde_json::from_str(text)?;
        if file.schema_version != 1 {
            return Err(PackError::Schema(file.schema_version));
        }
        Ok(Self {
            schema_version: file.schema_version,
            sources: file.sources,
            items: file.items,
            locations: file.locations,
        })
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    pub fn sources(&self) -> &[GatheringSource] {
        &self.sources
    }

    pub fn source(&self, id: &str) -> Option<&GatheringSource> {
        self.sources.iter().find(|source| source.id == id)
    }

    pub fn items(&self) -> &[GatheringItem] {
        &self.items
    }

    pub fn item(&self, id: &str) -> Option<&GatheringItem> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn items_by_skill(&self, skill: GatheringSkill) -> Vec<&GatheringItem> {
        let mut result: Vec<&GatheringItem> = self
            .items
            .iter()
            .filter(|item| item.skill == skill)
            .collect();
        result.sort_by(|left, right| {
            (left.level, left.order, &left.name, &left.id).cmp(&(
                right.level,
                right.order,
                &right.name,
                &right.id,
            ))
        });
        result
    }

    /// Skills that actually have at least one item in this client's pack.
    pub fn available_skills(&self) -> Vec<GatheringSkill> {
        GatheringSkill::ALL
            .into_iter()
            .filter(|skill| self.items.iter().any(|item| item.skill == *skill))
            .collect()
    }

    pub fn locations(&self) -> &[GatheringLocation] {
        &self.locations
    }

    pub fn location(&self, id: &str) -> Option<&GatheringLocation> {
        self.locations.iter().find(|location| location.id == id)
    }

    pub fn locations_for_item(&self, item_id: &str) -> Vec<&GatheringLocation> {
        self.locations
            .iter()
            .filter(|location| location.item_id == item_id)
            .collect()
    }

    pub fn navigation_target(
        &self,
        location_id: &str,
        current_map_id: &str,
    ) -> Result<Cell, NavigationRejection> {
        validate_navigation(
            self.location(location_id)
                .ok_or(NavigationRejection::MissingLocation)?,
            current_map_id,
        )
    }
}

#[derive(Clone, Debug)]
pub struct GatheringLibrary {
    pack: GatheringPack,
    personal: Vec<GatheringLocation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigationRejection {
    MissingLocation,
    DifferentMap,
    Imprecise,
    OutOfBounds,
}

#[derive(Clone, Debug)]
pub struct GatheringMarker<'a> {
    pub location: &'a GatheringLocation,
    pub item: &'a GatheringItem,
}

impl GatheringLibrary {
    pub fn from_pack(pack: GatheringPack) -> Self {
        Self {
            pack,
            personal: Vec::new(),
        }
    }

    pub fn with_personal(mut self, locations: Vec<GatheringLocation>) -> Self {
        self.personal = locations
            .into_iter()
            .filter(|location| self.pack.item(&location.item_id).is_some())
            .collect();
        self
    }

    pub fn pack(&self) -> &GatheringPack {
        &self.pack
    }

    pub fn add_personal_location(
        &mut self,
        mut location: GatheringLocation,
    ) -> Result<(), &'static str> {
        if self.pack.item(&location.item_id).is_none() {
            return Err("unknown gathering item");
        }
        if self.personal.iter().any(|stored| stored.id == location.id) {
            return Err("duplicate personal marker id");
        }
        location.origin = MarkerOrigin::Personal;
        self.personal.push(location);
        Ok(())
    }

    pub fn locations_for_item(&self, item_id: &str) -> Vec<&GatheringLocation> {
        self.pack
            .locations_for_item(item_id)
            .into_iter()
            .chain(
                self.personal
                    .iter()
                    .filter(|location| location.item_id == item_id),
            )
            .collect()
    }

    pub fn location(&self, id: &str) -> Option<&GatheringLocation> {
        self.pack
            .location(id)
            .or_else(|| self.personal.iter().find(|location| location.id == id))
    }

    pub fn navigation_target(
        &self,
        location_id: &str,
        current_map_id: &str,
    ) -> Result<Cell, NavigationRejection> {
        let location = self
            .location(location_id)
            .ok_or(NavigationRejection::MissingLocation)?;
        validate_navigation(location, current_map_id)
    }

    pub fn markers_for_map<'a>(
        &'a self,
        map_id: &str,
        skill: Option<GatheringSkill>,
        selected_item_id: Option<&str>,
    ) -> Vec<GatheringMarker<'a>> {
        self.pack
            .locations
            .iter()
            .chain(self.personal.iter())
            .filter(|location| location.map_id.eq_ignore_ascii_case(map_id))
            .filter_map(|location| {
                let item = self.pack.item(&location.item_id)?;
                let matches = match selected_item_id {
                    Some(selected) => item.id == selected,
                    None => skill.is_none_or(|wanted| item.skill == wanted),
                };
                matches.then_some(GatheringMarker { location, item })
            })
            .collect()
    }

    pub fn cell_is_navigable(&self, map_id: &str, cell: Cell) -> bool {
        self.pack
            .locations
            .iter()
            .chain(self.personal.iter())
            .any(|location| {
                location.map_id.eq_ignore_ascii_case(map_id)
                    && location.can_navigate()
                    && location.cell() == Some(cell)
            })
    }

    /// One pass over all gathering locations for the map-library list cache.
    /// Values are `(total, exact_or_anchored_pins, non_point_ranges)`.
    pub fn counts_by_map(
        &self,
        skill: Option<GatheringSkill>,
    ) -> BTreeMap<String, (usize, usize, usize)> {
        let mut counts = BTreeMap::new();
        for location in self.pack.locations.iter().chain(&self.personal) {
            let Some(item) = self.pack.item(&location.item_id) else {
                continue;
            };
            if skill.is_some_and(|wanted| item.skill != wanted) {
                continue;
            }
            let entry = counts
                .entry(location.map_id.to_ascii_lowercase())
                .or_insert((0, 0, 0));
            entry.0 += 1;
            if location.cell().is_some() {
                entry.1 += 1;
            } else {
                entry.2 += 1;
            }
        }
        counts
    }
}

fn validate_navigation(
    location: &GatheringLocation,
    current_map_id: &str,
) -> Result<Cell, NavigationRejection> {
    if !location.map_id.eq_ignore_ascii_case(current_map_id) {
        return Err(NavigationRejection::DifferentMap);
    }
    if !location.can_navigate() {
        return Err(NavigationRejection::Imprecise);
    }
    location.cell().ok_or(NavigationRejection::OutOfBounds)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PersonalLocationStore {
    schema_version: u32,
    locations: Vec<GatheringLocation>,
}

impl PersonalLocationStore {
    pub fn load(path: impl AsRef<Path>) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .filter(|store| store.schema_version == 1)
            .unwrap_or_default()
    }

    pub fn locations(&self) -> &[GatheringLocation] {
        &self.locations
    }

    pub fn save(&self, path: impl AsRef<Path>) -> io::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let mut file = fs::File::create(path.with_extension("json.tmp"))?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        drop(file);
        fs::rename(path.with_extension("json.tmp"), path)
    }
}
