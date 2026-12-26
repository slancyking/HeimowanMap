//! Route planning for the game map.

mod planner;
mod pocket_directory;
mod world_graph;
pub use planner::{RoutePlan, RoutePlanner};
pub use pocket_directory::{
    classify_static_map, CatalogMapReference, NameLookup, PocketMatchStatus,
    PocketStaticMapDescriptor, PocketStorageKind, StaticMapDirectory, StaticMapDirectoryBuilder,
    StaticMapDirectoryRecord, StaticMapMatchDecision,
};
pub use world_graph::{
    map_graph_id_from_key, ExitEvidence, MapEdge, MapNode, MapNodeKind, WorldGraphError,
    WorldMapGraph,
};
