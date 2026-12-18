use cg_guide::{is_fixed_map_path, LearnedMapStore, MapCatalog};
use cg_map::MapData;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use thiserror::Error;

const FORMAT_VERSION: u32 = 1;
const MANIFEST_NAME: &str = "manifest.json";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapPackageManifest {
    pub format_version: u32,
    pub generated_at: i64,
    pub maps: Vec<PackageMap>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PackageMap {
    pub id: String,
    pub name: String,
    pub relative_path: String,
    pub package_path: String,
    pub width: i32,
    pub height: i32,
    pub file_size: u64,
}

#[derive(Clone, Debug)]
pub struct ValidatedPackageMap {
    pub metadata: PackageMap,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
pub struct ValidatedPackage {
    pub maps: Vec<ValidatedPackageMap>,
}

#[derive(Debug)]
pub struct ExportSummary {
    pub exported: usize,
    pub skipped_maze: usize,
    pub missing_files: usize,
}

#[derive(Debug)]
pub struct ImportSummary {
    pub imported: usize,
}

#[derive(Debug, Error)]
pub enum PackageError {
    #[error("unable to access map package: {0}")]
    Io(#[from] io::Error),
    #[error("invalid package manifest: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid map package: {0}")]
    Invalid(String),
}

pub fn export_map_package(
    output: &Path,
    game_dir: Option<&Path>,
    data_dir: &Path,
    learned: &LearnedMapStore,
    catalog: &MapCatalog,
    generated_at: i64,
) -> Result<ExportSummary, PackageError> {
    let maps_dir = output.join("maps");
    fs::create_dir_all(&maps_dir)?;
    let mut manifest_maps = Vec::new();
    let mut skipped_maze = 0;
    let mut missing_files = 0;
    let mut candidates = BTreeMap::new();

    for observed in learned.entries() {
        if !is_fixed_map_path(&observed.relative_path) {
            skipped_maze += 1;
            continue;
        }
        candidates.insert(
            normalized_relative_path(&observed.relative_path),
            ExportCandidate {
                relative_path: observed.relative_path.clone(),
                learned_name: Some(observed.name.clone()),
            },
        );
    }
    if let Some(game_dir) = game_dir {
        for relative_path in fixed_game_map_paths(game_dir)? {
            candidates
                .entry(normalized_relative_path(&relative_path))
                .or_insert(ExportCandidate {
                    relative_path,
                    learned_name: None,
                });
        }
    }

    for candidate in candidates.into_values() {
        let Some(source) = find_local_map(game_dir, data_dir, &candidate.relative_path) else {
            missing_files += 1;
            continue;
        };
        let Ok(bytes) = fs::read(&source) else {
            missing_files += 1;
            continue;
        };
        let Ok(map) = MapData::from_bytes(&bytes) else {
            missing_files += 1;
            continue;
        };
        let id = catalog
            .map_id_for_path(Path::new(&candidate.relative_path))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                format!(
                    "learned:{}",
                    normalized_relative_path(&candidate.relative_path)
                )
            });
        let name = catalog
            .entry(&id)
            .map(|entry| entry.name.clone())
            .or(candidate.learned_name)
            .unwrap_or_else(|| fallback_map_name(&candidate.relative_path));
        let file_name = cached_file_name(&candidate.relative_path);
        fs::write(maps_dir.join(&file_name), &bytes)?;
        manifest_maps.push(PackageMap {
            id,
            name,
            relative_path: candidate.relative_path,
            package_path: format!("maps/{file_name}"),
            width: map.width,
            height: map.height,
            file_size: bytes.len() as u64,
        });
    }

    let manifest = MapPackageManifest {
        format_version: FORMAT_VERSION,
        generated_at,
        maps: manifest_maps,
    };
    fs::write(
        output.join(MANIFEST_NAME),
        serde_json::to_string_pretty(&manifest)?,
    )?;
    Ok(ExportSummary {
        exported: manifest.maps.len(),
        skipped_maze,
        missing_files,
    })
}

struct ExportCandidate {
    relative_path: String,
    learned_name: Option<String>,
}

fn fixed_game_map_paths(game_dir: &Path) -> io::Result<Vec<String>> {
    let directory = game_dir.join("map").join("0");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_type()?.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let Some(file_name) = file_name.to_str() else {
            continue;
        };
        let relative_path = format!(r"map\0\{file_name}");
        if is_fixed_map_path(&relative_path) {
            let Ok(mut file) = fs::File::open(directory.join(file_name)) else {
                continue;
            };
            let mut signature = [0_u8; 3];
            if file.read_exact(&mut signature).is_err() || &signature != b"MAP" {
                continue;
            }
            paths.push(relative_path);
        }
    }
    paths.sort_by_key(|path| path.to_ascii_lowercase());
    Ok(paths)
}

fn normalized_relative_path(path: &str) -> String {
    path.trim()
        .replace('/', "\\")
        .trim_start_matches(".\\")
        .to_ascii_lowercase()
}

fn fallback_map_name(relative_path: &str) -> String {
    let file_name = relative_path.rsplit(['\\', '/']).next().unwrap_or("未知");
    let stem = file_name
        .rsplit_once('.')
        .map_or(file_name, |(stem, _)| stem);
    format!("地图 {stem}")
}

pub fn read_map_package(directory: &Path) -> Result<ValidatedPackage, PackageError> {
    let manifest_text = fs::read_to_string(directory.join(MANIFEST_NAME))?;
    let manifest: MapPackageManifest = serde_json::from_str(&manifest_text)?;
    validate_manifest(&manifest)?;
    let mut maps = Vec::with_capacity(manifest.maps.len());
    for metadata in &manifest.maps {
        let bytes = fs::read(directory.join(&metadata.package_path))?;
        let map = MapData::from_bytes(&bytes)
            .map_err(|error| PackageError::Invalid(format!("{}: {error}", metadata.name)))?;
        if map.width != metadata.width || map.height != metadata.height {
            return Err(PackageError::Invalid(format!(
                "{} dimensions do not match manifest",
                metadata.name
            )));
        }
        if bytes.len() as u64 != metadata.file_size {
            return Err(PackageError::Invalid(format!(
                "{} size does not match manifest",
                metadata.name
            )));
        }
        maps.push(ValidatedPackageMap {
            metadata: metadata.clone(),
            bytes,
        });
    }
    Ok(ValidatedPackage { maps })
}

pub fn install_imported_package(
    package: &ValidatedPackage,
    data_dir: &Path,
    learned: &mut LearnedMapStore,
    observed_at: i64,
) -> Result<ImportSummary, PackageError> {
    let shared_dir = data_dir.join("shared_maps");
    fs::create_dir_all(&shared_dir)?;
    for map in &package.maps {
        let target = shared_dir.join(cached_file_name(&map.metadata.relative_path));
        let temp = target.with_extension("dat.tmp");
        fs::write(&temp, &map.bytes)?;
        if target.exists() {
            fs::remove_file(&target)?;
        }
        fs::rename(temp, target)?;
        learned.observe(
            &map.metadata.relative_path,
            &map.metadata.name,
            observed_at,
            Some((
                map.metadata.width,
                map.metadata.height,
                map.metadata.file_size,
            )),
        );
    }
    learned.save()?;
    Ok(ImportSummary {
        imported: package.maps.len(),
    })
}

pub fn shared_map_path(data_dir: &Path, relative_path: &str) -> PathBuf {
    data_dir
        .join("shared_maps")
        .join(cached_file_name(relative_path))
}

fn validate_manifest(manifest: &MapPackageManifest) -> Result<(), PackageError> {
    if manifest.format_version != FORMAT_VERSION {
        return Err(PackageError::Invalid(format!(
            "unsupported format version {}",
            manifest.format_version
        )));
    }
    if manifest.maps.len() > 5000 {
        return Err(PackageError::Invalid("too many maps in package".to_owned()));
    }
    let mut seen = std::collections::HashSet::new();
    for map in &manifest.maps {
        if !is_fixed_map_path(&map.relative_path) {
            return Err(PackageError::Invalid(format!(
                "maze or unsupported map path: {}",
                map.relative_path
            )));
        }
        let expected = format!("maps/{}", cached_file_name(&map.relative_path));
        if map.package_path != expected {
            return Err(PackageError::Invalid(format!(
                "unsafe package path for {}",
                map.name
            )));
        }
        if !seen.insert(map.relative_path.to_ascii_lowercase()) {
            return Err(PackageError::Invalid(format!(
                "duplicate map binding: {}",
                map.relative_path
            )));
        }
    }
    Ok(())
}

fn find_local_map(
    game_dir: Option<&Path>,
    data_dir: &Path,
    relative_path: &str,
) -> Option<PathBuf> {
    if let Some(game_dir) = game_dir {
        let game_map = game_dir.join(relative_path);
        if game_map.is_file() {
            return Some(game_map);
        }
    }
    let shared = shared_map_path(data_dir, relative_path);
    if shared.is_file() {
        return Some(shared);
    }
    None
}

fn cached_file_name(relative_path: &str) -> String {
    relative_path
        .trim()
        .replace('/', "\\")
        .trim_start_matches(".\\")
        .replace('\\', "_")
        .to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use cg_guide::MapCatalog;
    use tempfile::tempdir;

    fn map_bytes(width: i32, height: i32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MAP");
        bytes.extend_from_slice(&[0_u8; 9]);
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.resize(20 + width as usize * height as usize * 6, 0);
        bytes
    }

    #[test]
    fn exported_package_contains_only_fixed_maps_and_round_trips() {
        let temp = tempdir().unwrap();
        let game_dir = temp.path().join("game");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(game_dir.join("map/0")).unwrap();
        fs::write(game_dir.join("map/0/54321.dat"), map_bytes(12, 8)).unwrap();
        fs::write(game_dir.join("map/0/54322.dat"), map_bytes(9, 7)).unwrap();
        let stale_shared = shared_map_path(&data_dir, r"map\0\54321.dat");
        fs::create_dir_all(stale_shared.parent().unwrap()).unwrap();
        fs::write(stale_shared, map_bytes(5, 5)).unwrap();
        let mut learned = LearnedMapStore::empty(data_dir.join("learned_maps.json"));
        learned.learn(r"map\0\54321.dat", "测试固定地图", 100);
        learned.learn(r"map\1\3\40000.dat", "随机迷宫", 100);
        let catalog = MapCatalog::bundled().unwrap().with_learned(&learned);
        let package = temp.path().join("share-pack");

        let summary = export_map_package(
            &package,
            Some(&game_dir),
            &data_dir,
            &learned,
            &catalog,
            200,
        )
        .unwrap();
        assert_eq!(
            (
                summary.exported,
                summary.skipped_maze,
                summary.missing_files
            ),
            (2, 1, 0)
        );
        assert!(package.join("maps/map_0_54321.dat").is_file());
        assert!(package.join("maps/map_0_54322.dat").is_file());
        assert!(!package.join("maps/map_1_3_40000.dat").exists());

        let reader = read_map_package(&package).unwrap();
        assert_eq!(reader.maps.len(), 2);
        let updated = reader
            .maps
            .iter()
            .find(|map| map.metadata.relative_path == r"map\0\54321.dat")
            .unwrap();
        assert_eq!((updated.metadata.width, updated.metadata.height), (12, 8));
        let unlearned = reader
            .maps
            .iter()
            .find(|map| map.metadata.relative_path == r"map\0\54322.dat")
            .unwrap();
        assert_eq!(unlearned.metadata.name, "地图 54322");
        let receiver = temp.path().join("receiver");
        let mut receiver_learned = LearnedMapStore::empty(receiver.join("learned_maps.json"));
        install_imported_package(&reader, &receiver, &mut receiver_learned, 300).unwrap();
        let cached = shared_map_path(&receiver, r"map\0\54322.dat");
        let imported = MapData::load(cached).unwrap();
        assert_eq!((imported.width, imported.height), (9, 7));
        assert_eq!(receiver_learned.entries().len(), 2);
        assert_eq!(
            receiver_learned
                .entries()
                .iter()
                .find(|map| map.relative_path == r"map\0\54321.dat")
                .unwrap()
                .width,
            Some(12)
        );
    }

    #[test]
    fn manifest_rejects_maze_bindings_and_path_traversal() {
        let mut manifest = MapPackageManifest {
            format_version: FORMAT_VERSION,
            generated_at: 0,
            maps: vec![PackageMap {
                id: "x".into(),
                name: "x".into(),
                relative_path: r"map\1\3\40000.dat".into(),
                package_path: "maps/map_1_3_40000.dat".into(),
                width: 1,
                height: 1,
                file_size: 26,
            }],
        };
        assert!(validate_manifest(&manifest).is_err());
        manifest.maps[0].relative_path = r"map\0\1.dat".into();
        manifest.maps[0].package_path = "../escape.dat".into();
        assert!(validate_manifest(&manifest).is_err());
    }

    #[test]
    fn shared_cache_maps_are_included_without_a_game_directory() {
        let temp = tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let cached = shared_map_path(&data_dir, r"map\0\65448.dat");
        fs::create_dir_all(cached.parent().unwrap()).unwrap();
        fs::write(cached, map_bytes(10, 6)).unwrap();
        let mut learned = LearnedMapStore::empty(data_dir.join("learned_maps.json"));
        learned.learn(r"map\0\65448.dat", "缓存地图", 100);
        let catalog = MapCatalog::bundled().unwrap().with_learned(&learned);
        let package = temp.path().join("shared-only-pack");

        let summary =
            export_map_package(&package, None, &data_dir, &learned, &catalog, 200).unwrap();

        assert_eq!(
            (
                summary.exported,
                summary.skipped_maze,
                summary.missing_files
            ),
            (1, 0, 0)
        );
        let reader = read_map_package(&package).unwrap();
        assert_eq!(reader.maps.len(), 1);
        assert_eq!(reader.maps[0].metadata.relative_path, r"map\0\65448.dat");
    }

    #[test]
    fn exports_every_real_fixed_map_when_a_game_directory_is_configured() {
        let Some(game_dir) = std::env::var_os("HEIMOWAN_MAP_CGDIR") else {
            return;
        };
        let game_dir = PathBuf::from(game_dir);
        let expected_paths = fixed_game_map_paths(&game_dir).unwrap();
        if expected_paths.is_empty() {
            return;
        }
        let temp = tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let learned = LearnedMapStore::empty(data_dir.join("learned_maps.json"));
        let catalog = MapCatalog::bundled().unwrap();
        let package = temp.path().join("all-fixed-maps");

        let summary = export_map_package(
            &package,
            Some(&game_dir),
            &data_dir,
            &learned,
            &catalog,
            200,
        )
        .unwrap();

        assert_eq!(summary.exported, expected_paths.len());
        assert_eq!(summary.missing_files, 0);
        let reader = read_map_package(&package).unwrap();
        assert_eq!(reader.maps.len(), expected_paths.len());
        assert!(reader
            .maps
            .iter()
            .all(|map| map.metadata.relative_path.starts_with(r"map\0\")));
    }
}
