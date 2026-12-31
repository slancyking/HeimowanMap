use crate::map_package::{
    export_map_package, read_map_package, record_imported_maps, shared_map_path,
    write_imported_package_files, ExportSummary, PackageMap,
};
use crate::map_source::{
    build_map_base, build_static_map_base, file_stamp, load_map_base, map_colors,
    merge_live_updates_into_imported, FileStamp, LoadedMapBase,
};
use cg_core::chinese::{game_text, ui_text, ChineseScript};
use cg_core::{Cell, ClientKind};
use cg_game::client::{available_clients, resource_profile};
use cg_guide::{
    normalize_annotation_map_key, AnnotationKind, AnnotationSchemeOrigin, AnnotationStore,
    CoordinatePrecision, GatheringLibrary, GatheringPack, GatheringSkill, LearnedMapStore,
    MapAnnotation, MapBinding, MapCatalog, MapEntry, MapRoute, MarkerOrigin, MarkerPackage,
    MarkerPackageMap, MarkerPackageMarker, MarkerPackageRoute, NavigationRejection,
    PersonalLocationStore, RouteDirection, RouteStyle, MARKER_PACKAGE_FORMAT,
    MARKER_PACKAGE_SCHEMA_VERSION, PERSONAL_SCHEME_ID,
};
use cg_map::{GraphicCatalogCache, MapData, MapPixels, StaticMap, StaticMapCache};
use cg_route::{
    map_graph_id_from_key, PocketMatchStatus, PocketStorageKind, StaticMapDirectory, WorldMapGraph,
};
use cg_ui::view_model::{
    AnnotationSchemeMapView, AnnotationSchemeView, AnnotationView, GatheringItemView,
    GatheringLocationView, GatheringPointView, GatheringRecordView, GatheringSourceView,
    GatheringView, LibraryMapView, LibrarySearchTarget, MapExitView, MapRouteView, MapScene,
    OfflineMapView, StairPoint,
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

type PackageExportResult = (ExportSummary, PathBuf);
type PackageImportResult = (Vec<PackageMap>, i64);

/// Copy data written by older builds into the portable program directory. Legacy files are
/// never modified or removed; after this one-time copy every read and write uses `target`.
pub(crate) fn migrate_legacy_data(legacy: &Path, target: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(target)?;
    let marker = target.join(".legacy-map-data-migrated");
    if marker.is_file() {
        return Ok(());
    }
    for file in [
        "learned_maps.json",
        "map_annotations.json",
        "personal_gathering.json",
    ] {
        let source = legacy.join(file);
        let destination = target.join(file);
        if source.is_file() && !destination.exists() {
            std::fs::copy(source, destination)?;
        }
    }
    for directory in ["shared_maps", "gathering_icons"] {
        let source = legacy.join(directory);
        let destination = target.join(directory);
        if source.is_dir() && !destination.exists() {
            copy_directory(&source, &destination)?;
        }
    }
    std::fs::write(marker, b"1")?;
    Ok(())
}

fn copy_directory(source: &Path, destination: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(destination)?;
    for entry in std::fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        if file_type.is_symlink() {
            continue;
        }
        let target = destination.join(entry.file_name());
        if file_type.is_dir() {
            copy_directory(&entry.path(), &target)?;
        } else if file_type.is_file() {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

struct OfflineLoaded {
    id: String,
    relative_path: String,
    name: String,
    category: String,
    base: LoadedMapBase,
    revision: u64,
    local_path: Option<PathBuf>,
    local_stamp: Option<FileStamp>,
    shared_stamp: Option<FileStamp>,
}

#[derive(Clone, PartialEq, Eq)]
struct LibraryCacheKey {
    query: String,
    gathering_filter: Option<GatheringSkill>,
    script: ChineseScript,
    catalog_revision: u64,
    game_dir: Option<PathBuf>,
    asset_stamp: Option<std::time::SystemTime>,
}

struct LibraryResultsCache {
    key: LibraryCacheKey,
    results: Arc<Vec<LibraryMapView>>,
}

pub(crate) struct GuideState {
    data_dir: PathBuf,
    library_profile: ClientKind,
    catalog: MapCatalog,
    learned_store: LearnedMapStore,
    library: GatheringLibrary,
    library_open: bool,
    library_reveal_request: u64,
    library_query: String,
    library_gathering_filter: Option<GatheringSkill>,
    offline: Option<OfflineLoaded>,
    offline_cache: GraphicCatalogCache,
    static_maps: Option<StaticMapCache>,
    library_message: Option<String>,
    library_cache: RefCell<Option<LibraryResultsCache>>,
    #[cfg(test)]
    library_catalog_lookups: std::cell::Cell<usize>,
    catalog_revision: u64,
    gathering_open: bool,
    gathering_skill: GatheringSkill,
    gathering_item: Option<String>,
    gathering_message: Option<String>,
    package_status: Option<String>,
    package_export: Option<Receiver<Result<PackageExportResult, String>>>,
    package_import: Option<Receiver<Result<PackageImportResult, String>>>,
    annotations: AnnotationStore,
    selected_annotation_scheme: String,
    last_saved_route_id: Option<String>,
    route_save_revision: u64,
    scene_revision: u64,
}

impl GuideState {
    pub fn load(data_dir: PathBuf) -> Self {
        #[cfg(test)]
        let library_profile = ClientKind::BlueCg;
        #[cfg(not(test))]
        let library_profile = compiled_library_profile();
        Self::load_for_profile(data_dir, library_profile)
    }

    pub(crate) fn load_for_profile(data_dir: PathBuf, library_profile: ClientKind) -> Self {
        let learned_store = LearnedMapStore::load(data_dir.join("learned_maps.json"));
        let base_catalog = augment_catalog_for_profile(
            MapCatalog::bundled_for_profile(library_profile.id())
                .expect("bundled map catalog is valid"),
            library_profile,
        );
        let catalog = base_catalog.with_learned(&learned_store);
        let personal_path = data_dir.join("personal_gathering.json");
        let personal_store = PersonalLocationStore::load(&personal_path);
        let bundled = GatheringPack::bundled_for_profile(library_profile.id())
            .expect("bundled gathering pack is valid");
        let pack = crate::content::load_gathering_pack_or(&data_dir, library_profile, bundled);
        let default_gathering_skill = pack.available_skills().first().copied().unwrap_or_default();
        let library =
            GatheringLibrary::from_pack(pack).with_personal(personal_store.locations().to_vec());
        let annotations = AnnotationStore::load(data_dir.join("map_annotations.json"));
        Self {
            data_dir,
            library_profile,
            catalog,
            learned_store,
            library,
            library_open: false,
            library_reveal_request: 0,
            library_query: String::new(),
            library_gathering_filter: None,
            offline: None,
            offline_cache: GraphicCatalogCache::default(),
            static_maps: (library_profile == ClientKind::BlueCg)
                .then(bundled_static_archive)
                .flatten()
                .map(|archive| StaticMapCache::new(archive, 4)),
            library_message: None,
            library_cache: RefCell::new(None),
            #[cfg(test)]
            library_catalog_lookups: std::cell::Cell::new(0),
            catalog_revision: 1,
            gathering_open: false,
            gathering_skill: default_gathering_skill,
            gathering_item: None,
            gathering_message: None,
            package_status: None,
            package_export: None,
            package_import: None,
            annotations,
            selected_annotation_scheme: PERSONAL_SCHEME_ID.to_owned(),
            last_saved_route_id: None,
            route_save_revision: 0,
            scene_revision: 100_000,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn static_map(&mut self, id: i32) -> Option<Arc<StaticMap>> {
        let cache = self.static_maps.as_mut()?;
        match cache.load(id) {
            Ok(map) => Some(map),
            Err(cg_map::StaticMapError::NotFound { .. }) => None,
            Err(error) => {
                log::warn!(
                    target: "heimowan_map::map",
                    "[静态地图] 读取失败：map={id}，错误={error}"
                );
                None
            }
        }
    }

    pub fn library_profile(&self) -> ClientKind {
        self.library_profile
    }

    fn base_catalog(&self) -> MapCatalog {
        augment_catalog_for_profile(
            MapCatalog::bundled_for_profile(self.library_profile.id())
                .expect("bundled map catalog is valid"),
            self.library_profile,
        )
    }

    fn catalog_for_library(&self, game_dir: Option<&Path>) -> Cow<'_, MapCatalog> {
        #[cfg(test)]
        self.library_catalog_lookups
            .set(self.library_catalog_lookups.get() + 1);
        let mut catalog = Cow::Borrowed(&self.catalog);
        if self.library_profile == ClientKind::MainlandClassic3000 {
            let catalog = catalog.to_mut();
            let assets = game_dir.map(scan_map_assets).unwrap_or_default();
            let installed: std::collections::HashSet<String> = assets
                .iter()
                .map(|asset| asset.relative_path.to_ascii_lowercase())
                .collect();
            catalog.retain_entries(|entry| {
                entry.bindings.iter().any(|binding| {
                    binding
                        .profile
                        .eq_ignore_ascii_case(self.library_profile.id())
                        && installed.contains(&binding.relative_path.to_ascii_lowercase())
                }) || entry.id.contains(":learned:")
            });
            for asset in assets {
                if catalog
                    .map_id_for_path(Path::new(&asset.relative_path))
                    .is_some()
                {
                    continue;
                }
                let suffix = asset.relative_path.replace('\\', "/");
                catalog.add_entry(MapEntry {
                    id: format!("{}:{suffix}", self.library_profile.id()),
                    name: format!("地图 {}", asset.stem),
                    aliases: vec![asset.file_name],
                    category: "本机地图".to_owned(),
                    region: String::new(),
                    bindings: vec![MapBinding {
                        profile: self.library_profile.id().to_owned(),
                        relative_path: asset.relative_path,
                    }],
                });
            }
        }
        catalog
    }

    pub fn gathering(&self) -> &GatheringLibrary {
        &self.library
    }

    pub fn library_open(&self) -> bool {
        self.library_open
    }

    pub fn library_reveal_request(&self) -> u64 {
        self.library_reveal_request
    }

    pub fn library_query(&self) -> &str {
        &self.library_query
    }

    pub fn library_message(&self) -> Option<&str> {
        self.library_message.as_deref()
    }

    pub fn open_library(&mut self) {
        self.library_open = true;
        self.library_reveal_request = self.library_reveal_request.wrapping_add(1);
        self.library_message = None;
    }

    pub fn close_library(&mut self) {
        self.library_open = false;
    }

    pub fn set_library_query(&mut self, query: String) {
        self.library_query = query;
        self.library_message = None;
    }

    pub fn library_gathering_filter(&self) -> Option<GatheringSkill> {
        self.library_gathering_filter
    }

    pub fn set_library_gathering_filter(&mut self, filter: Option<GatheringSkill>) {
        self.library_gathering_filter =
            filter.filter(|skill| self.library.pack().available_skills().contains(skill));
    }

    pub fn set_gathering_open(&mut self, open: bool) {
        self.gathering_open = open;
        self.gathering_message = None;
    }

    pub fn set_gathering_skill(&mut self, skill: GatheringSkill) {
        if self.gathering_skill != skill && self.library.pack().available_skills().contains(&skill)
        {
            self.gathering_skill = skill;
            self.gathering_item = None;
            self.gathering_message = None;
        }
    }

    pub fn select_gathering_item(&mut self, item_id: Option<String>) {
        self.gathering_item = match item_id {
            Some(item_id) if self.gathering_item.as_deref() == Some(item_id.as_str()) => None,
            other => other,
        };
        self.gathering_message = None;
    }

    pub fn set_gathering_message(&mut self, message: Option<String>) {
        self.gathering_message = message;
    }

    pub fn package_status(&self) -> Option<&str> {
        self.package_status.as_deref()
    }

    pub fn set_package_status(&mut self, status: impl Into<String>) {
        self.package_status = Some(status.into());
    }

    pub fn package_export_in_progress(&self) -> bool {
        self.package_export.is_some()
    }

    pub fn package_import_in_progress(&self) -> bool {
        self.package_import.is_some()
    }

    pub fn poll_package_export(&mut self) {
        let Some(receiver) = self.package_export.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("导出线程意外中断".to_owned()),
        };
        self.package_export = None;
        match result {
            Ok((summary, output)) => {
                self.package_status = Some(format!(
                    "已导出 {} 张地图到 {}；{} 张地图缺少或无法读取本地文件{}",
                    summary.exported,
                    output.display(),
                    summary.missing_files,
                    if summary.skipped_unsupported == 0 {
                        String::new()
                    } else {
                        format!("，跳过 {} 条无效路径记录", summary.skipped_unsupported)
                    }
                ));
            }
            Err(error) => {
                self.package_status = Some(format!("导出地图包失败：{error}"));
            }
        }
    }

    pub fn export_package(&mut self, output: &Path, game_dir: Option<&Path>, generated_at: i64) {
        if self.package_export.is_some() || self.package_import.is_some() {
            self.package_status = Some("地图包正在处理中，请稍候…".to_owned());
            return;
        }
        let output = output.to_path_buf();
        let game_dir = game_dir.map(Path::to_path_buf);
        let data_dir = self.data_dir.clone();
        let learned = self.learned_store.clone();
        let catalog = self.catalog.clone();
        self.package_status = Some(format!("正在全量导出地图到 {}…", output.display()));
        let (sender, receiver) = mpsc::channel();
        self.package_export = Some(receiver);
        thread::spawn(move || {
            let result = export_map_package(
                &output,
                game_dir.as_deref(),
                &data_dir,
                &learned,
                &catalog,
                generated_at,
            )
            .map(|summary| (summary, output))
            .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
    }

    pub fn poll_package_import(&mut self) {
        let Some(receiver) = self.package_import.as_ref() else {
            return;
        };
        let result = match receiver.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("导入线程意外中断".to_owned()),
        };
        self.package_import = None;
        match result {
            Ok((maps, imported_at)) => {
                match record_imported_maps(&maps, &mut self.learned_store, imported_at) {
                    Ok(()) => {
                        self.catalog = self.base_catalog().with_learned(&self.learned_store);
                        self.catalog_revision += 1;
                        self.package_status = Some(format!(
                            "已导入 {} 张地图，可在地图库中查找，并会作为主地图底图点亮地图",
                            maps.len()
                        ));
                    }
                    Err(error) => {
                        self.package_status = Some(format!("导入地图包失败：{error}"));
                    }
                }
            }
            Err(error) => {
                self.package_status = Some(format!("导入地图包失败：{error}"));
            }
        }
    }

    pub fn import_package(&mut self, package_path: &Path, imported_at: i64) {
        if self.package_export.is_some() || self.package_import.is_some() {
            self.package_status = Some("地图包正在处理中，请稍候…".to_owned());
            return;
        }
        let package_path = package_path.to_path_buf();
        let data_dir = self.data_dir.clone();
        let expected_profile = self.library_profile.id().to_owned();
        self.package_status = Some(format!("正在导入地图包 {}…", package_path.display()));
        let (sender, receiver) = mpsc::channel();
        self.package_import = Some(receiver);
        thread::spawn(move || {
            let result = read_map_package(&package_path)
                .map_err(|error| error.to_string())
                .and_then(|package| {
                    if package.client_profile != expected_profile {
                        return Err(format!(
                            "地图包属于 {}，当前地图库只接受 {}",
                            package.client_profile, expected_profile
                        ));
                    }
                    write_imported_package_files(&package, &data_dir)
                        .map(|maps| (maps, imported_at))
                        .map_err(|error| error.to_string())
                });
            let _ = sender.send(result);
        });
    }

    // Search includes marker and scheme names even when their layers are hidden.
    fn save_annotation_changes(&mut self, updated: AnnotationStore) -> std::io::Result<()> {
        updated.save()?;
        self.annotations = updated;
        *self.library_cache.get_mut() = None;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_annotation(
        &mut self,
        scheme_id: &str,
        map_key: &str,
        kind: AnnotationKind,
        cell: Cell,
        name: &str,
        note: &str,
        now: i64,
    ) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("标注名称不能为空".to_owned());
        }
        if cell.east < 0 || cell.south < 0 {
            return Err("标注坐标不能为负数".to_owned());
        }
        if self.annotations.scheme(scheme_id).is_none() {
            return Err("标记方案不存在，请重新选择".to_owned());
        }
        let mut suffix = self.annotations.all().len() + 1;
        let id = loop {
            let candidate = format!("annotation:{now}:{suffix}");
            if self.annotations.get(&candidate).is_none() {
                break candidate;
            }
            suffix += 1;
        };
        let mut updated = self.annotations.clone();
        updated
            .add(
                scheme_id,
                MapAnnotation {
                    id,
                    scheme_id: scheme_id.to_owned(),
                    map_key: map_key.to_owned(),
                    kind,
                    cell,
                    name: name.to_owned(),
                    note: note.trim().to_owned(),
                    created_at: now,
                    updated_at: now,
                },
            )
            .map_err(str::to_owned)?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标注：{error}"))
    }

    pub fn update_annotation(
        &mut self,
        id: &str,
        kind: AnnotationKind,
        name: &str,
        note: &str,
        now: i64,
    ) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated
            .update(id, kind, name.to_owned(), note.to_owned(), now)
            .map_err(|error| error.to_owned())?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标注：{error}"))
    }

    pub fn delete_annotation(&mut self, id: &str) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated.delete(id).map_err(|error| error.to_owned())?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标注：{error}"))
    }

    pub fn select_annotation_scheme(&mut self, id: &str) -> Result<(), String> {
        if self.annotations.scheme(id).is_none() {
            return Err("标记方案不存在".to_owned());
        }
        self.selected_annotation_scheme = id.to_owned();
        Ok(())
    }

    pub fn selected_annotation_scheme(&self) -> &str {
        &self.selected_annotation_scheme
    }

    pub fn last_saved_route_id(&self) -> Option<&str> {
        self.last_saved_route_id.as_deref()
    }

    pub fn route_save_revision(&self) -> u64 {
        self.route_save_revision
    }

    pub fn create_annotation_scheme(&mut self, name: &str, now: i64) -> Result<String, String> {
        let mut updated = self.annotations.clone();
        let id = updated
            .create_scheme(name, AnnotationSchemeOrigin::Local, now)
            .map_err(str::to_owned)?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标记方案：{error}"))?;
        self.selected_annotation_scheme = id.clone();
        Ok(id)
    }

    pub fn rename_annotation_scheme(&mut self, id: &str, name: &str) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated.rename_scheme(id, name).map_err(str::to_owned)?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标记方案：{error}"))
    }

    pub fn delete_annotation_scheme(&mut self, id: &str) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated.delete_scheme(id).map_err(str::to_owned)?;
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存标记方案：{error}"))?;
        if self.selected_annotation_scheme == id {
            self.selected_annotation_scheme = PERSONAL_SCHEME_ID.to_owned();
        }
        Ok(())
    }

    pub fn set_annotation_scheme_active(
        &mut self,
        scheme_id: &str,
        active: bool,
    ) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated
            .set_scheme_active(scheme_id, active)
            .map_err(str::to_owned)?;
        updated
            .save()
            .map_err(|error| format!("无法保存方案显示状态：{error}"))?;
        self.annotations = updated;
        Ok(())
    }

    pub fn set_annotation_map_active(
        &mut self,
        scheme_id: &str,
        map_key: &str,
        active: bool,
    ) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated
            .set_map_active(scheme_id, map_key, active)
            .map_err(str::to_owned)?;
        updated
            .save()
            .map_err(|error| format!("无法保存方案地图状态：{error}"))?;
        self.annotations = updated;
        Ok(())
    }

    pub fn annotation_scheme_views(&self, map_key: Option<&str>) -> Vec<AnnotationSchemeView> {
        let current_key = map_key.map(normalize_annotation_map_key);
        self.annotations
            .schemes()
            .iter()
            .map(|scheme| {
                let current_map_count = current_key
                    .as_ref()
                    .and_then(|map_key| scheme.maps.get(map_key))
                    .map(|map| map.annotations.len())
                    .unwrap_or_default();
                let current_map_routes = current_key
                    .as_ref()
                    .and_then(|map_key| scheme.maps.get(map_key))
                    .map(|map| map.routes.len())
                    .unwrap_or_default();
                let total_routes = scheme.maps.values().map(|map| map.routes.len()).sum();
                AnnotationSchemeView {
                    id: scheme.id.clone(),
                    name: scheme.name.clone(),
                    origin: scheme.origin,
                    active: scheme.enabled,
                    total_count: scheme.annotation_count(),
                    total_routes,
                    map_count: scheme.map_count(),
                    current_map_count,
                    current_map_routes,
                    maps: scheme
                        .maps
                        .iter()
                        .map(|(map_key, map)| {
                            let map_id = self
                                .catalog
                                .map_id_for_path(Path::new(map_key))
                                .map(str::to_owned);
                            AnnotationSchemeMapView {
                                map_key: map_key.clone(),
                                map_id: map_id.clone(),
                                name: map_id
                                    .as_deref()
                                    .and_then(|id| self.catalog.entry(id))
                                    .map(|entry| entry.name.clone())
                                    .unwrap_or_else(|| map_key.clone()),
                                marker_count: map.annotations.len(),
                                route_count: map.routes.len(),
                                active: map.active,
                                is_current_map: current_key.as_deref() == Some(map_key.as_str()),
                            }
                        })
                        .collect(),
                    color: scheme_color(&scheme.id),
                }
            })
            .collect()
    }

    pub fn annotation_views(&self, map_key: &str) -> Vec<AnnotationView> {
        self.annotations
            .for_map(map_key)
            .into_iter()
            .map(|annotation| self.annotation_view(annotation))
            .collect()
    }

    pub fn route_views(&self, map_key: &str) -> Vec<MapRouteView> {
        let key = normalize_annotation_map_key(map_key);
        let mut views = Vec::new();
        for scheme in self.annotations.schemes() {
            if !scheme.enabled {
                continue;
            }
            let Some(map) = scheme.maps.get(&key) else {
                continue;
            };
            if !map.active {
                continue;
            }
            for route in &map.routes {
                views.push(MapRouteView {
                    id: route.id.clone(),
                    scheme_id: scheme.id.clone(),
                    scheme_name: scheme.name.clone(),
                    name: route.name.clone(),
                    note: route.note.clone(),
                    waypoints: route.waypoints.clone(),
                    direction: route.direction,
                    style: route.style,
                    visible: route.visible,
                    accent: scheme_color(&scheme.id),
                    editing: false,
                });
            }
        }
        views
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_annotation_route(
        &mut self,
        route_id: Option<&str>,
        scheme_id: &str,
        map_key: &str,
        name: &str,
        note: &str,
        waypoints: Vec<Cell>,
        direction: RouteDirection,
        style: RouteStyle,
        now: i64,
    ) -> Result<String, String> {
        if name.trim().is_empty() {
            return Err("路线名称不能为空".to_owned());
        }
        if waypoints.len() < 2 {
            return Err("路线至少需要两个路径点".to_owned());
        }
        let mut updated = self.annotations.clone();
        let id = if let Some(id) = route_id {
            let mut route = updated
                .routes_for_map(scheme_id, map_key)
                .into_iter()
                .find(|route| route.id == id)
                .cloned()
                .ok_or_else(|| "路线不存在或不属于指定的地图和标记方案".to_owned())?;
            route.name = name.trim().to_owned();
            route.note = note.trim().to_owned();
            route.waypoints = waypoints;
            route.direction = direction;
            route.style = style;
            route.updated_at = now;
            updated.update_route(route).map_err(str::to_owned)?;
            id.to_owned()
        } else {
            let mut suffix = updated.route_count() + 1;
            let id = loop {
                let candidate = format!("route:{now}:{suffix}");
                if updated.get_route(&candidate).is_none() {
                    break candidate;
                }
                suffix += 1;
            };
            updated
                .add_route(
                    scheme_id,
                    map_key,
                    MapRoute {
                        id: id.clone(),
                        name: name.trim().to_owned(),
                        note: note.trim().to_owned(),
                        waypoints,
                        direction,
                        style,
                        visible: true,
                        created_at: now,
                        updated_at: now,
                    },
                )
                .map_err(str::to_owned)?;
            id
        };
        if let Err(error) = updated.save() {
            self.last_saved_route_id = None;
            self.route_save_revision = self.route_save_revision.wrapping_add(1);
            return Err(format!("无法保存路线：{error}"));
        }
        self.annotations = updated;
        self.last_saved_route_id = Some(id.clone());
        self.route_save_revision = self.route_save_revision.wrapping_add(1);
        Ok(id)
    }

    pub fn set_route_visible(&mut self, id: &str, visible: bool) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        let mut route = updated
            .get_route(id)
            .cloned()
            .ok_or_else(|| "路线不存在".to_owned())?;
        route.visible = visible;
        updated.update_route(route).map_err(str::to_owned)?;
        updated
            .save()
            .map_err(|error| format!("无法保存路线显示状态：{error}"))?;
        self.annotations = updated;
        Ok(())
    }

    pub fn delete_route(&mut self, id: &str) -> Result<(), String> {
        let mut updated = self.annotations.clone();
        updated.delete_route(id).map_err(str::to_owned)?;
        updated
            .save()
            .map_err(|error| format!("无法删除路线：{error}"))?;
        self.annotations = updated;
        Ok(())
    }

    fn all_annotation_views(&self, map_key: &str) -> Vec<AnnotationView> {
        let map_key = normalize_annotation_map_key(map_key);
        self.annotations
            .all()
            .iter()
            .filter(|annotation| normalize_annotation_map_key(&annotation.map_key) == map_key)
            .map(|annotation| self.annotation_view(annotation))
            .collect()
    }

    fn annotation_view(&self, annotation: &MapAnnotation) -> AnnotationView {
        let scheme = self
            .annotations
            .scheme(&annotation.scheme_id)
            .expect("annotations always belong to a scheme");
        AnnotationView {
            id: annotation.id.clone(),
            scheme_id: scheme.id.clone(),
            scheme_name: scheme.name.clone(),
            scheme_color: scheme_color(&scheme.id),
            kind: annotation.kind,
            cell: annotation.cell,
            name: annotation.name.clone(),
            note: annotation.note.clone(),
        }
    }

    pub fn export_marker_scheme(
        &mut self,
        output: &Path,
        scheme_id: &str,
        current_map_only: bool,
        package_name: &str,
    ) {
        let result =
            self.try_export_marker_scheme(output, scheme_id, current_map_only, package_name);
        match result {
            Ok((map_count, marker_count, route_count)) => {
                self.package_status = Some(format!(
                    "已导出标记方案：{} 张地图、{} 个标记、{} 条路线",
                    map_count, marker_count, route_count
                ));
            }
            Err(error) => {
                self.package_status = Some(format!("导出标记方案失败：{error}"));
            }
        }
    }

    fn try_export_marker_scheme(
        &self,
        output: &Path,
        scheme_id: &str,
        current_map_only: bool,
        package_name: &str,
    ) -> Result<(usize, usize, usize), String> {
        let package = self.build_marker_package(scheme_id, current_map_only, package_name)?;
        let marker_count = package.maps.iter().map(|map| map.markers.len()).sum();
        let route_count = package.maps.iter().map(|map| map.routes.len()).sum();
        let text = package
            .to_json()
            .map_err(|error| format!("无法生成标记方案：{error}"))?;
        fs::write(output, text).map_err(|error| format!("无法写入文件：{error}"))?;
        Ok((package.maps.len(), marker_count, route_count))
    }

    fn build_marker_package(
        &self,
        scheme_id: &str,
        current_map_only: bool,
        package_name: &str,
    ) -> Result<MarkerPackage, String> {
        let scheme = self
            .annotations
            .scheme(scheme_id)
            .ok_or_else(|| "标记方案不存在".to_owned())?;
        let current_key = self
            .offline
            .as_ref()
            .map(|loaded| normalize_annotation_map_key(&loaded.relative_path));
        if current_map_only && current_key.is_none() {
            return Err("当前没有打开的地图".to_owned());
        }
        let mut grouped: BTreeMap<String, MarkerPackageMap> = BTreeMap::new();
        for annotation in self.annotations.for_scheme(scheme_id) {
            let normalized = normalize_annotation_map_key(&annotation.map_key);
            if current_map_only && current_key.as_deref() != Some(normalized.as_str()) {
                continue;
            }
            let entry = grouped.entry(normalized).or_insert_with(|| {
                let known = self.catalog.map_id_for_path(Path::new(&annotation.map_key));
                MarkerPackageMap {
                    map_id: known.map(str::to_owned),
                    map_key: annotation.map_key.clone(),
                    map_name: known
                        .and_then(|id| self.catalog.entry(id))
                        .map(|entry| entry.name.clone())
                        .unwrap_or_else(|| annotation.map_key.clone()),
                    markers: Vec::new(),
                    routes: Vec::new(),
                }
            });
            entry.markers.push(MarkerPackageMarker {
                kind: annotation.kind,
                cell: annotation.cell,
                name: annotation.name.clone(),
                note: annotation.note.clone(),
            });
        }
        for (normalized, map) in &scheme.maps {
            if current_map_only && current_key.as_deref() != Some(normalized.as_str()) {
                continue;
            }
            if map.routes.is_empty() {
                continue;
            }
            let entry = grouped.entry(normalized.clone()).or_insert_with(|| {
                let known = self.catalog.map_id_for_path(Path::new(normalized));
                MarkerPackageMap {
                    map_id: known.map(str::to_owned),
                    map_key: normalized.clone(),
                    map_name: known
                        .and_then(|id| self.catalog.entry(id))
                        .map(|entry| entry.name.clone())
                        .unwrap_or_else(|| normalized.clone()),
                    markers: Vec::new(),
                    routes: Vec::new(),
                }
            });
            entry
                .routes
                .extend(map.routes.iter().map(|route| MarkerPackageRoute {
                    name: route.name.clone(),
                    note: route.note.clone(),
                    waypoints: route.waypoints.clone(),
                    direction: route.direction,
                    style: route.style,
                    visible: route.visible,
                }));
        }
        let maps: Vec<MarkerPackageMap> = grouped.into_values().collect();
        if maps.is_empty() {
            return Err(if current_map_only {
                "这个方案在当前地图没有标记".to_owned()
            } else {
                "这个方案还没有标记".to_owned()
            });
        }
        let package = MarkerPackage {
            format: MARKER_PACKAGE_FORMAT.to_owned(),
            schema_version: MARKER_PACKAGE_SCHEMA_VERSION,
            name: if package_name.trim().is_empty() {
                scheme.name.clone()
            } else {
                package_name.trim().to_owned()
            },
            maps,
        };
        package.validate().map_err(str::to_owned)?;
        Ok(package)
    }

    pub fn marker_export_plaintext(
        &self,
        scheme_id: &str,
    ) -> Option<cg_ui::view_model::MarkerExportPlaintext> {
        let scheme = self.annotations.scheme(scheme_id)?;
        let all_text = self
            .build_marker_package(scheme_id, false, &scheme.name)
            .ok()?
            .to_json()
            .ok()?;
        let current_text = self
            .build_marker_package(scheme_id, true, &scheme.name)
            .ok()
            .and_then(|package| package.to_json().ok());
        Some(cg_ui::view_model::MarkerExportPlaintext {
            scheme_id: scheme_id.to_owned(),
            all_text,
            current_text,
        })
    }

    pub fn import_marker_scheme(&mut self, input: &Path, imported_at: i64) {
        let result = self.try_import_marker_scheme(input, imported_at);
        self.report_marker_import(result);
    }

    pub fn import_marker_scheme_text(&mut self, text: &str, imported_at: i64) {
        let result = if text.len() > 4 * 1024 * 1024 {
            Err("粘贴内容过大，不是有效的标记方案".to_owned())
        } else {
            MarkerPackage::parse(text)
                .map_err(str::to_owned)
                .and_then(|package| self.import_marker_package(package, imported_at))
        };
        self.report_marker_import(result);
    }

    fn report_marker_import(
        &mut self,
        result: Result<(String, usize, usize, usize, usize), String>,
    ) {
        match result {
            Ok((name, map_count, marker_count, route_count, skipped)) => {
                self.package_status = Some(format!(
                    "已导入方案“{}”：{} 张地图、{} 个标记、{} 条路线{}；可在上方勾选叠加",
                    name,
                    map_count,
                    marker_count,
                    route_count,
                    if skipped == 0 {
                        String::new()
                    } else {
                        format!("，跳过 {} 张本机无法识别的地图", skipped)
                    }
                ));
            }
            Err(error) => {
                self.package_status = Some(format!("导入标记方案失败：{error}"));
            }
        }
    }

    fn try_import_marker_scheme(
        &mut self,
        input: &Path,
        imported_at: i64,
    ) -> Result<(String, usize, usize, usize, usize), String> {
        const MAX_PACKAGE_BYTES: u64 = 4 * 1024 * 1024;
        let metadata = fs::metadata(input).map_err(|error| format!("无法读取文件：{error}"))?;
        if metadata.len() > MAX_PACKAGE_BYTES {
            return Err("文件过大，不是有效的标记方案".to_owned());
        }
        let text = fs::read_to_string(input)
            .map_err(|error| format!("文件不是有效的 UTF-8 文本：{error}"))?;
        let package = MarkerPackage::parse(&text).map_err(str::to_owned)?;
        self.import_marker_package(package, imported_at)
    }

    fn import_marker_package(
        &mut self,
        package: MarkerPackage,
        imported_at: i64,
    ) -> Result<(String, usize, usize, usize, usize), String> {
        let mut resolved: BTreeMap<
            String,
            (String, Vec<MarkerPackageMarker>, Vec<MarkerPackageRoute>),
        > = BTreeMap::new();
        let mut skipped = 0_usize;
        for exported_map in &package.maps {
            let by_id = exported_map.map_id.as_deref().and_then(|id| {
                self.catalog.entry(id).and_then(|entry| {
                    entry
                        .binding_for_profile(self.catalog.profile())
                        .map(str::to_owned)
                })
            });
            let local_key = by_id.or_else(|| {
                self.catalog
                    .map_id_for_path(Path::new(&exported_map.map_key))
                    .and_then(|id| self.catalog.entry(id))
                    .and_then(|entry| {
                        entry
                            .binding_for_profile(self.catalog.profile())
                            .map(str::to_owned)
                    })
            });
            let Some(local_key) = local_key else {
                skipped += 1;
                continue;
            };
            let normalized = normalize_annotation_map_key(&local_key);
            let target = resolved
                .entry(normalized)
                .or_insert_with(|| (local_key.clone(), Vec::new(), Vec::new()));
            target.1.extend(exported_map.markers.iter().cloned());
            target.2.extend(exported_map.routes.iter().cloned());
        }
        if resolved.is_empty() {
            return Err("方案中的地图都无法在本机地图目录中识别".to_owned());
        }
        if resolved
            .values()
            .map(|(_, markers, _)| markers.len())
            .sum::<usize>()
            > cg_guide::marker_package::MAX_MARKER_PACKAGE_MARKERS
        {
            return Err("方案包含的标记过多".to_owned());
        }

        let mut updated = self.annotations.clone();
        let name = updated.available_scheme_name(&package.name);
        let scheme_id = updated
            .create_scheme(&name, AnnotationSchemeOrigin::Imported, imported_at)
            .map_err(str::to_owned)?;
        let mut suffix = updated.all().len() + 1;
        let mut marker_count = 0;
        let mut route_count = 0;
        for (map_key, (_, markers, routes)) in &resolved {
            for marker in markers {
                let id = loop {
                    let candidate = format!("annotation:{imported_at}:{suffix}");
                    suffix += 1;
                    if updated.get(&candidate).is_none() {
                        break candidate;
                    }
                };
                updated
                    .add(
                        &scheme_id,
                        MapAnnotation {
                            id,
                            scheme_id: scheme_id.clone(),
                            map_key: map_key.clone(),
                            kind: marker.kind,
                            cell: marker.cell,
                            name: marker.name.trim().to_owned(),
                            note: marker.note.trim().to_owned(),
                            created_at: imported_at,
                            updated_at: imported_at,
                        },
                    )
                    .map_err(str::to_owned)?;
                marker_count += 1;
            }
            for route in routes {
                let id = loop {
                    let candidate = format!("route:{imported_at}:{suffix}");
                    suffix += 1;
                    if updated.get_route(&candidate).is_none() {
                        break candidate;
                    }
                };
                updated
                    .add_route(
                        &scheme_id,
                        map_key,
                        MapRoute {
                            id,
                            name: route.name.trim().to_owned(),
                            note: route.note.trim().to_owned(),
                            waypoints: route.waypoints.clone(),
                            direction: route.direction,
                            style: route.style,
                            visible: route.visible,
                            created_at: imported_at,
                            updated_at: imported_at,
                        },
                    )
                    .map_err(str::to_owned)?;
                route_count += 1;
            }
        }
        self.save_annotation_changes(updated)
            .map_err(|error| format!("无法保存导入的方案：{error}"))?;
        self.selected_annotation_scheme = scheme_id;
        Ok((name, resolved.len(), marker_count, route_count, skipped))
    }

    pub fn map_id_for_path(&self, relative_path: &str) -> Option<&str> {
        self.catalog.map_id_for_path(Path::new(relative_path))
    }

    pub fn resolve_map_name(&self, name: &str) -> Option<(String, String, String)> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        let entry = self.catalog.search(name).into_iter().next()?;
        let path = entry
            .binding_for_profile(self.catalog.profile())?
            .to_owned();
        Some((entry.id.clone(), path, entry.name.clone()))
    }

    pub fn known_map_choices(&self) -> Vec<(String, String)> {
        self.catalog
            .entries()
            .iter()
            .map(|entry| (entry.id.clone(), entry.name.clone()))
            .collect()
    }

    pub fn catalog_revision(&self) -> u64 {
        self.catalog_revision
    }

    #[cfg(test)]
    pub fn learned_entries(&self) -> &[cg_guide::LearnedMap] {
        self.learned_store.entries()
    }

    pub fn learn_runtime_map(
        &mut self,
        game_dir: Option<&Path>,
        relative_path: &str,
        name: &str,
        now: i64,
    ) {
        let info = game_dir.and_then(|directory| runtime_map_info(directory, relative_path));
        if !self.learned_store.observe(relative_path, name, now, info) {
            return;
        }
        let _ = self.learned_store.save();
        let base = self.base_catalog();
        self.catalog = base.with_learned(&self.learned_store);
        self.catalog_revision += 1;
    }

    pub fn library_results(
        &self,
        game_dir: Option<&Path>,
        script: ChineseScript,
    ) -> Arc<Vec<LibraryMapView>> {
        let asset_stamp = library_asset_stamp(game_dir);
        let key = LibraryCacheKey {
            query: self.library_query.clone(),
            gathering_filter: self.library_gathering_filter,
            script,
            catalog_revision: self.catalog_revision,
            game_dir: game_dir.map(Path::to_path_buf),
            asset_stamp,
        };
        if let Some(cached) = self.library_cache.borrow().as_ref() {
            if cached.key == key {
                return Arc::clone(&cached.results);
            }
        }
        let catalog = self.catalog_for_library(game_dir);
        let gathering_counts = self.library.counts_by_map(self.library_gathering_filter);
        let mut entries: Vec<&MapEntry> = catalog.search(&self.library_query);
        let mut annotation_matches: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        let mut search_targets: BTreeMap<&str, LibrarySearchTarget> = BTreeMap::new();
        let query = self.library_query.trim().to_lowercase();
        let folded_query = game_text(&query, ChineseScript::Simplified).to_lowercase();
        if !query.is_empty() {
            for item in self.library.pack().items() {
                let location_notes = self
                    .library
                    .locations_for_item(&item.id)
                    .into_iter()
                    .map(|location| {
                        format!(
                            "{} {}",
                            location.place,
                            game_text(&location.note, ChineseScript::Simplified)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let haystack = format!(
                    "{} {} {} {}",
                    item.name.to_lowercase(),
                    game_text(&item.name, ChineseScript::Simplified).to_lowercase(),
                    item.aliases.join(" ").to_lowercase(),
                    location_notes.to_lowercase()
                )
                .to_lowercase();
                if haystack.contains(&query) || haystack.contains(&folded_query) {
                    for location in self.library.locations_for_item(&item.id) {
                        if let Some(entry) = catalog.entry(&location.map_id) {
                            if !entries.iter().any(|existing| existing.id == entry.id) {
                                entries.push(entry);
                            }
                            let replace_target = match search_targets.get(entry.id.as_str()) {
                                None => true,
                                Some(LibrarySearchTarget::GatheringRecord(existing)) => {
                                    self.library
                                        .location(existing)
                                        .and_then(|existing_location| existing_location.cell())
                                        .is_none()
                                        && location.cell().is_some()
                                }
                                Some(LibrarySearchTarget::Annotation(_)) => false,
                            };
                            if replace_target {
                                search_targets.insert(
                                    entry.id.as_str(),
                                    LibrarySearchTarget::GatheringRecord(location.id.clone()),
                                );
                            }
                        }
                    }
                }
            }
            for scheme in self.annotations.schemes() {
                let name = scheme.name.to_lowercase();
                let folded_name = game_text(&name, ChineseScript::Simplified).to_lowercase();
                if !name.contains(&query) && !folded_name.contains(&folded_query) {
                    continue;
                }
                for annotation in self.annotations.for_scheme(&scheme.id) {
                    let Some(map_id) = catalog.map_id_for_path(Path::new(&annotation.map_key))
                    else {
                        continue;
                    };
                    let Some(entry) = catalog.entry(map_id) else {
                        continue;
                    };
                    if !entries.iter().any(|existing| existing.id == entry.id) {
                        entries.push(entry);
                    }
                    let label = format!("方案：{}", scheme.name);
                    let names = annotation_matches.entry(entry.id.as_str()).or_default();
                    if !names.iter().any(|existing| existing == &label) {
                        names.push(label);
                    }
                }
            }
            for annotation in self.annotations.all() {
                let name = annotation.name.to_lowercase();
                let folded_name = game_text(&name, ChineseScript::Simplified).to_lowercase();
                if !name.contains(&query) && !folded_name.contains(&folded_query) {
                    continue;
                }
                let Some(map_id) = catalog.map_id_for_path(Path::new(&annotation.map_key)) else {
                    continue;
                };
                let Some(entry) = catalog.entry(map_id) else {
                    continue;
                };
                if !entries.iter().any(|existing| existing.id == entry.id) {
                    entries.push(entry);
                }
                search_targets
                    .entry(entry.id.as_str())
                    .or_insert_with(|| LibrarySearchTarget::Annotation(annotation.id.clone()));
                let names = annotation_matches.entry(entry.id.as_str()).or_default();
                if !names.iter().any(|existing| existing == &annotation.name) {
                    names.push(annotation.name.clone());
                }
            }
        }
        let results: Vec<LibraryMapView> = entries
            .into_iter()
            .map(|entry| {
                let gathering = gathering_counts
                    .get(&entry.id.to_ascii_lowercase())
                    .copied()
                    .unwrap_or((0, 0, 0));
                let static_available = self.library_profile == ClientKind::BlueCg
                    && entry
                        .binding_for_profile(self.library_profile.id())
                        .and_then(map_graph_id_from_key)
                        .or_else(|| map_graph_id_from_key(&entry.id))
                        .is_some_and(|id| {
                            self.static_maps
                                .as_ref()
                                .is_some_and(|cache| cache.archive().canonical_line(id).is_some())
                        });
                map_result(
                    entry,
                    game_dir,
                    &self.data_dir,
                    gathering,
                    annotation_matches
                        .get(entry.id.as_str())
                        .cloned()
                        .unwrap_or_default(),
                    search_targets.get(entry.id.as_str()).cloned(),
                    script,
                    self.library_profile.id(),
                    static_available,
                )
            })
            .collect();
        let results = Arc::new(results);
        *self.library_cache.borrow_mut() = Some(LibraryResultsCache {
            key,
            results: Arc::clone(&results),
        });
        results
    }

    pub fn open_library_map(
        &mut self,
        map_id: &str,
        game_dir: Option<&Path>,
        dark_mode: bool,
    ) -> Result<(), String> {
        if let Some(loaded) = self.offline.as_ref().filter(|loaded| loaded.id == map_id) {
            let local_path = game_dir.map(|directory| directory.join(&loaded.relative_path));
            let local_stamp = local_path.as_deref().and_then(file_stamp);
            let shared_stamp = file_stamp(&shared_map_path(&self.data_dir, &loaded.relative_path));
            if loaded.local_path == local_path
                && loaded.local_stamp == local_stamp
                && loaded.shared_stamp == shared_stamp
            {
                return Ok(());
            }
        }
        let catalog = self.catalog_for_library(game_dir);
        let profile = self.library_profile;
        let (entry_id, entry_name, entry_category, relative_path) =
            if let Some(entry) = catalog.entry(map_id) {
                let relative_path = entry
                    .binding_for_profile(profile.id())
                    .ok_or_else(|| "这个地图条目尚未绑定本机文件".to_owned())?;
                (
                    entry.id.clone(),
                    entry.name.clone(),
                    entry.category.clone(),
                    relative_path.to_owned(),
                )
            } else if profile == ClientKind::BlueCg {
                // Graph exit cards can open installed BlueCG maps that are not
                // part of the curated searchable catalog. Keep them out of the
                // catalog listing, but resolve the canonical static map path on
                // demand so every explicit exit target remains inspectable.
                let node_id = map_graph_id_from_key(map_id)
                    .filter(|id| map_id == format!("{}:map/0/{id}.dat", ClientKind::BlueCg.id()))
                    .ok_or_else(|| "地图目录中找不到这个条目".to_owned())?;
                let node = WorldMapGraph::bundled()
                    .node(node_id)
                    .ok_or_else(|| "地图目录中找不到这个条目".to_owned())?;
                (
                    map_id.to_owned(),
                    node.name.clone(),
                    "传送地图".to_owned(),
                    format!("map\\0\\{node_id}.dat"),
                )
            } else {
                return Err("地图目录中找不到这个条目".to_owned());
            };
        let shared = shared_map_path(&self.data_dir, &relative_path);
        let resources = resource_profile(profile);
        let local_path = game_dir.map(|directory| directory.join(&relative_path));
        let local_stamp = local_path.as_deref().and_then(file_stamp);
        let shared_stamp = file_stamp(&shared);
        let static_map = if profile == ClientKind::BlueCg {
            map_graph_id_from_key(&relative_path).and_then(|id| self.static_map(id))
        } else {
            None
        };
        let load_local = || {
            local_path
                .as_deref()
                .filter(|path| profile == ClientKind::BlueCg && path.is_file())
                .and_then(|path| MapData::load(path).ok())
        };
        let base = if let Some(static_map) = static_map {
            let local_map = load_local();
            let imported_map = shared
                .is_file()
                .then(|| MapData::load(&shared).ok())
                .flatten();
            let resource_dir = game_dir.unwrap_or(&self.data_dir);
            build_static_map_base(
                &static_map,
                local_map.as_ref(),
                imported_map.as_ref(),
                resource_dir,
                resources.as_ref(),
                dark_mode,
                &mut self.offline_cache,
                None,
            )
        } else if shared.is_file() {
            let resource_dir = game_dir.unwrap_or(&self.data_dir);
            // As in the live view, a size mismatch makes the imported map unusable.
            // The library can still open an import without a readable local map.
            let map = match (load_local(), MapData::load(&shared)) {
                (Some(local), Ok(imported)) => {
                    merge_live_updates_into_imported(&local, &imported).unwrap_or(local)
                }
                (Some(local), Err(_)) => local,
                (None, Ok(imported)) => imported,
                (None, Err(error)) => return Err(format!("无法读取固定地图：{error}")),
            };
            let mut base = build_map_base(
                resource_dir,
                &map,
                resources.as_ref(),
                dark_mode,
                &mut self.offline_cache,
                None,
            );
            if profile == ClientKind::BlueCg {
                if let Some(map_id) = map_graph_id_from_key(&relative_path) {
                    WorldMapGraph::bundled().name_teleports(map_id, &mut base.teleports);
                }
            }
            base
        } else {
            let game_dir =
                game_dir.ok_or_else(|| format!("尚未设置 {} 游戏目录", profile.display_name()))?;
            let mut base = load_map_base(
                game_dir,
                &relative_path,
                resources.as_ref(),
                dark_mode,
                &mut self.offline_cache,
                None,
            )
            .map_err(|error| format!("无法读取固定地图：{error}"))?;
            if profile == ClientKind::BlueCg {
                if let Some(map_id) = map_graph_id_from_key(&relative_path) {
                    WorldMapGraph::bundled().name_teleports(map_id, &mut base.teleports);
                }
            }
            base
        };
        self.scene_revision += 1;
        self.offline = Some(OfflineLoaded {
            id: entry_id,
            relative_path,
            name: entry_name,
            category: entry_category,
            base,
            revision: self.scene_revision,
            local_path,
            local_stamp,
            shared_stamp,
        });
        self.library_message = None;
        Ok(())
    }

    pub fn open_library_error(&mut self, message: String) {
        self.offline = None;
        self.library_message = Some(message);
    }

    pub fn offline_view(
        &self,
        visible: bool,
        skill: Option<GatheringSkill>,
        script: ChineseScript,
    ) -> Option<OfflineMapView> {
        let loaded = self.offline.as_ref()?;
        let gathering_records = if visible {
            gathering_records(
                &self.library,
                &self.data_dir,
                &loaded.id,
                skill,
                None,
                script,
            )
        } else {
            Vec::new()
        };
        let gathering = gathering_records
            .iter()
            .filter_map(gathering_point_from_record)
            .collect();
        let scene = MapScene {
            revision: loaded.revision,
            key: format!("library:{}", loaded.id),
            pixels: Arc::clone(&loaded.base.pixels),
            terrain: Arc::clone(&loaded.base.terrain),
            stairs: loaded
                .base
                .stairs
                .iter()
                .map(|(cell, kind)| StairPoint {
                    cell: *cell,
                    kind: *kind,
                })
                .collect(),
            teleports: loaded.base.teleports.clone(),
            npcs: Vec::new(),
            ground_items: Vec::new(),
            clues: Vec::new(),
            gathering,
        };
        let annotations = self.annotation_views(&loaded.relative_path);
        let all_annotations = self.all_annotation_views(&loaded.relative_path);
        let routes = self.route_views(&loaded.relative_path);
        let static_exits = if self.library_profile == ClientKind::BlueCg {
            map_graph_id_from_key(&loaded.relative_path)
                .map(|map_id| library_exit_views(WorldMapGraph::bundled(), map_id, script))
        } else {
            None
        };
        Some(OfflineMapView {
            id: loaded.id.clone(),
            map_key: loaded.relative_path.clone(),
            name: ui_text(&loaded.name, script),
            category: ui_text(&loaded.category, script),
            scene: Arc::new(scene),
            gathering_records,
            annotations,
            all_annotations,
            routes,
            static_exits,
        })
    }

    pub fn recolor_offline(&mut self, dark_mode: bool) {
        let Some(loaded) = self.offline.as_mut() else {
            return;
        };
        self.scene_revision += 1;
        loaded.base.pixels = Arc::new(MapPixels::from_kinds(
            loaded.base.terrain.width() as usize,
            loaded.base.terrain.height() as usize,
            loaded.base.terrain.kinds(),
            map_colors(dark_mode),
        ));
        loaded.revision = self.scene_revision;
    }

    pub fn gathering_view(
        &self,
        current_map_id: Option<&str>,
        script: ChineseScript,
    ) -> GatheringView {
        let selected = self.gathering_item.as_deref();
        let items = self
            .library
            .pack()
            .items_by_skill(self.gathering_skill)
            .into_iter()
            .map(|item| {
                let mut locations: Vec<GatheringLocationView> = self
                    .library
                    .locations_for_item(&item.id)
                    .into_iter()
                    .map(|location| {
                        let is_current_map = current_map_id
                            .is_some_and(|current| current.eq_ignore_ascii_case(&location.map_id));
                        let map_name = self
                            .catalog
                            .entry(&location.map_id)
                            .map(|entry| entry.display_name(script))
                            .unwrap_or_else(|| game_text(&location.place, script));
                        let source = self
                            .library
                            .pack()
                            .source(&location.source_id)
                            .map(|source| source.title.clone())
                            .unwrap_or_else(|| {
                                if location.origin == MarkerOrigin::Personal {
                                    ui_text("我的标记", script)
                                } else {
                                    ui_text("内置资料", script)
                                }
                            });
                        GatheringLocationView {
                            id: location.id.clone(),
                            map_id: location.map_id.clone(),
                            map_name,
                            // Guide content is authored in Traditional Chinese;
                            // convert it through game_text just like item names.
                            place: game_text(&location.place, script),
                            east: location.east,
                            south: location.south,
                            precision: location.precision,
                            note: game_text(&location.note, script),
                            source,
                            origin: location.origin,
                            is_current_map,
                            can_navigate: location.can_navigate(),
                        }
                    })
                    .collect();
                // The pack already stores rows in the guide's authored order.
                // A stable partition keeps that order while still bringing the
                // player's current map to the top.
                locations.sort_by_key(|location| !location.is_current_map);
                GatheringItemView {
                    id: item.id.clone(),
                    name: item.display_name(script),
                    level: item.level,
                    level_label: if item.level_label.is_empty() {
                        item.level.to_string()
                    } else {
                        item.level_label.clone()
                    },
                    aliases: item
                        .aliases
                        .iter()
                        .map(|alias| game_text(alias, script))
                        .collect(),
                    color: item.color,
                    icon_key: item.icon_key.clone(),
                    icon_path: local_icon_path(&self.data_dir, item),
                    special: item.special,
                    locations,
                }
            })
            .collect();
        GatheringView {
            open: self.gathering_open,
            skill: self.gathering_skill,
            available_skills: self.library.pack().available_skills(),
            selected_item: selected.map(str::to_owned),
            items,
            sources: self
                .library
                .pack()
                .sources()
                .iter()
                .map(|source| GatheringSourceView {
                    title: source.title.clone(),
                    url: source.url.clone(),
                    attribution: source.attribution.clone(),
                })
                .collect(),
            message: self
                .gathering_message
                .as_deref()
                .map(|text| ui_text(text, script)),
        }
    }

    pub fn gathering_navigation_target(
        &self,
        location_id: &str,
        current_map_id: Option<&str>,
    ) -> Result<Cell, GatheringNavError> {
        let current = current_map_id.ok_or(GatheringNavError::NoCurrentMap)?;
        self.library
            .navigation_target(location_id, current)
            .map_err(|reason| GatheringNavError::Rejected {
                reason,
                location: self.library.location(location_id).map(|location| {
                    (
                        location.map_id.clone(),
                        location.place.clone(),
                        location.precision,
                    )
                }),
            })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum GatheringNavError {
    NoCurrentMap,
    Rejected {
        reason: NavigationRejection,
        location: Option<(String, String, CoordinatePrecision)>,
    },
}

fn augment_catalog_for_profile(mut catalog: MapCatalog, profile: ClientKind) -> MapCatalog {
    if profile != ClientKind::BlueCg {
        return catalog;
    }
    for descriptor in StaticMapDirectory::bundled().entries() {
        let existing_id = descriptor
            .existing_catalog_id
            .clone()
            .unwrap_or_else(|| descriptor.canonical_catalog_id());
        match descriptor.match_status {
            PocketMatchStatus::NumericIdAndExistingBinding => {
                catalog.add_alias(&existing_id, &descriptor.web_name);
                for alias in &descriptor.aliases {
                    catalog.add_alias(&existing_id, alias);
                }
            }
            PocketMatchStatus::NumericIdWithNewCanonicalBinding => {
                let Some(relative_path) = descriptor.relative_path.as_deref() else {
                    continue;
                };
                if let Some(existing_id) = descriptor.existing_catalog_id.as_deref() {
                    catalog.add_binding(existing_id, ClientKind::BlueCg.id(), relative_path);
                    catalog.add_alias(existing_id, &descriptor.web_name);
                    for alias in &descriptor.aliases {
                        catalog.add_alias(existing_id, alias);
                    }
                } else {
                    let display_name = descriptor.suggested_display_name();
                    let mut aliases = BTreeSet::new();
                    if descriptor.web_name != display_name {
                        aliases.insert(descriptor.web_name.clone());
                    }
                    aliases.extend(descriptor.aliases.iter().cloned());
                    catalog.add_entry(MapEntry {
                        id: existing_id,
                        name: display_name,
                        aliases: aliases.into_iter().collect(),
                        category: match descriptor.storage_kind {
                            PocketStorageKind::Travel | PocketStorageKind::PackDirect => {
                                "静态地图".to_owned()
                            }
                            PocketStorageKind::PackRoom => "静态房间".to_owned(),
                        },
                        region: String::new(),
                        bindings: vec![MapBinding {
                            profile: ClientKind::BlueCg.id().to_owned(),
                            relative_path: relative_path.to_owned(),
                        }],
                    });
                }
            }
            PocketMatchStatus::TraditionalToSimplifiedNameOnly
            | PocketMatchStatus::AmbiguousNameNotGuessed
            | PocketMatchStatus::Unmatched => {}
        }
    }
    catalog
}

fn scheme_color(id: &str) -> [u8; 3] {
    const COLORS: [[u8; 3]; 8] = [
        [47, 143, 112],
        [203, 126, 45],
        [55, 132, 201],
        [157, 94, 194],
        [209, 81, 108],
        [42, 154, 178],
        [134, 143, 48],
        [190, 92, 57],
    ];
    let hash = id.bytes().fold(0_usize, |hash, byte| {
        hash.wrapping_mul(33) ^ usize::from(byte)
    });
    COLORS[hash % COLORS.len()]
}

fn library_exit_views(
    graph: &WorldMapGraph,
    map_id: i32,
    script: ChineseScript,
) -> Vec<MapExitView> {
    struct Group {
        name: String,
        cells: Vec<Cell>,
        all_cautious: bool,
    }

    let mut groups = BTreeMap::<Option<i32>, Group>::new();
    for edge in graph.outgoing(map_id) {
        if edge.target == Some(map_id) {
            // Same-map warps are not relationships between maps.
            continue;
        }
        let name = match edge.target {
            Some(target) => graph
                .node(target)
                .map(|node| node.name.clone())
                .unwrap_or_else(|| format!("地图 {target}")),
            None => edge.label.clone().unwrap_or_else(|| "未知目标".to_owned()),
        };
        let group = groups.entry(edge.target).or_insert_with(|| Group {
            name,
            cells: Vec::new(),
            all_cautious: true,
        });
        group.cells.push(edge.cell);
        group.all_cautious &= edge.evidence.has_caution();
    }

    let mut exits: Vec<MapExitView> = groups
        .into_iter()
        .map(|(target_id, mut group)| {
            group.cells.sort();
            group.cells.dedup();
            MapExitView {
                target_id,
                target_catalog_id: target_id
                    .map(|id| format!("{}:map/0/{id}.dat", ClientKind::BlueCg.id())),
                target_name: ui_text(&group.name, script),
                cells: group.cells,
                caution: group.all_cautious,
            }
        })
        .collect();
    exits.sort_by(|left, right| {
        (&left.target_name, left.target_id).cmp(&(&right.target_name, right.target_id))
    });
    exits
}

#[allow(clippy::too_many_arguments)]
fn map_result(
    entry: &MapEntry,
    game_dir: Option<&Path>,
    data_dir: &Path,
    gathering: (usize, usize, usize),
    annotation_matches: Vec<String>,
    search_target: Option<LibrarySearchTarget>,
    script: ChineseScript,
    profile: &str,
    static_available: bool,
) -> LibraryMapView {
    let relative_path = entry.binding_for_profile(profile).unwrap_or("").to_owned();
    let available = static_available
        || (!relative_path.is_empty()
            && (shared_map_path(data_dir, &relative_path).is_file()
                || game_dir.is_some_and(|directory| directory.join(&relative_path).is_file())));
    let (gathering_count, gathering_pins, gathering_ranges) = gathering;
    LibraryMapView {
        id: entry.id.clone(),
        name: entry.display_name(script),
        category: ui_text(&entry.category, script),
        region: ui_text(&entry.region, script),
        relative_path,
        available,
        gathering_count,
        gathering_pins,
        gathering_ranges,
        annotation_matches,
        search_target,
    }
}

pub(crate) fn gathering_points(
    library: &GatheringLibrary,
    data_dir: &Path,
    map_id: &str,
    skill: Option<GatheringSkill>,
    selected_item: Option<&str>,
    script: ChineseScript,
) -> Vec<GatheringPointView> {
    gathering_records(library, data_dir, map_id, skill, selected_item, script)
        .iter()
        .filter_map(gathering_point_from_record)
        .collect()
}

pub(crate) fn gathering_records(
    library: &GatheringLibrary,
    data_dir: &Path,
    map_id: &str,
    skill: Option<GatheringSkill>,
    selected_item: Option<&str>,
    script: ChineseScript,
) -> Vec<GatheringRecordView> {
    library
        .markers_for_map(map_id, skill, selected_item)
        .into_iter()
        .map(|marker| GatheringRecordView {
            key: marker.location.id.clone(),
            item_id: marker.item.id.clone(),
            name: marker.item.display_name(script),
            level: marker.item.level,
            cell: marker.location.cell(),
            precision: marker.location.precision,
            origin: marker.location.origin,
            place: game_text(&marker.location.place, script),
            note: game_text(&marker.location.note, script),
            color: marker.item.color,
            icon_key: marker.item.icon_key.clone(),
            icon_path: local_icon_path(data_dir, marker.item),
        })
        .collect()
}

fn gathering_point_from_record(record: &GatheringRecordView) -> Option<GatheringPointView> {
    Some(GatheringPointView {
        key: record.key.clone(),
        item_id: record.item_id.clone(),
        name: record.name.clone(),
        level: record.level,
        cell: record.cell?,
        precision: record.precision,
        origin: record.origin,
        place: record.place.clone(),
        note: record.note.clone(),
        color: record.color,
        icon_key: record.icon_key.clone(),
        icon_path: record.icon_path.clone(),
    })
}

fn local_icon_path(data_dir: &Path, item: &cg_guide::GatheringItem) -> Option<PathBuf> {
    let key = item
        .icon_key
        .clone()
        .unwrap_or_else(|| item.id.replace(':', "_"));
    if key.is_empty()
        || !key
            .chars()
            .all(|value| value.is_ascii_alphanumeric() || matches!(value, '_' | '-'))
    {
        return None;
    }
    let mut directories = vec![data_dir.join("gathering_icons")];
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
    {
        directories.push(exe_dir.join("assets").join("gathering"));
    }
    directories.into_iter().find_map(|directory| {
        ["gif", "png"].iter().find_map(|extension| {
            let path = directory.join(format!("{key}.{extension}"));
            path.is_file().then_some(path)
        })
    })
}

struct MapAsset {
    relative_path: String,
    stem: String,
    file_name: String,
}

fn bundled_static_archive() -> Option<Arc<cg_map::StaticMapArchive>> {
    #[cfg(feature = "client-bluecg")]
    {
        Some(cg_map::bundled_bluecg_static_maps())
    }
    #[cfg(not(feature = "client-bluecg"))]
    {
        None
    }
}

#[cfg_attr(test, allow(dead_code))]
fn compiled_library_profile() -> ClientKind {
    let clients = available_clients();
    if clients.len() == 1 {
        clients[0]
    } else {
        // client-all is a development regression build. Its product map
        // library remains the original BlueCG library.
        ClientKind::BlueCg
    }
}

fn library_asset_stamp(game_dir: Option<&Path>) -> Option<std::time::SystemTime> {
    let map_dir = game_dir?.join("map");
    fs::metadata(map_dir).ok()?.modified().ok()
}

fn scan_map_assets(game_dir: &Path) -> Vec<MapAsset> {
    fn visit(root: &Path, directory: &Path, output: &mut Vec<MapAsset>) {
        let Ok(entries) = fs::read_dir(directory) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, output);
                continue;
            }
            let is_dat = path
                .extension()
                .and_then(|value| value.to_str())
                .is_some_and(|value| value.eq_ignore_ascii_case("dat"));
            if !is_dat || map_asset_info(&path).is_none() {
                continue;
            }
            let Ok(relative) = path.strip_prefix(root) else {
                continue;
            };
            let relative_path = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\\");
            let Some(file_name) = path.file_name().and_then(|value| value.to_str()) else {
                continue;
            };
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or(file_name)
                .to_owned();
            output.push(MapAsset {
                relative_path,
                stem,
                file_name: file_name.to_owned(),
            });
        }
    }

    let mut assets = Vec::new();
    visit(game_dir, &game_dir.join("map"), &mut assets);
    assets.sort_by(|left, right| {
        left.relative_path
            .to_ascii_lowercase()
            .cmp(&right.relative_path.to_ascii_lowercase())
    });
    assets
}

fn map_asset_info(path: &Path) -> Option<(i32, i32, u64)> {
    use std::io::Read;

    let file_size = fs::metadata(path).ok()?.len();
    let mut header = [0_u8; 20];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    if &header[..3] != b"MAP" {
        return None;
    }
    let width = i32::from_le_bytes(header[12..16].try_into().ok()?);
    let height = i32::from_le_bytes(header[16..20].try_into().ok()?);
    if width <= 0 || height <= 0 {
        return None;
    }
    let expected =
        20_u64.checked_add((width as u64).checked_mul(height as u64)?.checked_mul(6)?)?;
    (file_size == expected).then_some((width, height, file_size))
}

fn runtime_map_info(game_dir: &Path, relative_path: &str) -> Option<(i32, i32, u64)> {
    use std::io::Read;

    let path = game_dir.join(relative_path);
    let file_size = fs::metadata(&path).ok()?.len();
    let mut header = [0_u8; 20];
    fs::File::open(path).ok()?.read_exact(&mut header).ok()?;
    let width = i32::from_le_bytes(header[12..16].try_into().ok()?);
    let height = i32::from_le_bytes(header[16..20].try_into().ok()?);
    (width > 0 && height > 0).then_some((width, height, file_size))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn wait_for_package_export(guide: &mut GuideState) {
        for _ in 0..200 {
            guide.poll_package_export();
            if !guide.package_export_in_progress() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("map package export did not finish");
    }

    fn wait_for_package_import(guide: &mut GuideState) {
        for _ in 0..200 {
            guide.poll_package_import();
            if !guide.package_import_in_progress() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("map package import did not finish");
    }

    fn write_map(path: &Path, width: i32, height: i32) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let cells = (width * height) as usize;
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"MAP");
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&width.to_le_bytes());
        bytes.extend_from_slice(&height.to_le_bytes());
        bytes.resize(20 + cells * 6, 0);
        std::fs::write(path, bytes).unwrap();
    }

    fn set_map_flag(path: &Path, width: i32, height: i32, east: i32, south: i32, flag: u16) {
        let mut bytes = std::fs::read(path).unwrap();
        let cells = (width * height) as usize;
        let index = (east + south * width) as usize;
        let offset = 20 + cells * 4 + index * 2;
        bytes[offset..offset + 2].copy_from_slice(&flag.to_le_bytes());
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn mainland_classic_library_contains_only_its_installed_map_assets() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("game");
        write_map(&game_dir.join("map/0/1000.dat"), 4, 4);
        write_map(&game_dir.join("map/0/999999.dat"), 3, 2);
        write_map(&game_dir.join("map/0/18564.dat"), 2, 2);
        std::fs::write(game_dir.join("map/0/18564.dat"), b"GIF89a fake").unwrap();
        std::fs::write(game_dir.join("map/0/11015.dat1"), b"").unwrap();
        let mut guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);

        let results = guide.library_results(Some(&game_dir), ChineseScript::Simplified);

        assert_eq!(results.len(), 2);
        assert!(results
            .iter()
            .all(|map| map.id.starts_with("mainland-classic-3000:") && map.available));
        assert!(results
            .iter()
            .any(|map| map.relative_path == r"map\0\1000.dat"));
        let generated = results
            .iter()
            .find(|map| map.relative_path == r"map\0\999999.dat")
            .unwrap();
        assert_eq!(generated.name, "地图 999999");
        assert!(!results
            .iter()
            .any(|map| map.relative_path.ends_with("18564.dat")));
        assert!(!results.iter().any(|map| map.id.starts_with("bluecg:")));

        guide
            .open_library_map(&generated.id, Some(&game_dir), false)
            .unwrap();
        assert!(guide
            .offline_view(false, None, ChineseScript::Simplified)
            .is_some());
    }

    #[cfg(feature = "client-classic-3000")]
    #[test]
    fn mainland_classic_profile_uses_only_its_own_gathering_pack() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);

        let pack = guide.gathering().pack();
        assert_eq!(pack.items().len(), 66);
        assert_eq!(pack.locations().len(), 118);
        assert!(pack
            .locations()
            .iter()
            .all(|location| location.map_id.starts_with("mainland-classic-3000:")));
        let view = guide.gathering_view(None, ChineseScript::Simplified);
        assert_eq!(view.skill, GatheringSkill::Mining);
        assert_eq!(
            view.available_skills,
            vec![
                GatheringSkill::Mining,
                GatheringSkill::Hunting,
                GatheringSkill::Logging,
            ]
        );
        assert_eq!(view.sources.len(), 2);
        assert!(view.sources.iter().all(|source| source
            .url
            .starts_with("https://www.molibaike.com/Article/Detail/")));

        guide.set_gathering_skill(GatheringSkill::Hunting);
        let hunting = guide.gathering_view(None, ChineseScript::Simplified);
        assert_eq!(hunting.items.len(), 30);
        assert!(hunting.items.iter().any(|item| item.name == "蕃茄"
            && item.aliases.iter().any(|alias| alias == "番茄")
            && item.locations.len() == 1));

        guide.set_gathering_skill(GatheringSkill::Logging);
        let logging = guide.gathering_view(None, ChineseScript::Simplified);
        assert_eq!(logging.items.len(), 24);
        assert!(logging
            .items
            .iter()
            .any(|item| item.name == "赛希尔叶" && item.locations[0].map_name == "米内葛尔岛"));

        guide.set_gathering_skill(GatheringSkill::Cutting);
        assert_eq!(
            guide.gathering_view(None, ChineseScript::Simplified).skill,
            GatheringSkill::Logging
        );
        guide.set_library_gathering_filter(Some(GatheringSkill::Cutting));
        assert_eq!(guide.library_gathering_filter(), None);
    }

    #[test]
    fn mainland_classic_library_uses_its_own_runtime_observed_name() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("game");
        write_map(&game_dir.join("map/0/999998.dat"), 3, 3);
        let mut guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);
        guide.learn_runtime_map(Some(&game_dir), r"map\0\999998.dat", "银行", 100);

        let results = guide.library_results(Some(&game_dir), ChineseScript::Simplified);

        assert_eq!(results.len(), 1);
        assert_eq!(results[0].name, "银行");
        assert!(results[0].id.starts_with("mainland-classic-3000:learned:"));
    }

    #[test]
    fn configured_mainland_classic_installation_exposes_its_local_map_library() {
        let Some(game_dir) = std::env::var_os("HEIMOWAN_CLASSIC_CGDIR").map(PathBuf::from) else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let mut guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);

        let results = guide.library_results(Some(&game_dir), ChineseScript::Simplified);

        assert!((1280..=1285).contains(&results.len()), "{}", results.len());
        assert!(results
            .iter()
            .any(|map| map.relative_path == r"map\0\1000.dat" && map.available));
        assert!(!results.iter().any(|map| map.id.starts_with("bluecg:")));
        let map = results
            .iter()
            .find(|map| map.relative_path == r"map\0\1000.dat")
            .unwrap();
        guide
            .open_library_map(&map.id, Some(&game_dir), false)
            .unwrap();
        let view = guide
            .offline_view(false, None, ChineseScript::Simplified)
            .unwrap();
        assert_eq!(
            (view.scene.pixels.width, view.scene.pixels.height),
            (300, 300)
        );
    }

    #[test]
    fn configured_mainland_classic_installation_contains_every_gathering_map() {
        let Some(game_dir) = std::env::var_os("HEIMOWAN_CLASSIC_CGDIR").map(PathBuf::from) else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);
        let results = guide.library_results(Some(&game_dir), ChineseScript::Simplified);

        for location in guide.gathering().pack().locations() {
            let map = results
                .iter()
                .find(|map| map.id == location.map_id)
                .unwrap_or_else(|| panic!("installed map missing for {}", location.map_id));
            assert!(map.available, "map is not readable: {}", location.map_id);
            assert!(map.gathering_count > 0);
        }
    }

    #[test]
    fn configured_mainland_classic_exact_gathering_points_are_walkable() {
        let Some(game_dir) = std::env::var_os("HEIMOWAN_CLASSIC_CGDIR").map(PathBuf::from) else {
            return;
        };
        let temp = tempfile::tempdir().unwrap();
        let guide =
            GuideState::load_for_profile(temp.path().join("data"), ClientKind::MainlandClassic3000);
        let Some(resources) = resource_profile(ClientKind::MainlandClassic3000) else {
            return;
        };
        let mut cache = GraphicCatalogCache::default();
        let mut terrains = BTreeMap::<String, Arc<cg_map::TerrainMap>>::new();

        for location in guide
            .gathering()
            .pack()
            .locations()
            .iter()
            .filter(|location| location.precision == CoordinatePrecision::Exact)
        {
            assert!(location.can_navigate());
            let relative = location
                .map_id
                .strip_prefix("mainland-classic-3000:")
                .unwrap()
                .replace('/', "\\");
            if !terrains.contains_key(&relative) {
                let loaded = load_map_base(
                    &game_dir,
                    &relative,
                    Some(&resources),
                    false,
                    &mut cache,
                    None,
                )
                .unwrap_or_else(|error| panic!("unable to load {relative}: {error}"));
                terrains.insert(relative.clone(), loaded.terrain);
            }
            let terrain = &terrains[&relative];
            let cell = location.cell().unwrap();
            assert_eq!(
                terrain.kind_at(cell.east, cell.south),
                cg_core::CellKind::Walkable,
                "{} {:?} on {relative} ({})",
                location.item_id,
                cell,
                location.place
            );
        }
    }

    #[test]
    fn fixed_map_can_be_opened_by_name_without_a_process() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        let results = guide.library_results(Some(temp.path()), ChineseScript::Simplified);
        let forest = results
            .iter()
            .find(|entry| entry.name == "盖雷布伦森林")
            .unwrap();
        assert_eq!(
            (
                forest.gathering_count,
                forest.gathering_pins,
                forest.gathering_ranges
            ),
            (5, 5, 0)
        );
        write_map(&temp.path().join("map/0/59500.dat"), 399, 399);
        guide
            .open_library_map(&forest.id, Some(temp.path()), false)
            .unwrap();
        let view = guide
            .offline_view(false, None, ChineseScript::Simplified)
            .unwrap();
        assert_eq!(view.scene.pixels.width, 399);
        assert!(view.scene.gathering.is_empty());
    }

    #[test]
    fn bluecg_library_opens_static_2100_without_a_game_directory() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        let results = guide.library_results(None, ChineseScript::Simplified);
        let vinoya = results
            .iter()
            .find(|entry| entry.name == "维诺亚村")
            .expect("curated Vinoya village entry");

        guide.open_library_map(&vinoya.id, None, false).unwrap();
        let view = guide
            .offline_view(false, None, ChineseScript::Simplified)
            .unwrap();
        assert_eq!(
            (view.scene.pixels.width, view.scene.pixels.height),
            (100, 100)
        );
        assert_eq!(
            view.scene
                .terrain
                .kinds()
                .iter()
                .filter(|kind| **kind == cg_core::CellKind::Walkable)
                .count(),
            4_423
        );
        assert!(!view
            .scene
            .terrain
            .kinds()
            .contains(&cg_core::CellKind::Unexplored));
        assert!(view.scene.teleports.len() >= 7);
    }

    #[test]
    fn complete_static_catalog_finds_aliases_water_domain_and_ancient_shrine() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));

        // 1,232 audited entries keep their identities, 2,979 static nodes gain
        // canonical bindings, and one catalog-only historical entry remains.
        assert_eq!(guide.catalog.entries().len(), 4_212);
        let stable = guide.catalog.entry("bluecg:map/0/2100.dat").unwrap();
        assert_eq!(stable.name, "维诺亚村");
        assert_eq!(stable.category, "城镇");
        assert_eq!(stable.region, "芙蕾雅岛");
        assert_eq!(
            stable.binding_for_profile("bluecg"),
            Some(r"map\0\2100.dat")
        );
        assert!(stable.aliases.iter().any(|alias| alias == "維諾亞村"));

        guide.set_library_query("日曜之域".to_owned());
        let alias = guide.library_results(None, ChineseScript::Simplified);
        assert_eq!(alias.len(), 1);
        assert_eq!(alias[0].id, "bluecg:map/0/31954.dat");
        assert_eq!(alias[0].name, "日耀之域");
        assert!(alias[0].available);

        guide.set_library_query("日耀之域".to_owned());
        let actual = guide.library_results(None, ChineseScript::Simplified);
        assert_eq!(actual.len(), 1);
        assert_eq!(actual[0].id, "bluecg:map/0/31954.dat");

        let expected_water: Vec<String> = [
            "bluecg:map/0/30006.dat",
            "bluecg:map/0/30007.dat",
            "bluecg:map/0/30008.dat",
            "bluecg:map/0/30009.dat",
            "bluecg:map/0/30036.dat",
            "bluecg:map/0/30045.dat",
            "bluecg:map/0/30046.dat",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        for query in ["水耀之域", "水曜之域"] {
            guide.set_library_query(query.to_owned());
            let mut ids: Vec<_> = guide
                .library_results(None, ChineseScript::Simplified)
                .iter()
                .map(|map| map.id.clone())
                .collect();
            ids.sort();
            assert_eq!(ids, expected_water, "query {query}");
        }

        guide.set_library_query("古月祠".to_owned());
        let mut shrine: Vec<_> = guide
            .library_results(None, ChineseScript::Simplified)
            .iter()
            .map(|map| map.id.clone())
            .collect();
        shrine.sort();
        let mut expected_shrine = vec![
            "bluecg:map/0/31712.dat",
            "bluecg:map/0/31719.dat",
            "bluecg:map/0/31721.dat",
            "bluecg:map/0/31722.dat",
            "bluecg:map/0/31723.dat",
            "bluecg:map/0/31724.dat",
            "bluecg:map/0/31725.dat",
            "bluecg:map/0/31726.dat",
            "bluecg:map/0/31727.dat",
        ];
        expected_shrine.sort();
        let expected_shrine: Vec<String> = expected_shrine.into_iter().map(str::to_owned).collect();
        assert_eq!(shrine, expected_shrine);

        guide
            .open_library_map("bluecg:map/0/31954.dat", None, false)
            .unwrap();
        let view = guide
            .offline_view(false, None, ChineseScript::Simplified)
            .unwrap();
        assert_eq!(
            (view.scene.pixels.width, view.scene.pixels.height),
            (800, 532)
        );
    }

    #[test]
    fn graph_exit_target_outside_the_legacy_curated_list_opens_from_static_catalog() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("game");
        let map_path = game_dir.join("map/0/3.dat");
        write_map(&map_path, 20, 25);
        set_map_flag(&map_path, 20, 25, 7, 24, 0xC00A);
        let mut guide = GuideState::load(temp.path().join("guide-bluecg"));
        assert!(guide.catalog.entry("bluecg:map/0/3.dat").is_some());

        guide
            .open_library_map("bluecg:map/0/3.dat", Some(&game_dir), false)
            .unwrap();

        let view = guide
            .offline_view(false, None, ChineseScript::Simplified)
            .unwrap();
        assert_eq!(view.id, "bluecg:map/0/3.dat");
        assert_eq!(view.name, "民家");
        assert_eq!(view.category, "静态地图");
        assert_eq!(view.map_key, r"map\0\3.dat");
        assert_eq!(view.scene.pixels.width, 20);
        assert_eq!(view.scene.teleports.len(), 1);
        assert_eq!(view.scene.teleports[0].cells, vec![Cell::new(7, 24)]);
        assert_eq!(
            view.scene.teleports[0].name.as_deref(),
            Some("奇怪的房間3樓")
        );
        assert!(view
            .static_exits
            .as_ref()
            .is_some_and(|exits| exits.iter().any(|exit| exit.target_id == Some(3_367))));

        let mut classic = GuideState::load_for_profile(
            temp.path().join("guide-classic"),
            ClientKind::MainlandClassic3000,
        );
        assert!(classic
            .open_library_map("bluecg:map/0/3.dat", Some(&game_dir), false)
            .is_err());
    }

    #[test]
    fn runtime_client_name_overrides_a_conflicting_bundled_map_name() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        assert_eq!(
            guide.catalog.entry("bluecg:map/0/15568.dat").unwrap().name,
            "大风穴山顶"
        );

        guide.learn_runtime_map(None, r"map\0\15568.dat", "大風洞山頂", 100);

        let entry = guide.catalog.entry("bluecg:map/0/15568.dat").unwrap();
        assert_eq!(entry.name, "大风洞山顶");
        assert!(entry.aliases.iter().any(|alias| alias == "大风穴山顶"));
        assert_eq!(
            guide.catalog.map_id_for_path(Path::new(r"map\0\15568.dat")),
            Some("bluecg:map/0/15568.dat")
        );
        assert!(
            guide
                .learned_entries()
                .iter()
                .find(|map| map.relative_path.eq_ignore_ascii_case(r"map\0\15568.dat"))
                .unwrap()
                .runtime_confirmed
        );
    }

    #[test]
    fn gathering_navigation_requires_exact_location_on_the_current_map() {
        let temp = tempfile::tempdir().unwrap();
        let guide = GuideState::load(temp.path().join("guide"));
        let star_sand = "mining:star-sand:r005:1:30002:92:246";
        assert_eq!(
            guide
                .gathering_navigation_target(star_sand, Some("bluecg:map/0/30002.dat"))
                .unwrap(),
            Cell::new(92, 246)
        );
        assert!(matches!(
            guide.gathering_navigation_target(star_sand, Some("bluecg:map/0/59500.dat")),
            Err(GatheringNavError::Rejected {
                reason: NavigationRejection::DifferentMap,
                ..
            })
        ));
        assert!(matches!(
            guide.gathering_navigation_target(star_sand, None),
            Err(GatheringNavError::NoCurrentMap)
        ));
    }

    #[test]
    fn bluecg_library_exit_cards_group_cells_and_keep_ambiguous_target() {
        let graph = WorldMapGraph::bundled();
        let exits = library_exit_views(graph, 1_000, ChineseScript::Simplified);
        let freya = exits
            .iter()
            .find(|exit| exit.target_id == Some(100))
            .expect("Freya exit card");
        assert_eq!(
            freya.target_catalog_id.as_deref(),
            Some("bluecg:map/0/100.dat")
        );
        assert_eq!(freya.target_name, "芙蕾雅");
        assert_eq!(
            freya.cells,
            vec![
                Cell::new(22, 87),
                Cell::new(22, 88),
                Cell::new(22, 89),
                Cell::new(152, 241),
                Cell::new(153, 241),
                Cell::new(154, 241),
                Cell::new(281, 87),
                Cell::new(281, 88),
                Cell::new(281, 89),
            ]
        );
        assert!(!freya.caution);
        assert!(exits.iter().all(|exit| exit.target_id != Some(1_000)));

        let cautious = library_exit_views(graph, 400, ChineseScript::Simplified);
        assert!(cautious
            .iter()
            .any(|exit| exit.target_id == Some(16_510) && exit.caution));

        let ambiguous = library_exit_views(graph, 33_000, ChineseScript::Simplified);
        let unresolved = ambiguous
            .iter()
            .find(|exit| exit.target_id.is_none())
            .expect("ambiguous archive row");
        assert_eq!(unresolved.target_name, "南恰拉山第1通路");
        assert_eq!(unresolved.target_catalog_id, None);
        assert_eq!(unresolved.cells, vec![Cell::new(298, 405)]);
        assert!(library_exit_views(graph, 999_999, ChineseScript::Simplified).is_empty());
    }

    #[test]
    fn global_gathering_entries_remain_readable_without_becoming_map_points() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_gathering_skill(GatheringSkill::Hunting);
        let map_id = "bluecg:map/0/100.dat";
        let view = guide.gathering_view(Some(map_id), ChineseScript::Simplified);
        let tomato = view
            .items
            .iter()
            .find(|item| item.id == "hunting:tomato")
            .unwrap();
        assert_eq!(tomato.aliases, ["番茄"]);
        let current: Vec<_> = tomato
            .locations
            .iter()
            .filter(|location| location.is_current_map)
            .collect();
        assert_eq!(current.len(), 1);
        assert_eq!(current[0].precision, CoordinatePrecision::Area);
        assert!(!current[0].can_navigate);
        assert!(current[0].place.contains("全域"));

        let points = gathering_points(
            guide.gathering(),
            temp.path(),
            map_id,
            Some(GatheringSkill::Hunting),
            Some("hunting:tomato"),
            ChineseScript::Simplified,
        );
        assert!(points.is_empty());
        let records = gathering_records(
            guide.gathering(),
            temp.path(),
            map_id,
            Some(GatheringSkill::Hunting),
            Some("hunting:tomato"),
            ChineseScript::Simplified,
        );
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].cell, None);
        assert_eq!(records[0].precision, CoordinatePrecision::Area);
        assert!(records[0].place.contains("全域"));
    }

    #[test]
    fn search_by_gathering_item_returns_maps_that_have_its_locations() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_library_query("铁".into());
        let results = guide.library_results(Some(temp.path()), ChineseScript::Simplified);
        assert!(results
            .iter()
            .any(|entry| entry.name == "国营第24坑道 地下4楼"));
        assert!(results
            .iter()
            .any(|entry| entry.name == "维诺亚洞穴 地下1楼"));
        assert!(!results.iter().any(|entry| entry.name == "盖雷布伦森林"));
        let target = results
            .iter()
            .find_map(|entry| entry.search_target.as_ref())
            .expect("a gathering-result map must carry its focus target");
        assert!(matches!(target, LibrarySearchTarget::GatheringRecord(id) if !id.is_empty()));
    }

    #[test]
    fn gathering_view_keeps_guide_order_labels_aliases_and_script_conversion() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_gathering_skill(GatheringSkill::Logging);

        let traditional = guide.gathering_view(None, ChineseScript::Traditional);
        let first_two: Vec<_> = traditional
            .items
            .iter()
            .take(2)
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(first_two, ["蘋果薄荷", "印度輕木"]);
        let carrot = traditional
            .items
            .iter()
            .find(|item| item.id == "logging:magic-carrot")
            .unwrap();
        assert_eq!(carrot.level_label, "8C");
        let hemlock = traditional
            .items
            .iter()
            .find(|item| item.id == "logging:hemlock")
            .unwrap();
        assert_eq!(hemlock.locations[0].note, "兩者距離、量產相近");
        assert_eq!(hemlock.locations[1].note, "兩者距離、量產相近");

        let simplified = guide.gathering_view(None, ChineseScript::Simplified);
        assert_eq!(simplified.items[0].name, "苹果薄荷");
        let hemlock = simplified
            .items
            .iter()
            .find(|item| item.id == "logging:hemlock")
            .unwrap();
        assert_eq!(hemlock.locations[0].note, "两者距离、量产相近");

        guide.set_gathering_skill(GatheringSkill::Cutting);
        let cutting = guide.gathering_view(None, ChineseScript::Simplified);
        let cotton = cutting
            .items
            .iter()
            .find(|item| item.id == "cutting:abanis-cotton")
            .unwrap();
        assert_eq!(cotton.level_label, "8B");
        assert_eq!(
            cotton.aliases,
            ["阿巴尼斯制的线", "阿巴尼斯制的布", "阿巴尼斯棉线"]
        );
    }

    #[test]
    fn every_library_open_click_requests_a_fresh_window_reveal() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));

        assert_eq!(guide.library_reveal_request(), 0);
        assert!(!guide.library_open());

        guide.open_library();
        assert!(guide.library_open());
        assert_eq!(guide.library_reveal_request(), 1);

        // Clicking the entry while the library already exists must still request focus.
        guide.open_library();
        assert_eq!(guide.library_reveal_request(), 2);

        guide.close_library();
        guide.open_library();
        assert_eq!(guide.library_reveal_request(), 3);
    }

    #[test]
    fn library_filter_is_independent_and_counts_match_the_visible_layer() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_gathering_skill(GatheringSkill::Mining);
        guide.select_gathering_item(Some("mining:iron".to_owned()));
        write_map(&temp.path().join("map/0/43000.dat"), 800, 1000);
        guide
            .open_library_map("bluecg:map/0/43000.dat", Some(temp.path()), false)
            .unwrap();

        let all = guide.library_results(Some(temp.path()), ChineseScript::Traditional);
        let kur = all
            .iter()
            .find(|entry| entry.id == "bluecg:map/0/43000.dat")
            .unwrap();
        assert_eq!(
            (
                kur.gathering_count,
                kur.gathering_pins,
                kur.gathering_ranges
            ),
            (34, 33, 1)
        );
        let all_scene = guide
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert_eq!(all_scene.scene.gathering.len(), 33);
        assert_eq!(all_scene.gathering_records.len(), 34);
        let fantasy = all_scene
            .gathering_records
            .iter()
            .find(|record| record.item_id == "logging:fantasy-flower")
            .unwrap();
        assert_eq!(fantasy.cell, Some(Cell::new(308, 877)));
        assert_eq!(fantasy.precision, CoordinatePrecision::Exact);
        assert_eq!(fantasy.place, "庫魯克斯島 (307,875 ~ 310,880)");
        assert!(fantasy.note.contains("魯米那斯村的門口"));
        let mandrake: Vec<_> = all_scene
            .gathering_records
            .iter()
            .filter(|record| record.item_id == "logging:mandrake" && record.place.contains('~'))
            .map(|record| record.cell.unwrap())
            .collect();
        assert_eq!(mandrake, [Cell::new(585, 500), Cell::new(665, 573)]);

        guide.set_library_gathering_filter(Some(GatheringSkill::Hunting));
        let hunting = guide
            .library_results(Some(temp.path()), ChineseScript::Traditional)
            .iter()
            .find(|entry| entry.id == "bluecg:map/0/43000.dat")
            .cloned()
            .unwrap();
        assert_eq!(
            (
                hunting.gathering_count,
                hunting.gathering_pins,
                hunting.gathering_ranges
            ),
            (18, 17, 1)
        );
        let hunting_scene = guide
            .offline_view(
                true,
                guide.library_gathering_filter(),
                ChineseScript::Traditional,
            )
            .unwrap();
        assert_eq!(hunting_scene.scene.gathering.len(), 17);
        assert_eq!(hunting_scene.gathering_records.len(), 18);
        assert_eq!(
            hunting_scene
                .gathering_records
                .iter()
                .filter(|record| record.cell.is_none())
                .count(),
            1
        );
        let onion = hunting_scene
            .gathering_records
            .iter()
            .find(|record| record.item_id == "hunting:onion-special")
            .unwrap();
        assert_eq!(onion.cell, Some(Cell::new(745, 560)));
        assert_eq!(onion.precision, CoordinatePrecision::Exact);
        assert_eq!(onion.place, "庫魯克斯島 (740,555 ~ 750,565)");
    }

    #[test]
    fn map_library_records_include_corrected_range_and_point_entries() {
        let temp = tempfile::tempdir().unwrap();
        let guide = GuideState::load(temp.path().join("guide"));

        let bamboo = gathering_records(
            guide.gathering(),
            temp.path(),
            "bluecg:map/0/30001.dat",
            Some(GatheringSkill::Hunting),
            None,
            ChineseScript::Traditional,
        );
        let bamboo: Vec<_> = bamboo
            .iter()
            .filter(|record| record.item_id == "hunting:bamboo-shoot")
            .collect();
        assert_eq!(bamboo.len(), 1);
        assert_eq!(bamboo[0].cell, Some(Cell::new(421, 91)));
        assert_eq!(bamboo[0].precision, CoordinatePrecision::Exact);
        assert_eq!(bamboo[0].place, "德威特島(414-428.88~94)");
        assert_eq!(bamboo[0].note, "由玩家推薦");

        let magic = gathering_records(
            guide.gathering(),
            temp.path(),
            "bluecg:map/0/4400.dat",
            Some(GatheringSkill::Hunting),
            Some("hunting:abanis-melon"),
            ChineseScript::Traditional,
        );
        assert_eq!(magic.len(), 1);
        assert_eq!(magic[0].cell, Some(Cell::new(88, 76)));
        assert_eq!(magic[0].place, "魔法大學(88,76)");

        let lake = gathering_records(
            guide.gathering(),
            temp.path(),
            "bluecg:map/0/4457.dat",
            Some(GatheringSkill::Hunting),
            None,
            ChineseScript::Traditional,
        );
        assert_eq!(lake.len(), 1);
        assert_eq!(lake[0].item_id, "hunting:wetland-viper");
        assert_eq!(lake[0].cell, Some(Cell::new(37, 49)));

        let parchment = gathering_records(
            guide.gathering(),
            temp.path(),
            "bluecg:map/0/300.dat",
            Some(GatheringSkill::Hunting),
            Some("hunting:parchment"),
            ChineseScript::Traditional,
        );
        assert_eq!(parchment.len(), 2);
        assert_eq!(
            parchment
                .iter()
                .map(|record| record.cell.unwrap())
                .collect::<Vec<_>>(),
            [Cell::new(511, 231), Cell::new(580, 422)]
        );
        assert!(parchment.iter().all(|record| {
            record.precision == CoordinatePrecision::Exact
                && record.place.starts_with("索奇亞 ")
                && record.note.contains("約100MP")
        }));

        let crimson = gathering_records(
            guide.gathering(),
            temp.path(),
            "bluecg:map/0/46014.dat",
            Some(GatheringSkill::Mining),
            Some("mining:crimson-ore"),
            ChineseScript::Traditional,
        );
        assert_eq!(crimson.len(), 1);
        assert_eq!(crimson[0].cell, Some(Cell::new(145, 135)));
        assert_eq!(crimson[0].precision, CoordinatePrecision::Exact);
        assert!(crimson[0].place.contains("145.135 ~ 155.140"));
    }

    #[test]
    fn master_switch_controls_library_icons_without_changing_data_counts() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        write_map(&temp.path().join("map/0/43000.dat"), 800, 1000);
        guide
            .open_library_map("bluecg:map/0/43000.dat", Some(temp.path()), false)
            .unwrap();
        let hidden = guide
            .offline_view(false, None, ChineseScript::Traditional)
            .unwrap();
        assert!(hidden.scene.gathering.is_empty());
        assert!(hidden.gathering_records.is_empty());
        let shown = guide
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert!(!shown.scene.gathering.is_empty());
        assert_eq!(shown.scene.gathering.len(), 33);
        assert_eq!(shown.gathering_records.len(), 34);
    }

    #[test]
    fn exported_learned_map_imports_and_opens_without_a_game_directory() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("game");
        write_map(&game_dir.join("map/0/65448.dat"), 120, 100);
        let mut sender = GuideState::load(temp.path().join("sender"));
        sender.learn_runtime_map(Some(&game_dir), r"map\0\65448.dat", "織之島", 100);
        let package = temp.path().join("shared-pack.hmmap");
        sender.export_package(&package, Some(&game_dir), 200);
        assert!(sender.package_status().unwrap().contains("正在全量导出"));
        wait_for_package_export(&mut sender);
        assert!(sender.package_status().unwrap().contains("已导出 1 张"));

        let mut receiver = GuideState::load(temp.path().join("receiver"));
        receiver.import_package(&package, 300);
        assert!(receiver.package_status().unwrap().contains("正在导入"));
        wait_for_package_import(&mut receiver);
        assert!(receiver.package_status().unwrap().contains("已导入 1 张"));
        let result = receiver
            .library_results(None, ChineseScript::Traditional)
            .iter()
            .find(|map| map.name.contains("織之島"))
            .cloned()
            .unwrap();
        assert!(result.available);
        receiver.open_library_map(&result.id, None, false).unwrap();
        let view = receiver
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert_eq!(view.scene.pixels.width, 120);
    }

    #[test]
    fn imported_full_package_exposes_nested_fixed_maze_without_a_game_directory() {
        let temp = tempfile::tempdir().unwrap();
        let game_dir = temp.path().join("game");
        write_map(&game_dir.join("map/1/3/44001.dat"), 137, 96);
        let mut sender = GuideState::load(temp.path().join("sender"));
        sender.learn_runtime_map(Some(&game_dir), r"map\1\3\44001.dat", "常驻深层迷宫", 100);
        let package = temp.path().join("full-pack.hmmap");
        sender.export_package(&package, Some(&game_dir), 200);
        wait_for_package_export(&mut sender);
        assert!(sender.package_status().unwrap().contains("已导出 1 张"));

        let mut receiver = GuideState::load(temp.path().join("receiver"));
        receiver.set_library_query("常驻深层迷宫".into());
        assert!(receiver
            .library_results(None, ChineseScript::Simplified)
            .is_empty());
        receiver.import_package(&package, 300);
        wait_for_package_import(&mut receiver);
        assert!(receiver.package_status().unwrap().contains("已导入 1 张"));
        assert!(receiver.catalog.entry("bluecg:map/0/31954.dat").is_some());
        let imported_id = receiver
            .map_id_for_path(r"map\1\3\44001.dat")
            .unwrap()
            .to_owned();
        let result = receiver
            .library_results(None, ChineseScript::Simplified)
            .iter()
            .find(|map| map.id == imported_id)
            .cloned()
            .unwrap();
        assert!(result.available);
        assert_eq!(result.name, "常驻深层迷宫");
        assert_eq!(result.category, "已导入地图");
        receiver.open_library_map(&result.id, None, false).unwrap();
        let view = receiver
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert_eq!(view.scene.pixels.width, 137);
    }

    #[test]
    fn imported_maze_reopens_with_local_terrain_stairs_and_routing() {
        use cg_core::CellKind::{Unexplored, Walkable, Wall};
        use cg_map::MarkerKind::{StairDown, StairUp};
        use cg_route::RoutePlanner;

        fn write_row(path: &Path, row: &[[u16; 3]]) {
            write_map(path, row.len() as i32, 1);
            let mut bytes = fs::read(path).unwrap();
            for (x, cell) in row.iter().enumerate() {
                for (layer, value) in cell.iter().enumerate() {
                    let offset = 20 + (layer * row.len() + x) * 2;
                    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
                }
            }
            fs::write(path, bytes).unwrap();
        }

        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("data"));
        let key = r"map\1\3\44001.dat";
        guide.learned_store.observe_imported(key, "迷宫", 1, None);
        guide.learned_store.mark_imported(key);
        guide.catalog = guide.catalog.with_learned(&guide.learned_store);
        let id = guide.map_id_for_path(key).unwrap().to_owned();
        let local = temp.path().join(key);
        let shared = shared_map_path(guide.data_dir(), key);
        let floor = [1, 0, 0xc000];
        let wall = [1, 0, 0xc100];
        let unknown = [0; 3];
        let from = Cell::new(0, 0);
        let to = Cell::new(2, 0);
        let route =
            |base: &LoadedMapBase| RoutePlanner::find_path(&base.terrain, from, to).unwrap();
        let open = |guide: &mut GuideState, dir: Option<&Path>| {
            guide.open_library_map(&id, dir, false).unwrap();
            guide.offline.as_ref().unwrap().base.clone()
        };

        write_row(&shared, &[[1, 12000, 0xc003], floor, floor]);
        let imported = open(&mut guide, None);
        assert_eq!(imported.terrain.kinds(), &[Walkable; 3]);
        assert_eq!(imported.stairs, [(from, StairUp)]);
        assert!(!route(&imported).approximate);

        let dir = Some(temp.path());
        write_row(&local, &[unknown, wall, unknown]);
        let blocked = open(&mut guide, dir);
        assert_eq!(blocked.terrain.kinds(), &[Walkable, Wall, Walkable]);
        assert_eq!(blocked.stairs, imported.stairs);
        assert!(route(&blocked).approximate);
        assert!(Arc::ptr_eq(
            &blocked.terrain,
            &open(&mut guide, dir).terrain
        ));

        // Advance the stamp explicitly even on filesystems with coarse timestamps.
        let modified = fs::metadata(&local).unwrap().modified().unwrap();
        write_row(&local, &[floor, floor, [1, 12002, 0xc003]]);
        fs::File::options()
            .write(true)
            .open(&local)
            .unwrap()
            .set_modified(modified + Duration::from_secs(5))
            .unwrap();
        let revealed = open(&mut guide, dir);
        assert_eq!(revealed.terrain.kinds(), &[Walkable; 3]);
        assert_eq!(revealed.stairs, [(to, StairDown)]);
        assert_eq!(route(&revealed), route(&imported));

        write_row(&local, &[unknown, wall]);
        let mismatched = open(&mut guide, dir);
        assert_eq!(mismatched.terrain.kinds(), &[Unexplored, Wall]);
        assert!(mismatched.stairs.is_empty());
        fs::write(&local, b"updating").unwrap();
        let fallback = open(&mut guide, dir);
        assert_eq!(fallback.terrain, imported.terrain);
        assert_eq!(fallback.stairs, imported.stairs);
        write_row(&shared, &[wall, floor]);
        assert_eq!(open(&mut guide, dir).terrain.kinds(), &[Wall, Walkable]);
        write_row(&local, &[floor, unknown]);
        fs::write(&shared, b"invalid").unwrap();
        assert_eq!(
            open(&mut guide, dir).terrain.kinds(),
            &[Walkable, Unexplored]
        );
    }

    #[test]
    fn player_annotation_is_attached_to_the_map_and_persists_across_restarts() {
        let temp = tempfile::tempdir().unwrap();
        write_map(&temp.path().join("map/0/59500.dat"), 399, 399);
        let data_dir = temp.path().join("appdata");
        let mut guide = GuideState::load(data_dir.clone());
        guide
            .open_library_map("bluecg:map/0/59500.dat", Some(temp.path()), false)
            .unwrap();
        guide
            .add_annotation(
                "personal",
                r"map\0\59500.dat",
                AnnotationKind::SpecialEvent,
                Cell::new(199, 211),
                "隐藏入口",
                "雨天才出现",
                100,
            )
            .unwrap();
        let view = guide
            .offline_view(false, None, ChineseScript::Traditional)
            .unwrap();
        assert_eq!(view.map_key, r"map\0\59500.dat");
        assert_eq!(view.annotations.len(), 1);
        assert_eq!(view.annotations[0].name, "隐藏入口");
        assert_eq!(view.annotations[0].note, "雨天才出现");

        let reloaded = GuideState::load(data_dir);
        assert_eq!(reloaded.annotations.for_map(r"MAP\0\59500.DAT").len(), 1);
    }

    #[test]
    fn library_search_tracks_annotation_edits_without_changing_the_query() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_library_query("神秘商人".into());
        let search = |guide: &GuideState| {
            guide.library_results(Some(temp.path()), ChineseScript::Traditional)
        };
        let before = search(&guide);
        guide
            .add_annotation(
                "personal",
                r"map\0\59500.dat",
                AnnotationKind::Npc,
                Cell::new(100, 120),
                "雨夜神秘商人",
                "只在雨天出现",
                100,
            )
            .unwrap();
        let results = search(&guide);
        assert!(!Arc::ptr_eq(&before, &results));
        let forest = results
            .iter()
            .find(|entry| entry.id == "bluecg:map/0/59500.dat")
            .unwrap();
        assert!(forest
            .annotation_matches
            .iter()
            .any(|name| name == "雨夜神秘商人"));
        let Some(LibrarySearchTarget::Annotation(id)) = &forest.search_target else {
            panic!("search did not return the new annotation");
        };
        assert!(id.starts_with("annotation:100:"));
        assert!(guide
            .update_annotation(id, AnnotationKind::Npc, "", "", 101)
            .is_err());
        assert!(Arc::ptr_eq(&results, &search(&guide)));
        guide
            .update_annotation(id, AnnotationKind::Npc, "白天神秘商人", "", 102)
            .unwrap();
        let edited = search(&guide);
        let renamed = edited.iter().find(|entry| entry.id == forest.id).unwrap();
        assert_eq!(renamed.annotation_matches, ["白天神秘商人"]);
        guide.delete_annotation(id).unwrap();
        assert!(search(&guide).iter().all(|entry| entry.id != forest.id));
    }

    #[test]
    fn library_search_tracks_scheme_rename_deletion_and_import() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        let name = "临时渡船方案";
        guide.set_library_query(name.into());
        let search = |guide: &GuideState| guide.library_results(None, ChineseScript::Simplified);
        assert!(search(&guide).is_empty());
        let scheme = guide.create_annotation_scheme(name, 1).unwrap();
        assert!(guide.library_cache.borrow().is_none());
        guide
            .add_annotation(
                &scheme,
                r"map\0\59500.dat",
                AnnotationKind::Npc,
                Cell::new(1, 1),
                "船夫",
                "",
                2,
            )
            .unwrap();
        assert_eq!(search(&guide)[0].annotation_matches, ["方案：临时渡船方案"]);
        let text = guide.marker_export_plaintext(&scheme).unwrap().all_text;
        guide.rename_annotation_scheme(&scheme, "旧方案").unwrap();
        let empty = search(&guide);
        assert!(empty.is_empty());
        guide.import_marker_scheme_text("invalid", 3);
        assert!(Arc::ptr_eq(&empty, &search(&guide)));
        guide.import_marker_scheme_text(&text, 4);
        let imported = guide.selected_annotation_scheme().to_owned();
        assert_ne!(scheme, imported);
        assert_eq!(search(&guide)[0].id, "bluecg:map/0/59500.dat");
        guide.delete_annotation_scheme(&imported).unwrap();
        assert!(search(&guide).is_empty());
    }

    #[test]
    fn map_library_results_reuse_cached_arc_until_search_changes() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        assert!(matches!(guide.catalog_for_library(None), Cow::Borrowed(_)));
        let first = guide.library_results(None, ChineseScript::Simplified);
        let lookups = guide.library_catalog_lookups.get();
        for _ in 0..300 {
            let hit = guide.library_results(None, ChineseScript::Simplified);
            assert!(Arc::ptr_eq(&first, &hit));
        }
        assert_eq!(guide.library_catalog_lookups.get(), lookups);
        assert!(first.len() > 10);

        guide.set_library_query("森林".into());
        let filtered = guide.library_results(None, ChineseScript::Simplified);
        assert_eq!(guide.library_catalog_lookups.get(), lookups + 1);
        assert!(!Arc::ptr_eq(&first, &filtered));
        assert!(!filtered.is_empty());
    }

    #[test]
    fn runtime_learning_records_every_map_but_only_fixed_floor_zero_enters_library() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.learn_runtime_map(None, r"map\0\32000.dat", "多拉村", 100);
        guide.learn_runtime_map(None, r"map\1\3\40000.dat", "随机迷宫", 101);
        assert!(guide.map_id_for_path(r"map\0\32000.dat").is_some());
        assert!(guide.map_id_for_path(r"map\1\3\40000.dat").is_none());
        let learned = guide.learned_entries();
        assert!(learned.iter().any(|entry| entry
            .relative_path
            .eq_ignore_ascii_case(r"map\1\3\40000.dat")));
        let reloaded = GuideState::load(temp.path().join("guide"));
        assert!(reloaded.map_id_for_path(r"map\0\32000.dat").is_some());
    }

    #[test]
    fn route_edits_require_the_original_map_and_scheme() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        let scheme = guide.create_annotation_scheme("进城", 1).unwrap();
        let key = r"map\0\59500.dat";
        let save =
            |guide: &mut GuideState, id: Option<&str>, owner: &str, map: &str, name: &str| {
                guide.save_annotation_route(
                    id,
                    owner,
                    map,
                    name,
                    "",
                    vec![Cell::new(1, 1), Cell::new(2, 2)],
                    RouteDirection::Forward,
                    RouteStyle::Recommended,
                    2,
                )
            };
        let id = save(&mut guide, None, &scheme, key, "原路线").unwrap();
        let file = guide.data_dir().join("map_annotations.json");
        let saved = fs::read(&file).unwrap();
        for (owner, map) in [
            (scheme.as_str(), r"map\0\1000.dat"),
            (PERSONAL_SCHEME_ID, key),
        ] {
            let revision = guide.route_save_revision();
            assert!(save(&mut guide, Some(&id), owner, map, "不应覆盖").is_err());
            assert_eq!(guide.route_save_revision(), revision);
            assert_eq!(guide.annotations.get_route(&id).unwrap().name, "原路线");
            assert_eq!(fs::read(&file).unwrap(), saved);
        }
        let edited = save(
            &mut guide,
            Some(&id),
            &scheme,
            "./MAP/0/59500.DAT",
            "新路线",
        )
        .unwrap();
        assert_eq!(edited, id);
        assert_eq!(guide.last_saved_route_id(), Some(id.as_str()));
        assert_eq!(guide.annotations.get_route(&id).unwrap().name, "新路线");
    }

    #[test]
    fn marker_scheme_exports_and_imports_without_overwriting_and_stays_overlaid() {
        let temp = tempfile::tempdir().unwrap();
        let mut source = GuideState::load(temp.path().join("source"));
        let task_a = source.create_annotation_scheme("任务A", 10).unwrap();
        source
            .add_annotation(
                &task_a,
                r"map\0\59500.dat",
                AnnotationKind::Npc,
                Cell::new(25, 40),
                "任务A领取人",
                "白天出现",
                11,
            )
            .unwrap();
        assert_eq!(source.route_save_revision(), 0);
        let saved_route_id = source
            .save_annotation_route(
                None,
                &task_a,
                r"map\0\59500.dat",
                "任务A推荐走法",
                "沿左侧路线",
                vec![Cell::new(1, 1), Cell::new(3, 2), Cell::new(5, 5)],
                RouteDirection::Forward,
                RouteStyle::Recommended,
                12,
            )
            .unwrap();
        assert_eq!(source.last_saved_route_id(), Some(saved_route_id.as_str()));
        assert_eq!(source.route_save_revision(), 1);
        let package_path = temp.path().join("任务A.hmmark");
        source.export_marker_scheme(&package_path, &task_a, false, "任务A 分享版");
        assert!(source.package_status().unwrap().contains("1 个标记"));
        assert!(source.package_status().unwrap().contains("1 条路线"));
        let exported =
            MarkerPackage::parse(&std::fs::read_to_string(&package_path).unwrap()).unwrap();
        assert_eq!(exported.name, "任务A 分享版");
        assert_eq!(
            exported.maps[0].map_id.as_deref(),
            Some("bluecg:map/0/59500.dat")
        );
        assert_eq!(exported.maps[0].routes[0].name, "任务A推荐走法");

        let target_dir = temp.path().join("target");
        let mut target = GuideState::load(target_dir.clone());
        let local_a = target.create_annotation_scheme("任务A", 30).unwrap();
        target
            .add_annotation(
                &local_a,
                r"map\0\59500.dat",
                AnnotationKind::SpecialEvent,
                Cell::new(30, 50),
                "我的任务A路线",
                "",
                31,
            )
            .unwrap();
        target.import_marker_scheme(&package_path, 40);
        let status = target.package_status().unwrap();
        assert!(status.contains("任务A 分享版"), "{status}");
        let schemes = target.annotation_scheme_views(Some(r"map\0\59500.dat"));
        assert!(schemes.iter().any(|scheme| scheme.name == "任务A"));
        let imported = schemes
            .iter()
            .find(|scheme| scheme.origin == AnnotationSchemeOrigin::Imported)
            .unwrap();
        assert_eq!(imported.name, "任务A 分享版");
        assert!(imported.active);
        let other_map = target.annotation_scheme_views(Some(r"map\0\11013.dat"));
        let imported_on_other = other_map
            .iter()
            .find(|scheme| scheme.origin == AnnotationSchemeOrigin::Imported)
            .unwrap();
        assert!(imported_on_other.active);
        assert_eq!(imported_on_other.current_map_count, 0);
        assert!(!imported_on_other
            .maps
            .iter()
            .any(|map| map.map_key.contains("11013")));
        let views = target.annotation_views(r"map\0\59500.dat");
        assert_eq!(views.len(), 2);
        assert!(views.iter().any(|view| view.name == "我的任务A路线"));
        assert!(views.iter().any(|view| view.name == "任务A领取人"));
        let routes = target.route_views(r"map\0\59500.dat");
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0].name, "任务A推荐走法");
        assert_eq!(routes[0].direction, RouteDirection::Forward);

        target
            .set_annotation_scheme_active(&imported.id, false)
            .unwrap();
        let reloaded = GuideState::load(target_dir);
        assert_eq!(reloaded.annotation_views(r"map\0\59500.dat").len(), 1);
        let schemes = reloaded.annotation_scheme_views(Some(r"map\0\59500.dat"));
        assert!(
            !schemes
                .iter()
                .find(|scheme| scheme.origin == AnnotationSchemeOrigin::Imported)
                .unwrap()
                .active
        );
    }

    #[test]
    fn existing_scheme_name_receives_suffix_when_importing() {
        let temp = tempfile::tempdir().unwrap();
        let mut source = GuideState::load(temp.path().join("source"));
        let id = source.create_annotation_scheme("任务B", 1).unwrap();
        source
            .add_annotation(
                &id,
                r"map\0\59500.dat",
                AnnotationKind::SpecialEvent,
                Cell::new(2, 3),
                "标记",
                "",
                1,
            )
            .unwrap();
        let plaintext = source.marker_export_plaintext(&id).unwrap().all_text;
        assert!(plaintext.contains("\n  \"format\": \"heimowan-map-markers\""));
        assert!(plaintext.contains("\"name\": \"标记\""));
        assert!(plaintext.contains("59500.dat"));
        let mut target = GuideState::load(temp.path().join("target"));
        target.create_annotation_scheme("任务B", 3).unwrap();
        target.import_marker_scheme_text(
            &format!("论坛分享：\n```json\n{plaintext}\n```\n有问题请回复"),
            4,
        );
        assert!(target
            .annotation_scheme_views(None)
            .iter()
            .any(|scheme| scheme.name == "任务B (2)"));
        assert!(target.package_status().unwrap().contains("1 个标记"));
    }

    #[test]
    fn legacy_map_and_marker_data_is_copied_to_program_directory_without_touching_source() {
        let temp = tempfile::tempdir().unwrap();
        let legacy = temp.path().join("roaming");
        let software = temp.path().join("program");
        std::fs::create_dir_all(legacy.join("shared_maps/map/0")).unwrap();
        for name in [
            "learned_maps.json",
            "map_annotations.json",
            "personal_gathering.json",
        ] {
            std::fs::write(legacy.join(name), format!("{{\"source\":\"{name}\"}}")).unwrap();
        }
        std::fs::write(legacy.join("shared_maps/map/0/1.dat"), b"MAP").unwrap();
        let original = std::fs::read(legacy.join("learned_maps.json")).unwrap();
        migrate_legacy_data(&legacy, &software).unwrap();
        assert_eq!(
            std::fs::read(software.join("learned_maps.json")).unwrap(),
            original
        );
        assert_eq!(
            std::fs::read(software.join("shared_maps/map/0/1.dat")).unwrap(),
            b"MAP"
        );
        std::fs::write(software.join("learned_maps.json"), b"changed").unwrap();
        assert_eq!(
            std::fs::read(legacy.join("learned_maps.json")).unwrap(),
            original
        );
        std::fs::remove_file(software.join("learned_maps.json")).unwrap();
        migrate_legacy_data(&legacy, &software).unwrap();
        assert!(!software.join("learned_maps.json").exists());
    }
}
