//! MAP, GraphicInfo, terrain rules, and renderable map pixels.

mod catalog_loader;
mod dat;
mod graphic_info;
mod markers;
mod overlay;
mod pixels;
mod static_archive;
mod static_map;
mod terrain;
pub use catalog_loader::{load_graphic_catalog, GraphicCatalogCache};
pub use dat::{MapData, MapError};
pub use graphic_info::{GraphicCatalog, GraphicRule};
pub use markers::{find_stairs, find_teleports, MarkerKind, TeleportGroup};
pub use overlay::CompositeMap;
pub use pixels::{MapColors, MapPixels};
pub use static_archive::{StaticMapArchive, StaticMapArchiveBuilder, StaticMapCache, StaticMapKey};
pub use static_map::{
    decode_grid_layer, decode_walk_bitmap, StaticGate, StaticMap, StaticMapError, StaticMapKind,
};
pub use terrain::{infer_collision_mode, TerrainMap};

#[cfg(feature = "bundled-bluecg-static-maps")]
pub use static_archive::bundled_bluecg_static_maps;
