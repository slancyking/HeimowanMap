//! MAP, GraphicInfo, terrain rules, and renderable map pixels.

mod catalog_loader;
mod dat;
mod graphic_info;
mod markers;
mod pixels;
mod terrain;
pub use catalog_loader::{load_graphic_catalog, GraphicCatalogCache};
pub use dat::{MapData, MapError};
pub use graphic_info::{GraphicCatalog, GraphicRule};
pub use markers::{find_stairs, find_teleports, MarkerKind, TeleportGroup};
pub use pixels::{MapColors, MapPixels};
pub use terrain::{infer_collision_mode, TerrainMap};
