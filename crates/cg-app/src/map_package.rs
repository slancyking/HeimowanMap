use cg_guide::{is_runtime_map_path, LearnedMapStore, MapCatalog};
use cg_map::MapData;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const FORMAT_VERSION: u32 = 1;
const MANIFEST_NAME: &str = "manifest.json";
const MANIFEST_SIZE_LIMIT: u64 = 16 * 1024 * 1024;
const MAX_MAP_COUNT: usize = 20_000;
const MAP_SIZE_LIMIT: u64 = 512 * 1024 * 1024;
const PACKAGE_SIZE_LIMIT: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapPackageManifest {
    pub format_version: u32,
    pub generated_at: i64,
    #[serde(default = "legacy_package_profile")]
    pub client_profile: String,
    pub maps: Vec<PackageMap>,
}

fn legacy_package_profile() -> String {
    cg_guide::BLUECG_PROFILE.to_owned()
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
    pub client_profile: String,
    pub maps: Vec<ValidatedPackageMap>,
}

#[derive(Debug)]
pub struct ExportSummary {
    pub exported: usize,
    pub missing_files: usize,
    pub skipped_unsupported: usize,
}

#[derive(Debug, Error)]
pub enum PackageError {
    #[error("unable to access map package: {0}")]
    Io(#[from] io::Error),
    #[error("invalid package manifest: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid compressed map package: {0}")]
    Zip(#[from] zip::result::ZipError),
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
    let Some(file_name) = output.file_name() else {
        return Err(PackageError::Invalid(
            "map package output path has no file name".to_owned(),
        ));
    };
    if output.is_dir() {
        return Err(PackageError::Invalid(
            "map package output must be a file, not a directory".to_owned(),
        ));
    }
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)?;
    }
    let mut temporary_name = file_name.to_os_string();
    temporary_name.push(".tmp");
    let temporary = output.with_file_name(temporary_name);
    if temporary.exists() {
        fs::remove_file(&temporary)?;
    }

    let result = write_map_archive(
        &temporary,
        game_dir,
        data_dir,
        learned,
        catalog,
        generated_at,
    );
    let summary = match result {
        Ok(summary) => summary,
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            return Err(error);
        }
    };
    if output.exists() {
        fs::remove_file(output)?;
    }
    fs::rename(&temporary, output)?;
    Ok(summary)
}

fn write_map_archive(
    output: &Path,
    game_dir: Option<&Path>,
    data_dir: &Path,
    learned: &LearnedMapStore,
    catalog: &MapCatalog,
    generated_at: i64,
) -> Result<ExportSummary, PackageError> {
    let file = fs::File::create(output)?;
    let mut archive = ZipWriter::new(file);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .unix_permissions(0o644);
    let mut manifest_maps = Vec::new();
    let mut missing_files = 0;
    let mut skipped_unsupported = 0;
    let mut candidates = BTreeMap::new();

    for observed in learned.entries() {
        if !is_runtime_map_path(&observed.relative_path) {
            skipped_unsupported += 1;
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
        for relative_path in all_game_map_paths(game_dir)? {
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
        archive.start_file(format!("maps/{file_name}"), options)?;
        archive.write_all(&bytes)?;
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
        client_profile: catalog.profile().to_owned(),
        maps: manifest_maps,
    };
    let manifest_json = serde_json::to_string_pretty(&manifest)?;
    archive.start_file(MANIFEST_NAME, options)?;
    archive.write_all(manifest_json.as_bytes())?;
    let file = archive.finish()?;
    file.sync_all()?;
    let summary = ExportSummary {
        exported: manifest.maps.len(),
        missing_files,
        skipped_unsupported,
    };
    Ok(summary)
}

struct ExportCandidate {
    relative_path: String,
    learned_name: Option<String>,
}

fn all_game_map_paths(game_dir: &Path) -> io::Result<Vec<String>> {
    let directory = game_dir.join("map");
    let entries = match fs::read_dir(&directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut paths = Vec::new();
    for entry in entries {
        collect_game_map_paths(game_dir, &entry?.path(), &mut paths)?;
    }
    paths.sort_by_key(|path| path.to_ascii_lowercase());
    Ok(paths)
}

fn collect_game_map_paths(
    game_dir: &Path,
    directory: &Path,
    paths: &mut Vec<String>,
) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_game_map_paths(game_dir, &entry.path(), paths)?;
            continue;
        }
        if !file_type.is_file() {
            continue;
        }

        let relative = entry
            .path()
            .strip_prefix(game_dir)
            .ok()
            .and_then(|path| path.to_str())
            .map(|path| path.replace('/', "\\"));
        let Some(relative_path) = relative else {
            continue;
        };
        // map 下任意合法相对路径的 .dat 都属于全量导出范围，不按目录层数或
        // 文件名格式猜测是否为迷宫；路径穿越和绝对路径样式不会进入导出包。
        if !is_runtime_map_path(&relative_path) {
            continue;
        }
        let Ok(mut file) = fs::File::open(entry.path()) else {
            continue;
        };
        let mut signature = [0_u8; 3];
        if file.read_exact(&mut signature).is_err() || &signature != b"MAP" {
            continue;
        }
        paths.push(relative_path);
    }
    Ok(())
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

pub fn read_map_package(input: &Path) -> Result<ValidatedPackage, PackageError> {
    if input.is_dir() {
        return read_map_directory(input);
    }
    if input.is_file() {
        if input
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(MANIFEST_NAME))
        {
            let Some(directory) = input.parent() else {
                return Err(PackageError::Invalid(
                    "legacy package manifest has no parent directory".to_owned(),
                ));
            };
            return read_map_directory(directory);
        }
        return read_map_archive(input);
    }
    Err(PackageError::Io(io::Error::new(
        io::ErrorKind::NotFound,
        format!("map package does not exist: {}", input.display()),
    )))
}

fn read_map_archive(path: &Path) -> Result<ValidatedPackage, PackageError> {
    let file = fs::File::open(path)?;
    let mut archive = ZipArchive::new(file)?;
    let manifest_bytes = read_archive_entry(&mut archive, MANIFEST_NAME, MANIFEST_SIZE_LIMIT)?;
    let manifest: MapPackageManifest = serde_json::from_slice(&manifest_bytes)?;
    validate_manifest(&manifest)?;
    let mut maps = Vec::with_capacity(manifest.maps.len());
    for metadata in &manifest.maps {
        let bytes = read_archive_entry(&mut archive, &metadata.package_path, metadata.file_size)?;
        maps.push(validate_package_map(metadata, bytes)?);
    }
    Ok(ValidatedPackage {
        client_profile: manifest.client_profile,
        maps,
    })
}

fn read_archive_entry<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>, PackageError> {
    let entry = archive.by_name(name).map_err(|error| match error {
        zip::result::ZipError::FileNotFound => {
            PackageError::Invalid(format!("compressed package is missing {name}"))
        }
        other => PackageError::Zip(other),
    })?;
    if entry.size() > limit {
        return Err(PackageError::Invalid(format!(
            "compressed package entry is too large: {name}"
        )));
    }
    let capacity = usize::try_from(entry.size())
        .map_err(|_| PackageError::Invalid(format!("entry is too large: {name}")))?;
    let mut bytes = Vec::with_capacity(capacity);
    entry.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(PackageError::Invalid(format!(
            "compressed package entry exceeds its limit: {name}"
        )));
    }
    Ok(bytes)
}

fn read_map_directory(directory: &Path) -> Result<ValidatedPackage, PackageError> {
    let manifest_text = fs::read_to_string(directory.join(MANIFEST_NAME))?;
    let manifest: MapPackageManifest = serde_json::from_str(&manifest_text)?;
    validate_manifest(&manifest)?;
    let mut maps = Vec::with_capacity(manifest.maps.len());
    for metadata in &manifest.maps {
        let bytes = fs::read(directory.join(&metadata.package_path))?;
        maps.push(validate_package_map(metadata, bytes)?);
    }
    Ok(ValidatedPackage {
        client_profile: manifest.client_profile,
        maps,
    })
}

fn validate_package_map(
    metadata: &PackageMap,
    bytes: Vec<u8>,
) -> Result<ValidatedPackageMap, PackageError> {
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
    Ok(ValidatedPackageMap {
        metadata: metadata.clone(),
        bytes,
    })
}

pub fn write_imported_package_files(
    package: &ValidatedPackage,
    data_dir: &Path,
) -> Result<Vec<PackageMap>, PackageError> {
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
    }
    Ok(package
        .maps
        .iter()
        .map(|map| map.metadata.clone())
        .collect())
}

pub fn record_imported_maps(
    maps: &[PackageMap],
    learned: &mut LearnedMapStore,
    observed_at: i64,
) -> Result<(), PackageError> {
    for map in maps {
        learned.observe_imported(
            &map.relative_path,
            &map.name,
            observed_at,
            Some((map.width, map.height, map.file_size)),
        );
        learned.mark_imported(&map.relative_path);
    }
    learned.save()?;
    Ok(())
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
    if manifest.client_profile.is_empty()
        || !manifest
            .client_profile
            .chars()
            .all(|value| value.is_ascii_lowercase() || value.is_ascii_digit() || value == '-')
    {
        return Err(PackageError::Invalid(
            "invalid client profile in package".to_owned(),
        ));
    }
    if manifest.maps.len() > MAX_MAP_COUNT {
        return Err(PackageError::Invalid("too many maps in package".to_owned()));
    }
    let mut seen = std::collections::HashSet::new();
    let mut total_size = 0_u64;
    for map in &manifest.maps {
        if !is_runtime_map_path(&map.relative_path) {
            return Err(PackageError::Invalid(format!(
                "unsupported map path: {}",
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
        if map.file_size == 0 || map.file_size > MAP_SIZE_LIMIT {
            return Err(PackageError::Invalid(format!(
                "unsupported map size for {}",
                map.name
            )));
        }
        total_size = total_size
            .checked_add(map.file_size)
            .filter(|size| *size <= PACKAGE_SIZE_LIMIT)
            .ok_or_else(|| PackageError::Invalid("map package is too large".to_owned()))?;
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

    #[test]
    fn manifests_without_a_client_profile_are_legacy_bluecg_packages() {
        let manifest: MapPackageManifest =
            serde_json::from_str(r#"{"format_version":1,"generated_at":0,"maps":[]}"#).unwrap();
        assert_eq!(manifest.client_profile, cg_guide::BLUECG_PROFILE);
    }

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
    fn full_package_exports_fixed_and_nested_maps_and_round_trips() {
        let temp = tempdir().unwrap();
        let game_dir = temp.path().join("game");
        let data_dir = temp.path().join("data");
        fs::create_dir_all(game_dir.join("map/0")).unwrap();
        fs::create_dir_all(game_dir.join("map/1/3")).unwrap();
        fs::create_dir_all(game_dir.join("map/2/7/extra")).unwrap();
        fs::write(game_dir.join("map/0/54321.dat"), map_bytes(12, 8)).unwrap();
        fs::write(game_dir.join("map/0/54322.dat"), map_bytes(9, 7)).unwrap();
        fs::write(game_dir.join("map/0/402.2.dat"), map_bytes(6, 5)).unwrap();
        fs::write(game_dir.join("map/1/3/40000.dat"), map_bytes(15, 11)).unwrap();
        fs::write(game_dir.join("map/2/7/extra/45000.dat"), map_bytes(8, 8)).unwrap();
        let stale_shared = shared_map_path(&data_dir, r"map\0\54321.dat");
        fs::create_dir_all(stale_shared.parent().unwrap()).unwrap();
        fs::write(stale_shared, map_bytes(5, 5)).unwrap();
        let mut learned = LearnedMapStore::empty(data_dir.join("learned_maps.json"));
        learned.learn(r"map\0\54321.dat", "测试固定地图", 100);
        learned.learn(r"map\1\3\40000.dat", "随机迷宫", 100);
        let catalog = MapCatalog::bundled().unwrap().with_learned(&learned);
        let package = temp.path().join("share-pack.hmmap");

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
                summary.missing_files,
                summary.skipped_unsupported
            ),
            (5, 0, 0)
        );
        assert!(package.is_file());
        let archive = ZipArchive::new(fs::File::open(&package).unwrap()).unwrap();
        let names: Vec<String> = archive
            .file_names()
            .map(|name| name.unwrap().into_owned())
            .collect();
        assert!(names.iter().any(|name| name == MANIFEST_NAME));
        assert!(names.iter().any(|name| name == "maps/map_0_54321.dat"));
        assert!(names.iter().any(|name| name == "maps/map_0_54322.dat"));
        assert!(names.iter().any(|name| name == "maps/map_0_402.2.dat"));
        assert!(names.iter().any(|name| name == "maps/map_1_3_40000.dat"));
        assert!(names
            .iter()
            .any(|name| name == "maps/map_2_7_extra_45000.dat"));

        let reader = read_map_package(&package).unwrap();
        assert_eq!(reader.client_profile, cg_guide::BLUECG_PROFILE);
        assert_eq!(reader.maps.len(), 5);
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
        let imported_metadata = write_imported_package_files(&reader, &receiver).unwrap();
        record_imported_maps(&imported_metadata, &mut receiver_learned, 300).unwrap();
        let cached = shared_map_path(&receiver, r"map\0\54322.dat");
        let imported = MapData::load(cached).unwrap();
        assert_eq!((imported.width, imported.height), (9, 7));
        assert_eq!(receiver_learned.entries().len(), 5);
        assert_eq!(
            receiver_learned
                .entries()
                .iter()
                .find(|map| map.relative_path == r"map\0\54321.dat")
                .unwrap()
                .width,
            Some(12)
        );
        let receiver_catalog = MapCatalog::bundled()
            .unwrap()
            .with_learned(&receiver_learned);
        let dynamic_path = Path::new(r"map\1\3\40000.dat");
        let imported_id = receiver_catalog.map_id_for_path(dynamic_path).unwrap();
        let imported_entry = receiver_catalog.entry(imported_id).unwrap();
        assert_eq!(imported_entry.name, "随机迷宫");
        assert_eq!(imported_entry.category, "已导入地图");
        assert_eq!(
            MapData::load(shared_map_path(&receiver, r"map\1\3\40000.dat"))
                .unwrap()
                .width,
            15
        );
    }

    #[test]
    fn manifest_accepts_full_runtime_paths_and_rejects_path_traversal() {
        let mut manifest = MapPackageManifest {
            format_version: FORMAT_VERSION,
            generated_at: 0,
            client_profile: cg_guide::BLUECG_PROFILE.to_owned(),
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
        assert!(validate_manifest(&manifest).is_ok());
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
        let package = temp.path().join("shared-only-pack.hmmap");

        let summary =
            export_map_package(&package, None, &data_dir, &learned, &catalog, 200).unwrap();

        assert_eq!(
            (
                summary.exported,
                summary.missing_files,
                summary.skipped_unsupported
            ),
            (1, 0, 0)
        );
        let reader = read_map_package(&package).unwrap();
        assert_eq!(reader.maps.len(), 1);
        assert_eq!(reader.maps[0].metadata.relative_path, r"map\0\65448.dat");
    }

    #[test]
    fn exports_every_real_map_when_a_game_directory_is_configured() {
        let Some(game_dir) = std::env::var_os("HEIMOWAN_MAP_CGDIR") else {
            return;
        };
        let game_dir = PathBuf::from(game_dir);
        let expected_paths = all_game_map_paths(&game_dir).unwrap();
        if expected_paths.is_empty() {
            return;
        }
        let temp = tempdir().unwrap();
        let data_dir = temp.path().join("data");
        let learned = LearnedMapStore::empty(data_dir.join("learned_maps.json"));
        let catalog = MapCatalog::bundled().unwrap();
        let package = temp.path().join("all-maps.hmmap");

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
        if expected_paths
            .iter()
            .any(|path| path.to_ascii_lowercase().starts_with(r"map\1\"))
        {
            assert!(reader.maps.iter().any(|map| {
                map.metadata
                    .relative_path
                    .to_ascii_lowercase()
                    .starts_with(r"map\1\")
            }));
        }
    }

    #[test]
    fn legacy_directory_packages_can_still_be_imported() {
        let temp = tempdir().unwrap();
        let package = temp.path().join("legacy-folder");
        fs::create_dir_all(package.join("maps")).unwrap();
        let bytes = map_bytes(4, 3);
        fs::write(package.join("maps/map_0_123.dat"), &bytes).unwrap();
        let manifest = MapPackageManifest {
            format_version: FORMAT_VERSION,
            generated_at: 1,
            client_profile: cg_guide::BLUECG_PROFILE.to_owned(),
            maps: vec![PackageMap {
                id: "learned:map\\0\\123.dat".to_owned(),
                name: "旧版地图".to_owned(),
                relative_path: r"map\0\123.dat".to_owned(),
                package_path: "maps/map_0_123.dat".to_owned(),
                width: 4,
                height: 3,
                file_size: bytes.len() as u64,
            }],
        };
        fs::write(
            package.join(MANIFEST_NAME),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();

        assert_eq!(read_map_package(&package).unwrap().maps.len(), 1);
        assert_eq!(
            read_map_package(&package.join(MANIFEST_NAME))
                .unwrap()
                .maps
                .len(),
            1
        );
    }
}
