use crate::graphic_info::normalize_map_id;
use crate::{GraphicCatalog, MapData};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The client constructs 108 filename slots and opens enabled slots in this
/// order. The V2 file is optional. The three `ga` files occupy slots 9, 18 and
/// 107 and therefore override records from the base files.
const GRAPHIC_INFO_PATHS: &[&str] = &[
    "bin/GraphicInfo_66.bin",
    "bin/GraphicInfoEX_5.bin",
    "bin/GraphicInfoV2_1.bin",
    "bin/GraphicInfoV3_19.bin",
    "bin/Puk2/GraphicInfo_PUK2_2.bin",
    "bin/Puk3/Graphicinfo_PUK3_1.bin",
    "bin/GraphicInfo_Joy_54.bin",
    "bin/GraphicInfo_Joy_EX_9.bin",
    "bin/GraphicInfo_Joy_CH1.bin",
    "bin/ga/graphicinfo_ga_1.bin",
    "bin/ga/graphicinfo_ga_10.bin",
    "bin/ga/graphicinfo_ga_99.bin",
];

pub fn load_graphic_catalog(game_dir: &Path, map: &MapData) -> GraphicCatalog {
    GraphicCatalogCache::default().load_for_map(game_dir, map)
}

#[derive(Default)]
struct CachedFile {
    length: u64,
    modified: Option<SystemTime>,
    bytes: Vec<u8>,
}

#[derive(Default)]
pub struct GraphicCatalogCache {
    files: HashMap<PathBuf, CachedFile>,
}

impl GraphicCatalogCache {
    pub fn load_for_map(&mut self, game_dir: &Path, map: &MapData) -> GraphicCatalog {
        let paths: Vec<PathBuf> = GRAPHIC_INFO_PATHS
            .iter()
            .map(|relative| game_dir.join(relative))
            .collect();
        self.files.retain(|path, _| paths.contains(path));

        let mut wanted = HashSet::new();
        for graphic_id in map.ground.iter().chain(map.objects.iter()).copied() {
            if graphic_id == 0 || (200..=265).contains(&graphic_id) {
                continue;
            }
            wanted.insert(normalize_map_id(graphic_id));
        }

        let mut catalog = GraphicCatalog::new();
        let mut first_loaded = true;
        for path in paths {
            let Ok(metadata) = fs::metadata(&path) else {
                continue;
            };
            let length = metadata.len();
            let modified = metadata.modified().ok();
            let valid = self
                .files
                .get(&path)
                .is_some_and(|cached| cached.length == length && cached.modified == modified);
            if !valid {
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                self.files.insert(
                    path.clone(),
                    CachedFile {
                        length,
                        modified,
                        bytes,
                    },
                );
            }
            let Some(cached) = self.files.get(&path) else {
                continue;
            };
            if first_loaded {
                catalog.set_default_from_bytes(&cached.bytes);
                first_loaded = false;
            }
            catalog.insert_info_bytes_matching(&cached.bytes, |map_id| wanted.contains(&map_id));
        }
        catalog
    }
}
