use crate::map_package::{
    export_map_package, read_map_package, record_imported_maps, shared_map_path,
    write_imported_package_files, ExportSummary, PackageMap,
};
use crate::map_source::{load_map_base, load_map_base_from_path, map_colors, LoadedMapBase};
use cg_core::chinese::{game_text, ui_text, ChineseScript};
use cg_core::Cell;
use cg_guide::{
    AnnotationKind, AnnotationStore, CoordinatePrecision, GatheringLibrary, GatheringPack,
    GatheringSkill, LearnedMapStore, MapAnnotation, MapCatalog, MapEntry, MarkerOrigin,
    NavigationRejection, PersonalLocationStore,
};
use cg_map::{GraphicCatalogCache, MapPixels};
use cg_ui::view_model::{
    AnnotationView, GatheringItemView, GatheringLocationView, GatheringPointView, GatheringView,
    LibraryMapView, MapScene, OfflineMapView, StairPoint,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;

type PackageExportResult = (ExportSummary, PathBuf);
type PackageImportResult = (Vec<PackageMap>, i64);

struct OfflineLoaded {
    id: String,
    relative_path: String,
    name: String,
    category: String,
    base: LoadedMapBase,
    revision: u64,
}

pub(crate) struct GuideState {
    data_dir: PathBuf,
    catalog: MapCatalog,
    learned_store: LearnedMapStore,
    library: GatheringLibrary,
    library_open: bool,
    library_query: String,
    library_gathering_filter: Option<GatheringSkill>,
    offline: Option<OfflineLoaded>,
    offline_cache: GraphicCatalogCache,
    library_message: Option<String>,
    gathering_open: bool,
    gathering_skill: GatheringSkill,
    gathering_item: Option<String>,
    gathering_message: Option<String>,
    package_status: Option<String>,
    package_export: Option<Receiver<Result<PackageExportResult, String>>>,
    package_import: Option<Receiver<Result<PackageImportResult, String>>>,
    annotations: AnnotationStore,
    scene_revision: u64,
}

impl GuideState {
    pub fn load(data_dir: PathBuf) -> Self {
        let learned_store = LearnedMapStore::load(data_dir.join("learned_maps.json"));
        let base_catalog = MapCatalog::bundled().expect("bundled map catalog is valid");
        let catalog = base_catalog.with_learned(&learned_store);
        let personal_path = data_dir.join("personal_gathering.json");
        let personal_store = PersonalLocationStore::load(&personal_path);
        let pack = GatheringPack::bundled().expect("bundled gathering pack is valid");
        let library =
            GatheringLibrary::from_pack(pack).with_personal(personal_store.locations().to_vec());
        let annotations = AnnotationStore::load(data_dir.join("map_annotations.json"));
        Self {
            data_dir,
            catalog,
            learned_store,
            library,
            library_open: false,
            library_query: String::new(),
            library_gathering_filter: None,
            offline: None,
            offline_cache: GraphicCatalogCache::default(),
            library_message: None,
            gathering_open: false,
            gathering_skill: GatheringSkill::Mining,
            gathering_item: None,
            gathering_message: None,
            package_status: None,
            package_export: None,
            package_import: None,
            annotations,
            scene_revision: 100_000,
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn gathering(&self) -> &GatheringLibrary {
        &self.library
    }

    pub fn library_open(&self) -> bool {
        self.library_open
    }

    pub fn library_query(&self) -> &str {
        &self.library_query
    }

    pub fn library_message(&self) -> Option<&str> {
        self.library_message.as_deref()
    }

    pub fn open_library(&mut self) {
        self.library_open = true;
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
        self.library_gathering_filter = filter;
    }

    pub fn gathering_skill(&self) -> GatheringSkill {
        self.gathering_skill
    }

    pub fn gathering_item(&self) -> Option<&str> {
        self.gathering_item.as_deref()
    }

    pub fn set_gathering_open(&mut self, open: bool) {
        self.gathering_open = open;
        self.gathering_message = None;
    }

    pub fn set_gathering_skill(&mut self, skill: GatheringSkill) {
        if self.gathering_skill != skill {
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
                        let base = MapCatalog::bundled().expect("bundled map catalog is valid");
                        self.catalog = base.with_learned(&self.learned_store);
                        self.package_status = Some(format!(
                            "已导入 {} 张地图，可直接在地图库中查找",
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
        self.package_status = Some(format!("正在导入地图包 {}…", package_path.display()));
        let (sender, receiver) = mpsc::channel();
        self.package_import = Some(receiver);
        thread::spawn(move || {
            let result = read_map_package(&package_path)
                .and_then(|package| write_imported_package_files(&package, &data_dir))
                .map(|maps| (maps, imported_at))
                .map_err(|error| error.to_string());
            let _ = sender.send(result);
        });
    }

    pub fn add_annotation(
        &mut self,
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
        let mut suffix = self.annotations.all().len() + 1;
        let id = loop {
            let candidate = format!("annotation:{now}:{suffix}");
            if self.annotations.get(&candidate).is_none() {
                break candidate;
            }
            suffix += 1;
        };
        self.annotations
            .add(MapAnnotation {
                id,
                map_key: map_key.to_owned(),
                kind,
                cell,
                name: name.to_owned(),
                note: note.trim().to_owned(),
                created_at: now,
                updated_at: now,
            })
            .map_err(|error| error.to_owned())?;
        self.annotations
            .save()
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
        self.annotations
            .update(id, kind, name.to_owned(), note.to_owned(), now)
            .map_err(|error| error.to_owned())?;
        self.annotations
            .save()
            .map_err(|error| format!("无法保存标注：{error}"))
    }

    pub fn delete_annotation(&mut self, id: &str) -> Result<(), String> {
        self.annotations
            .delete(id)
            .map_err(|error| error.to_owned())?;
        self.annotations
            .save()
            .map_err(|error| format!("无法保存标注：{error}"))
    }

    pub fn annotation_views(&self, map_key: &str) -> Vec<AnnotationView> {
        self.annotations
            .for_map(map_key)
            .into_iter()
            .map(|annotation| AnnotationView {
                id: annotation.id.clone(),
                kind: annotation.kind,
                cell: annotation.cell,
                name: annotation.name.clone(),
                note: annotation.note.clone(),
            })
            .collect()
    }

    pub fn map_id_for_path(&self, relative_path: &str) -> Option<&str> {
        self.catalog.map_id_for_path(Path::new(relative_path))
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
        let base = MapCatalog::bundled().expect("bundled map catalog is valid");
        self.catalog = base.with_learned(&self.learned_store);
    }

    pub fn library_results(
        &self,
        game_dir: Option<&Path>,
        script: ChineseScript,
    ) -> Vec<LibraryMapView> {
        let mut entries: Vec<&MapEntry> = self.catalog.search(&self.library_query);
        let mut annotation_matches: BTreeMap<&str, Vec<String>> = BTreeMap::new();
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
                        if let Some(entry) = self.catalog.entry(&location.map_id) {
                            if !entries.iter().any(|existing| existing.id == entry.id) {
                                entries.push(entry);
                            }
                        }
                    }
                }
            }
            for annotation in self.annotations.all() {
                let name = annotation.name.to_lowercase();
                let folded_name = game_text(&name, ChineseScript::Simplified).to_lowercase();
                if !name.contains(&query) && !folded_name.contains(&folded_query) {
                    continue;
                }
                let Some(map_id) = self.catalog.map_id_for_path(Path::new(&annotation.map_key))
                else {
                    continue;
                };
                let Some(entry) = self.catalog.entry(map_id) else {
                    continue;
                };
                if !entries.iter().any(|existing| existing.id == entry.id) {
                    entries.push(entry);
                }
                let names = annotation_matches.entry(entry.id.as_str()).or_default();
                if !names.iter().any(|existing| existing == &annotation.name) {
                    names.push(annotation.name.clone());
                }
            }
        }
        entries
            .into_iter()
            .map(|entry| {
                map_result(
                    entry,
                    game_dir,
                    &self.data_dir,
                    &self.library,
                    self.library_gathering_filter,
                    annotation_matches
                        .get(entry.id.as_str())
                        .cloned()
                        .unwrap_or_default(),
                    script,
                )
            })
            .collect()
    }

    pub fn open_library_map(
        &mut self,
        map_id: &str,
        game_dir: Option<&Path>,
        dark_mode: bool,
    ) -> Result<(), String> {
        if self
            .offline
            .as_ref()
            .is_some_and(|loaded| loaded.id == map_id)
        {
            return Ok(());
        }
        let entry = self
            .catalog
            .entry(map_id)
            .ok_or_else(|| "地图目录中找不到这个条目".to_owned())?;
        let relative_path = entry
            .binding_for_profile(self.catalog.profile())
            .ok_or_else(|| "这个地图条目尚未绑定本机文件".to_owned())?;
        let shared = shared_map_path(&self.data_dir, relative_path);
        let base = if shared.is_file() {
            let resource_dir = game_dir.unwrap_or(&self.data_dir);
            load_map_base_from_path(
                &shared,
                resource_dir,
                dark_mode,
                &mut self.offline_cache,
                None,
            )
        } else {
            let game_dir = game_dir.ok_or_else(|| "尚未设置 BlueCG 游戏目录".to_owned())?;
            load_map_base(
                game_dir,
                relative_path,
                dark_mode,
                &mut self.offline_cache,
                None,
            )
        }
        .map_err(|error| format!("无法读取固定地图：{error}"))?;
        self.scene_revision += 1;
        self.offline = Some(OfflineLoaded {
            id: entry.id.clone(),
            relative_path: relative_path.to_owned(),
            name: entry.name.clone(),
            category: entry.category.clone(),
            base,
            revision: self.scene_revision,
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
        let gathering = if visible {
            gathering_points(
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
            clues: Vec::new(),
            gathering,
        };
        let annotations = self.annotation_views(&loaded.relative_path);
        Some(OfflineMapView {
            id: loaded.id.clone(),
            map_key: loaded.relative_path.clone(),
            name: ui_text(&loaded.name, script),
            category: ui_text(&loaded.category, script),
            scene: Arc::new(scene),
            annotations,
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
                            .unwrap_or_else(|| ui_text(&location.place, script));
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
                            place: ui_text(&location.place, script),
                            east: location.east,
                            south: location.south,
                            precision: location.precision,
                            note: ui_text(&location.note, script),
                            source,
                            origin: location.origin,
                            is_current_map,
                            can_navigate: location.can_navigate(),
                        }
                    })
                    .collect();
                locations.sort_by(|left, right| {
                    (
                        !left.is_current_map,
                        left.map_name.clone(),
                        left.east,
                        left.south,
                    )
                        .cmp(&(
                            !right.is_current_map,
                            right.map_name.clone(),
                            right.east,
                            right.south,
                        ))
                });
                GatheringItemView {
                    id: item.id.clone(),
                    name: item.display_name(script),
                    level: item.level,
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
            selected_item: selected.map(str::to_owned),
            items,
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

fn map_result(
    entry: &MapEntry,
    game_dir: Option<&Path>,
    data_dir: &Path,
    library: &GatheringLibrary,
    gathering_filter: Option<GatheringSkill>,
    annotation_matches: Vec<String>,
    script: ChineseScript,
) -> LibraryMapView {
    let relative_path = entry.binding_for_profile("bluecg").unwrap_or("").to_owned();
    let available = !relative_path.is_empty()
        && (shared_map_path(data_dir, &relative_path).is_file()
            || game_dir.is_some_and(|directory| directory.join(&relative_path).is_file()));
    let markers = library.markers_for_map(&entry.id, gathering_filter, None);
    let gathering_pins = markers
        .iter()
        .filter(|marker| marker.location.cell().is_some())
        .count();
    LibraryMapView {
        id: entry.id.clone(),
        name: entry.display_name(script),
        category: ui_text(&entry.category, script),
        region: ui_text(&entry.region, script),
        relative_path,
        available,
        gathering_count: markers.len(),
        gathering_pins,
        gathering_ranges: markers.len().saturating_sub(gathering_pins),
        annotation_matches,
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
    library
        .markers_for_map(map_id, skill, selected_item)
        .into_iter()
        .filter_map(|marker| {
            let cell = marker.location.cell()?;
            Some(GatheringPointView {
                key: marker.location.id.clone(),
                item_id: marker.item.id.clone(),
                name: marker.item.display_name(script),
                level: marker.item.level,
                cell,
                precision: marker.location.precision,
                origin: marker.location.origin,
                note: ui_text(&marker.location.note, script),
                color: marker.item.color,
                icon_key: marker.item.icon_key.clone(),
                icon_path: local_icon_path(data_dir, marker.item),
            })
        })
        .collect()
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

    #[test]
    fn fixed_map_can_be_opened_by_name_without_a_process() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        let results = guide.library_results(Some(temp.path()), ChineseScript::Simplified);
        let forest = results
            .iter()
            .find(|entry| entry.name == "盖雷布伦森林")
            .unwrap();
        assert!(forest.gathering_count >= 5);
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
    fn gathering_navigation_requires_exact_location_on_the_current_map() {
        let temp = tempfile::tempdir().unwrap();
        let guide = GuideState::load(temp.path().join("guide"));
        assert_eq!(
            guide
                .gathering_navigation_target(
                    "mining:iron:11013:16:12",
                    Some("bluecg:map/0/11013.dat")
                )
                .unwrap(),
            Cell::new(16, 12)
        );
        assert!(matches!(
            guide.gathering_navigation_target(
                "mining:iron:11013:16:12",
                Some("bluecg:map/0/59500.dat")
            ),
            Err(GatheringNavError::Rejected {
                reason: NavigationRejection::DifferentMap,
                ..
            })
        ));
        assert!(matches!(
            guide.gathering_navigation_target("mining:iron:11013:16:12", None),
            Err(GatheringNavError::NoCurrentMap)
        ));
    }

    #[test]
    fn search_by_gathering_item_returns_maps_that_have_its_locations() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide.set_library_query("铁".into());
        let results = guide.library_results(Some(temp.path()), ChineseScript::Simplified);
        assert!(results
            .iter()
            .any(|entry| entry.name == "国营第24坑道 地下1楼"));
        assert!(results.iter().any(|entry| entry.name == "盖雷布伦森林"));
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
            (25, 18, 7)
        );
        let all_scene = guide
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert_eq!(all_scene.scene.gathering.len(), 18);

        guide.set_library_gathering_filter(Some(GatheringSkill::Hunting));
        let hunting = guide
            .library_results(Some(temp.path()), ChineseScript::Traditional)
            .into_iter()
            .find(|entry| entry.id == "bluecg:map/0/43000.dat")
            .unwrap();
        assert_eq!(
            (
                hunting.gathering_count,
                hunting.gathering_pins,
                hunting.gathering_ranges
            ),
            (15, 12, 3)
        );
        let hunting_scene = guide
            .offline_view(
                true,
                guide.library_gathering_filter(),
                ChineseScript::Traditional,
            )
            .unwrap();
        assert_eq!(hunting_scene.scene.gathering.len(), 12);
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
        let shown = guide
            .offline_view(true, None, ChineseScript::Traditional)
            .unwrap();
        assert!(!shown.scene.gathering.is_empty());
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
            .into_iter()
            .find(|map| map.name.contains("織之島"))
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
        receiver.import_package(&package, 300);
        wait_for_package_import(&mut receiver);
        assert!(receiver.package_status().unwrap().contains("已导入 1 张"));
        let imported_id = receiver
            .map_id_for_path(r"map\1\3\44001.dat")
            .unwrap()
            .to_owned();
        let result = receiver
            .library_results(None, ChineseScript::Simplified)
            .into_iter()
            .find(|map| map.id == imported_id)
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
    fn library_search_finds_maps_by_player_annotation_name() {
        let temp = tempfile::tempdir().unwrap();
        let mut guide = GuideState::load(temp.path().join("guide"));
        guide
            .add_annotation(
                r"map\0\59500.dat",
                AnnotationKind::Npc,
                Cell::new(100, 120),
                "雨夜神秘商人",
                "只在雨天出现",
                100,
            )
            .unwrap();
        guide.set_library_query("神秘商人".into());
        let results = guide.library_results(Some(temp.path()), ChineseScript::Traditional);
        let forest = results
            .iter()
            .find(|entry| entry.id == "bluecg:map/0/59500.dat")
            .unwrap();
        assert!(forest
            .annotation_matches
            .iter()
            .any(|name| name == "雨夜神秘商人"));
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
}
