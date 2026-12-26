//! BlueCG Pocket's compact static map-to-map gate graph.
//!
//! The graph records where a static exit on one map leads. It deliberately
//! does not invent an arrival cell on the destination map: the game server
//! decides where a teleport lands, and scripts or dynamic events may override
//! the static exit. The graph supplies exit metadata, labels and map switching
//! relationships; it is not a cross-map route planner.

use cg_core::Cell;
use cg_map::TeleportGroup;
use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use std::sync::OnceLock;

#[cfg(feature = "bundled-bluecg-static-data")]
const BUNDLED_JSON: &str = include_str!("../data/bluecg_pocket_map_graph.json");
#[cfg(not(feature = "bundled-bluecg-static-data"))]
const BUNDLED_JSON: &str = r#"{"schema_version":1,"profile":"bluecg","source":"not bundled","observed_at":"","nodes":[],"edges":[]}"#;
const SUPPORTED_SCHEMA: u32 = 1;
const EXPECTED_PROFILE: &str = "bluecg";

static BUNDLED: OnceLock<WorldMapGraph> = OnceLock::new();

/// Evidence attached to one exit edge in the compact graph.
///
/// The upstream bitset is preserved exactly so callers can distinguish
/// directly recorded exits from corridor-table hints and caution notes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ExitEvidence(u8);

impl ExitEvidence {
    const MAP_JSON: u8 = 0x01;
    const CORRIDORS: u8 = 0x02;
    const ALTERNATIVE: u8 = 0x04;
    const CAUTION: u8 = 0x08;
    const KNOWN_BITS: u8 = Self::MAP_JSON | Self::CORRIDORS | Self::ALTERNATIVE | Self::CAUTION;

    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits != 0 && bits & !Self::KNOWN_BITS == 0).then_some(Self(bits))
    }

    pub const fn bits(self) -> u8 {
        self.0
    }

    /// The target ID came directly from a public static map JSON `gates` row.
    pub const fn has_map_json(self) -> bool {
        self.0 & Self::MAP_JSON != 0
    }

    /// The target came from the public client's fixed corridor table.
    pub const fn has_corridors(self) -> bool {
        self.0 & Self::CORRIDORS != 0
    }

    /// This coordinate is a client-listed alternative for a cautious entrance.
    pub const fn has_alternative(self) -> bool {
        self.0 & Self::ALTERNATIVE != 0
    }

    /// The upstream relation carries a caution flag or walkability note.
    pub const fn has_caution(self) -> bool {
        self.0 & Self::CAUTION != 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MapNodeKind {
    Travel,
    Room,
    Direct,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapNode {
    pub id: i32,
    pub name: String,
    pub kind: MapNodeKind,
    pub width: i32,
    pub height: i32,
    pub pages: u32,
}

/// One directed static exit. `target == None` represents the upstream
/// ambiguous-target row; `label` retains the authored destination name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapEdge {
    pub from: i32,
    pub cell: Cell,
    pub target: Option<i32>,
    pub label: Option<String>,
    pub evidence: ExitEvidence,
}

#[derive(Debug)]
pub enum WorldGraphError {
    Json(serde_json::Error),
    UnsupportedSchema(u32),
    WrongProfile(String),
    Invalid(String),
}

impl fmt::Display for WorldGraphError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Json(error) => write!(formatter, "invalid map graph JSON: {error}"),
            Self::UnsupportedSchema(version) => {
                write!(formatter, "unsupported map graph schema version {version}")
            }
            Self::WrongProfile(profile) => {
                write!(
                    formatter,
                    "map graph belongs to profile {profile:?}, not BlueCG"
                )
            }
            Self::Invalid(message) => write!(formatter, "invalid map graph: {message}"),
        }
    }
}

impl std::error::Error for WorldGraphError {}

impl From<serde_json::Error> for WorldGraphError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

#[derive(Debug, Deserialize)]
struct RawGraph {
    schema_version: u32,
    profile: String,
    source: String,
    observed_at: String,
    nodes: Vec<RawNode>,
    edges: Vec<RawEdge>,
}

#[derive(Debug, Deserialize)]
struct RawNode {
    id: i32,
    name: String,
    kind: String,
    w: i32,
    h: i32,
    pages: u32,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawEdge {
    Plain((i32, i32, i32, i32, i32)),
    Labelled((i32, i32, i32, i32, i32, String)),
}

impl RawEdge {
    fn into_parts(self) -> (i32, i32, i32, i32, i32, Option<String>) {
        match self {
            Self::Plain((from, east, south, target, flags)) => {
                (from, east, south, target, flags, None)
            }
            Self::Labelled((from, east, south, target, flags, label)) => {
                (from, east, south, target, flags, Some(label))
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct WorldMapGraph {
    profile: String,
    source: String,
    observed_at: String,
    nodes: Vec<MapNode>,
    edges: Vec<MapEdge>,
    node_index: HashMap<i32, usize>,
    outgoing: Vec<Vec<usize>>,
}

impl WorldMapGraph {
    /// In BlueCG builds the static graph is compiled into the binary. Other
    /// client profiles receive an empty graph without embedding BlueCG data.
    pub fn bundled() -> &'static Self {
        BUNDLED.get_or_init(|| {
            Self::from_json(BUNDLED_JSON).expect("bundled BlueCG map graph is valid")
        })
    }

    pub fn from_json(text: &str) -> Result<Self, WorldGraphError> {
        let raw: RawGraph = serde_json::from_str(text)?;
        if raw.schema_version != SUPPORTED_SCHEMA {
            return Err(WorldGraphError::UnsupportedSchema(raw.schema_version));
        }
        if !raw.profile.eq_ignore_ascii_case(EXPECTED_PROFILE) {
            return Err(WorldGraphError::WrongProfile(raw.profile));
        }

        let mut nodes = Vec::with_capacity(raw.nodes.len());
        let mut node_index = HashMap::with_capacity(raw.nodes.len());
        for raw_node in raw.nodes {
            if raw_node.id < 0 {
                return Err(WorldGraphError::Invalid(format!(
                    "negative node id {}",
                    raw_node.id
                )));
            }
            if raw_node.w < 0 || raw_node.h < 0 {
                return Err(WorldGraphError::Invalid(format!(
                    "negative dimensions on node {}",
                    raw_node.id
                )));
            }
            let kind = match raw_node.kind.as_str() {
                "travel" => MapNodeKind::Travel,
                "room" => MapNodeKind::Room,
                "direct" => MapNodeKind::Direct,
                other => {
                    return Err(WorldGraphError::Invalid(format!(
                        "unknown node kind {other:?} on {}",
                        raw_node.id
                    )))
                }
            };
            let index = nodes.len();
            if node_index.insert(raw_node.id, index).is_some() {
                return Err(WorldGraphError::Invalid(format!(
                    "duplicate node id {}",
                    raw_node.id
                )));
            }
            nodes.push(MapNode {
                id: raw_node.id,
                name: raw_node.name,
                kind,
                width: raw_node.w,
                height: raw_node.h,
                pages: raw_node.pages,
            });
        }

        let mut edges = Vec::with_capacity(raw.edges.len());
        let mut outgoing = vec![Vec::new(); nodes.len()];
        for raw_edge in raw.edges {
            let (from, east, south, target, flag_bits, label) = raw_edge.into_parts();
            let source_index = *node_index.get(&from).ok_or_else(|| {
                WorldGraphError::Invalid(format!("edge references unknown source {from}"))
            })?;
            let flag_byte = u8::try_from(flag_bits).map_err(|_| {
                WorldGraphError::Invalid(format!("edge {from} ({east},{south}) has invalid flags"))
            })?;
            let evidence = ExitEvidence::from_bits(flag_byte).ok_or_else(|| {
                WorldGraphError::Invalid(format!("edge {from} ({east},{south}) has invalid flags"))
            })?;
            let target = match target {
                -1 => None,
                id if id >= 0 => {
                    if !node_index.contains_key(&id) {
                        return Err(WorldGraphError::Invalid(format!(
                            "edge {from} ({east},{south}) references unknown target {id}"
                        )));
                    }
                    Some(id)
                }
                invalid => {
                    return Err(WorldGraphError::Invalid(format!(
                        "edge {from} ({east},{south}) has invalid target {invalid}"
                    )))
                }
            };
            if target.is_none() && !evidence.has_alternative() {
                return Err(WorldGraphError::Invalid(format!(
                    "ambiguous edge {from} ({east},{south}) is not marked as an alternative"
                )));
            }
            let index = edges.len();
            outgoing[source_index].push(index);
            edges.push(MapEdge {
                from,
                cell: Cell::new(east, south),
                target,
                label,
                evidence,
            });
        }

        Ok(Self {
            profile: raw.profile,
            source: raw.source,
            observed_at: raw.observed_at,
            nodes,
            edges,
            node_index,
            outgoing,
        })
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn observed_at(&self) -> &str {
        &self.observed_at
    }

    pub fn nodes(&self) -> &[MapNode] {
        &self.nodes
    }

    pub fn edges(&self) -> &[MapEdge] {
        &self.edges
    }

    pub fn node(&self, id: i32) -> Option<&MapNode> {
        self.node_index
            .get(&id)
            .and_then(|index| self.nodes.get(*index))
    }

    pub fn outgoing(&self, from: i32) -> impl Iterator<Item = &MapEdge> {
        self.node_index
            .get(&from)
            .into_iter()
            .flat_map(move |index| {
                self.outgoing[*index]
                    .iter()
                    .map(move |edge| &self.edges[*edge])
            })
    }

    /// All directed static exits between two distinct maps, retaining every
    /// authored gate cell and its evidence flags.
    pub fn exits_between(&self, from: i32, to: i32) -> impl Iterator<Item = &MapEdge> {
        self.outgoing(from)
            .filter(move |edge| edge.target == Some(to) && to != from)
    }

    /// Assigns destination names to terrain-detected teleport clusters on one
    /// static map. Only edges whose source cell belongs to a cluster count, so
    /// nearby unrelated gates never leak into its label. Same-map warps are
    /// ignored; if a cluster has several distinct destination labels they are
    /// joined deterministically instead of arbitrarily picking one.
    ///
    /// Returns how many clusters received a label. Existing labels are
    /// replaced only when a usable destination name is found.
    pub fn name_teleports(&self, map_id: i32, teleports: &mut [TeleportGroup]) -> usize {
        if !self.node_index.contains_key(&map_id) {
            return 0;
        }
        let outgoing: Vec<&MapEdge> = self.outgoing(map_id).collect();
        let mut named = 0;
        for group in teleports {
            let mut labels = std::collections::BTreeSet::new();
            let mut destination_maps = std::collections::BTreeSet::new();
            for edge in &outgoing {
                if edge.target == Some(map_id) || !group.cells.contains(&edge.cell) {
                    continue;
                }
                let label = match edge.target {
                    Some(target) => {
                        destination_maps.insert(target);
                        self.node(target).map(|node| node.name.as_str())
                    }
                    None => edge.label.as_deref(),
                };
                if let Some(label) = label
                    .map(str::trim)
                    .filter(|label| !label.is_empty() && *label != "？？？")
                {
                    labels.insert(label.to_owned());
                }
            }
            if !labels.is_empty() {
                group.name = Some(labels.into_iter().collect::<Vec<_>>().join(" / "));
                named += 1;
            }
            group.destination_maps = destination_maps.into_iter().collect();
        }
        named
    }
}

/// Extracts a numeric map ID from a BlueCG static base-map path or catalog ID,
/// for example `map\0\1000.dat`, `map/0/1000.dat`, or
/// `bluecg:map/0/1000.dat`. Dynamic instances under other `map\floor\sub`
/// directories are deliberately rejected even when their numeric stem happens
/// to collide with a public static node.
pub fn map_graph_id_from_key(key: &str) -> Option<i32> {
    let normalized = key.replace('\\', "/");
    let normalized = normalized.strip_prefix("bluecg:").unwrap_or(&normalized);
    let mut segments = normalized.split('/');
    let root = segments.next()?;
    let floor = segments.next()?;
    let file_name = segments.next()?;
    if !root.eq_ignore_ascii_case("map") || floor != "0" || segments.next().is_some() {
        return None;
    }
    if file_name.len() <= 4
        || !file_name
            .get(file_name.len() - 4..)
            .is_some_and(|extension| extension.eq_ignore_ascii_case(".dat"))
    {
        return None;
    }
    let stem = &file_name[..file_name.len() - 4];
    if stem.is_empty() || !stem.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    stem.parse::<i32>().ok().filter(|id| *id >= 0)
}
