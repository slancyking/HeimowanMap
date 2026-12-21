use crate::annotation::{normalize_map_key, AnnotationKind, RouteDirection, RouteStyle};
use cg_core::Cell;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MARKER_PACKAGE_FORMAT: &str = "heimowan-map-markers";
pub const MARKER_PACKAGE_SCHEMA_VERSION: u32 = 2;
pub const MAX_MARKER_PACKAGE_MAPS: usize = 1_000;
pub const MAX_MARKER_PACKAGE_MARKERS: usize = 20_000;
pub const MAX_MARKER_NAME_CHARS: usize = 120;
pub const MAX_MARKER_NOTE_CHARS: usize = 4_000;
pub const MAX_MARKER_PACKAGE_ROUTES: usize = 1_000;
pub const MAX_MARKER_PACKAGE_WAYPOINTS: usize = 50_000;

/// A portable, single-scheme marker file. Map files are deliberately not embedded:
/// a task layout can be shared independently of who owns which `.hmmap` map package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerPackage {
    pub format: String,
    pub schema_version: u32,
    pub name: String,
    pub maps: Vec<MarkerPackageMap>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerPackageMap {
    /// Stable catalog id when the exporting tool knows it. On import it wins over a path.
    #[serde(default)]
    pub map_id: Option<String>,
    pub map_key: String,
    #[serde(default)]
    pub map_name: String,
    #[serde(default)]
    pub markers: Vec<MarkerPackageMarker>,
    #[serde(default)]
    pub routes: Vec<MarkerPackageRoute>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerPackageMarker {
    pub kind: AnnotationKind,
    pub cell: Cell,
    pub name: String,
    #[serde(default)]
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerPackageRoute {
    pub name: String,
    #[serde(default)]
    pub note: String,
    pub waypoints: Vec<Cell>,
    #[serde(default)]
    pub direction: RouteDirection,
    #[serde(default)]
    pub style: RouteStyle,
    #[serde(default = "default_visible")]
    pub visible: bool,
}

fn default_visible() -> bool {
    true
}

impl MarkerPackage {
    pub fn parse(text: &str) -> Result<Self, &'static str> {
        let text = text.trim_start_matches('\u{feff}').trim();
        // Accept both raw pretty JSON and a JSON block pasted from a forum, including
        // Markdown fences or a short line such as “复制下面这段导入”.
        let json = if text.starts_with('{') && text.ends_with('}') {
            text
        } else {
            let start = text.find('{').ok_or("没有找到 JSON 明文")?;
            let end = text.rfind('}').ok_or("JSON 明文不完整")?;
            if end <= start {
                return Err("JSON 明文不完整");
            }
            &text[start..=end]
        };
        let package: Self = serde_json::from_str(json).map_err(|_| "标记方案明文格式无效")?;
        package.validate()?;
        Ok(package)
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.format != MARKER_PACKAGE_FORMAT
            || !(1..=MARKER_PACKAGE_SCHEMA_VERSION).contains(&self.schema_version)
        {
            return Err("不是受支持的标记方案文件");
        }
        validate_text(&self.name, 80)?;
        if self.maps.is_empty() || self.maps.len() > MAX_MARKER_PACKAGE_MAPS {
            return Err("标记方案中的地图数量无效");
        }
        let mut keys = HashSet::new();
        let mut ids = HashSet::new();
        let mut marker_count = 0_usize;
        let mut route_count = 0_usize;
        let mut waypoint_count = 0_usize;
        for map in &self.maps {
            validate_text(&map.map_key, 512)?;
            if map.map_name.chars().count() > 200 {
                return Err("标记方案中的地图名称过长");
            }
            if let Some(map_id) = &map.map_id {
                validate_text(map_id, 512)?;
                if !ids.insert(map_id.to_ascii_lowercase()) {
                    return Err("标记方案包含重复地图");
                }
            }
            if !keys.insert(normalize_map_key(&map.map_key)) {
                return Err("标记方案包含重复地图");
            }
            if map.markers.is_empty() && map.routes.is_empty() {
                return Err("标记方案中的地图没有标记或路线");
            }
            marker_count = marker_count.saturating_add(map.markers.len());
            if marker_count > MAX_MARKER_PACKAGE_MARKERS {
                return Err("标记方案包含的标记过多");
            }
            for marker in &map.markers {
                validate_text(&marker.name, MAX_MARKER_NAME_CHARS)?;
                if marker.note.chars().count() > MAX_MARKER_NOTE_CHARS {
                    return Err("标记备注过长");
                }
                if marker.cell.east < 0
                    || marker.cell.south < 0
                    || marker.cell.east > 1_000_000
                    || marker.cell.south > 1_000_000
                {
                    return Err("标记坐标超出支持范围");
                }
            }
            route_count = route_count.saturating_add(map.routes.len());
            if route_count > MAX_MARKER_PACKAGE_ROUTES {
                return Err("标记方案包含的路线过多");
            }
            for route in &map.routes {
                validate_text(&route.name, MAX_MARKER_NAME_CHARS)?;
                if route.note.chars().count() > MAX_MARKER_NOTE_CHARS {
                    return Err("路线备注过长");
                }
                if route.waypoints.len() < 2 || route.waypoints.len() > 20_000 {
                    return Err("路线至少需要两个有效路径点");
                }
                waypoint_count = waypoint_count.saturating_add(route.waypoints.len());
                if waypoint_count > MAX_MARKER_PACKAGE_WAYPOINTS {
                    return Err("标记方案包含的路线过长");
                }
                if route.waypoints.iter().any(|cell| {
                    cell.east < 0
                        || cell.south < 0
                        || cell.east > 1_000_000
                        || cell.south > 1_000_000
                }) {
                    return Err("路线坐标超出支持范围");
                }
            }
        }
        Ok(())
    }
}

fn validate_text(value: &str, max_chars: usize) -> Result<(), &'static str> {
    let value = value.trim();
    if value.is_empty() {
        return Err("标记方案缺少必要信息");
    }
    if value.chars().count() > max_chars || value.chars().any(char::is_control) {
        return Err("标记方案包含无效文本");
    }
    Ok(())
}
