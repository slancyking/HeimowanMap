use cg_core::chinese::{convert, ChineseScript};
use cg_guide::MapCatalog;
use cg_route::{
    classify_static_map, CatalogMapReference, PocketMatchStatus, PocketStorageKind,
    StaticMapDirectoryBuilder, StaticMapDirectoryRecord,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Deserialize)]
struct PocketGraph {
    observed_at: String,
    nodes: Vec<GraphNode>,
}

#[derive(Deserialize)]
struct GraphNode {
    id: i32,
    name: String,
    kind: String,
    w: i32,
    h: i32,
}

#[derive(Deserialize)]
struct WebCatalog {
    observed_at: String,
    nodes: Vec<CatalogNode>,
}

#[derive(Deserialize)]
struct CatalogNode {
    id: i32,
    name: String,
    #[serde(default)]
    names: CatalogNames,
    storage: CatalogStorage,
    dimensions: [i32; 2],
}

#[derive(Default, Deserialize)]
struct CatalogNames {
    #[serde(default)]
    landing: Option<String>,
    #[serde(default)]
    destination: Option<String>,
    #[serde(default)]
    place: Option<String>,
}

#[derive(Deserialize)]
struct CatalogStorage {
    kind: String,
    file: String,
    #[serde(default)]
    pack: Option<String>,
    #[serde(default)]
    room: Option<i32>,
}

#[derive(Deserialize)]
struct LandingEntry {
    name: String,
}

#[derive(Deserialize)]
struct PlaceEntry {
    #[serde(default)]
    room: Option<i32>,
    name: String,
}

#[derive(Deserialize)]
struct TravelDocument {
    id: i32,
    name: String,
    w: u32,
    h: u32,
}

#[derive(Deserialize)]
struct PackDocument {
    #[serde(default)]
    rooms: Option<BTreeMap<String, RoomDocument>>,
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    h: Option<u32>,
}

#[derive(Deserialize)]
struct RoomDocument {
    #[serde(default)]
    name: Option<String>,
    w: u32,
    h: u32,
}

#[derive(Serialize)]
struct MatchReport {
    schema_version: u32,
    profile: &'static str,
    generated_from: &'static str,
    catalog_observed_at: String,
    graph_observed_at: String,
    summary: MatchSummary,
    duplicate_name_groups: Vec<DuplicateNameGroup>,
    catalog_entries_without_static_id: Vec<CatalogOnlyEntry>,
    entries: Vec<ReportEntry>,
}

#[derive(Serialize)]
struct MatchSummary {
    static_nodes: usize,
    matched: usize,
    existing_catalog_bindings: usize,
    new_canonical_bindings: usize,
    name_only: usize,
    ambiguous: usize,
    unmatched: usize,
    duplicate_name_groups: usize,
    baseline_catalog_entries: usize,
    baseline_catalog_numeric_entries: usize,
}

#[derive(Serialize)]
struct DuplicateNameGroup {
    name: String,
    count: usize,
    ids: Vec<i32>,
}

#[derive(Serialize)]
struct CatalogOnlyEntry {
    id: String,
    name: String,
    bindings: Vec<String>,
}

#[derive(Serialize)]
struct ReportEntry {
    id: i32,
    web_name: String,
    display_name: String,
    storage_kind: String,
    pack: Option<String>,
    room: Option<i32>,
    width: i32,
    height: i32,
    web_file: String,
    relative_path: Option<String>,
    match_status: String,
    existing_catalog_id: Option<String>,
    catalog_candidates: Vec<String>,
    aliases: Vec<String>,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("static-map-match-builder: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (source, output, report_path) = parse_arguments(&arguments)?;
    let graph: PocketGraph = read_json(&source.join("bluecg_pocket_map_graph.json"))?;
    let catalog: WebCatalog = read_json(&source.join("catalog.json"))?;
    let landing: BTreeMap<String, LandingEntry> = read_json(&source.join("raw/landing.json"))?;
    let places: Vec<PlaceEntry> = read_json(&source.join("raw/places.json"))?;

    let graph_by_id: BTreeMap<i32, &GraphNode> =
        graph.nodes.iter().map(|node| (node.id, node)).collect();
    let catalog_by_id: BTreeMap<i32, &CatalogNode> =
        catalog.nodes.iter().map(|node| (node.id, node)).collect();
    if graph_by_id.len() != graph.nodes.len() {
        return Err("graph contains duplicate numeric IDs".to_owned());
    }
    if catalog_by_id.len() != catalog.nodes.len() {
        return Err("web catalog contains duplicate numeric IDs".to_owned());
    }
    if graph_by_id.keys().ne(catalog_by_id.keys()) {
        return Err("graph and catalog numeric ID sets differ".to_owned());
    }

    let baseline = MapCatalog::bundled().map_err(|error| error.to_string())?;
    let catalog_references: Vec<CatalogMapReference> = baseline
        .entries()
        .iter()
        .map(|entry| CatalogMapReference {
            id: entry.id.clone(),
            name: entry.name.clone(),
            aliases: entry.aliases.clone(),
            bindings: entry
                .bindings
                .iter()
                .filter(|binding| binding.profile.eq_ignore_ascii_case("bluecg"))
                .map(|binding| binding.relative_path.clone())
                .collect(),
        })
        .collect();

    let mut pack_documents = BTreeMap::<String, PackDocument>::new();
    let mut builder = StaticMapDirectoryBuilder::new();
    let mut report_entries = Vec::with_capacity(graph.nodes.len());
    let mut status_counts = BTreeMap::<&'static str, usize>::new();

    for node in &graph.nodes {
        let web_node = catalog_by_id
            .get(&node.id)
            .ok_or_else(|| format!("catalog node {} is missing", node.id))?;
        if web_node.name != node.name || web_node.dimensions != [node.w, node.h] {
            return Err(format!(
                "graph/catalog metadata mismatch for map {}",
                node.id
            ));
        }
        let storage = &web_node.storage;
        let storage_kind = storage_kind(&storage.kind, &node.kind, node.id)?;
        let canonical_relative_path = format!(r"map\0\{}.dat", node.id);
        let mut aliases = BTreeSet::new();
        for candidate in [
            web_node.names.landing.as_deref(),
            web_node.names.destination.as_deref(),
            web_node.names.place.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            insert_alias(&mut aliases, &node.name, candidate);
        }
        if let Some(entry) = landing.get(&node.id.to_string()) {
            insert_alias(&mut aliases, &node.name, &entry.name);
        }
        for place in places.iter().filter(|place| place.room == Some(node.id)) {
            insert_alias(&mut aliases, &node.name, &place.name);
        }

        match storage_kind {
            PocketStorageKind::Travel => {
                let document: TravelDocument = read_json(&source.join(&storage.file))?;
                if document.id != node.id
                    || document.w as i32 != node.w
                    || document.h as i32 != node.h
                {
                    return Err(format!(
                        "travel document {} disagrees with node {}",
                        storage.file, node.id
                    ));
                }
                insert_alias(&mut aliases, &node.name, &document.name);
            }
            PocketStorageKind::PackDirect => {
                let document = pack_document(&source, storage, &mut pack_documents)?;
                if document.w != Some(node.w as u32) || document.h != Some(node.h as u32) {
                    return Err(format!(
                        "direct pack {} disagrees with node {}",
                        storage.file, node.id
                    ));
                }
            }
            PocketStorageKind::PackRoom => {
                let pack = storage
                    .pack
                    .as_deref()
                    .ok_or_else(|| format!("pack room {} has no pack", node.id))?;
                let document = pack_document(&source, storage, &mut pack_documents)?;
                let room = document
                    .rooms
                    .as_ref()
                    .and_then(|rooms| rooms.get(&node.id.to_string()))
                    .ok_or_else(|| format!("pack {pack} is missing room {}", node.id))?;
                if room.w as i32 != node.w || room.h as i32 != node.h {
                    return Err(format!(
                        "pack {pack} room {} disagrees with graph dimensions",
                        node.id
                    ));
                }
                if let Some(name) = room.name.as_deref() {
                    insert_alias(&mut aliases, &node.name, name);
                }
            }
        }
        for (from, to) in [
            ("日耀", "日曜"),
            ("日曜", "日耀"),
            ("水曜", "水耀"),
            ("水耀", "水曜"),
        ] {
            if node.name.contains(from) {
                insert_alias(&mut aliases, &node.name, &node.name.replace(from, to));
            }
        }
        let decision = classify_static_map(
            node.id,
            &node.name,
            Some(&canonical_relative_path),
            &catalog_references,
        );
        let aliases: Vec<String> = aliases.into_iter().collect();
        let record = StaticMapDirectoryRecord {
            id: node.id,
            storage_kind,
            pack: storage.pack.clone(),
            web_file: storage.file.clone(),
            relative_path: decision.relative_path.clone(),
            match_status: decision.status,
            existing_catalog_id: decision.existing_catalog_id.clone(),
            catalog_candidates: decision.catalog_candidates.clone(),
            aliases: aliases.clone(),
        };
        builder.add(record).map_err(|error| error.to_string())?;
        *status_counts.entry(decision.status.as_str()).or_default() += 1;
        report_entries.push(ReportEntry {
            id: node.id,
            web_name: node.name.clone(),
            display_name: convert(
                &node.name,
                ChineseScript::Traditional,
                ChineseScript::Simplified,
            ),
            storage_kind: storage_kind.as_str().to_owned(),
            pack: storage.pack.clone(),
            room: (storage_kind == PocketStorageKind::PackRoom)
                .then_some(storage.room.unwrap_or(node.id)),
            width: node.w,
            height: node.h,
            web_file: storage.file.clone(),
            relative_path: decision.relative_path,
            match_status: decision.status.as_str().to_owned(),
            existing_catalog_id: decision.existing_catalog_id,
            catalog_candidates: decision.catalog_candidates,
            aliases,
        });
    }

    let table = builder.finish().map_err(|error| error.to_string())?;
    write_atomic(&output, &table)?;

    let static_ids: BTreeSet<i32> = graph.nodes.iter().map(|node| node.id).collect();
    let baseline_numeric_ids: BTreeSet<i32> = catalog_references
        .iter()
        .filter_map(|entry| {
            entry
                .id
                .rsplit('/')
                .next()
                .and_then(|name| name.strip_suffix(".dat"))
                .and_then(|id| id.parse::<i32>().ok())
        })
        .collect();
    let catalog_only = catalog_references
        .iter()
        .filter(|entry| {
            !entry.id.rsplit('/').next().is_some_and(|name| {
                name.strip_suffix(".dat")
                    .and_then(|id| id.parse::<i32>().ok())
                    .is_some_and(|id| static_ids.contains(&id))
            })
        })
        .map(|entry| CatalogOnlyEntry {
            id: entry.id.clone(),
            name: entry.name.clone(),
            bindings: entry.bindings.clone(),
        })
        .collect::<Vec<_>>();

    let mut names = BTreeMap::<String, Vec<i32>>::new();
    for node in &graph.nodes {
        names.entry(node.name.clone()).or_default().push(node.id);
    }
    let mut duplicate_groups: Vec<DuplicateNameGroup> = names
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .map(|(name, mut ids)| {
            ids.sort_unstable();
            DuplicateNameGroup {
                name,
                count: ids.len(),
                ids,
            }
        })
        .collect();
    duplicate_groups.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then_with(|| left.name.cmp(&right.name))
    });
    let count =
        |status: PocketMatchStatus| status_counts.get(status.as_str()).copied().unwrap_or(0);
    let existing = count(PocketMatchStatus::NumericIdAndExistingBinding);
    let newly_bound = count(PocketMatchStatus::NumericIdWithNewCanonicalBinding);
    let name_only = count(PocketMatchStatus::TraditionalToSimplifiedNameOnly);
    let ambiguous = count(PocketMatchStatus::AmbiguousNameNotGuessed);
    let unmatched = count(PocketMatchStatus::Unmatched);
    let report = MatchReport {
        schema_version: 1,
        profile: "bluecg",
        generated_from: "BlueCGWeb protocol/maps/full compiled Pocket static directory cross-match",
        catalog_observed_at: catalog.observed_at,
        graph_observed_at: graph.observed_at,
        summary: MatchSummary {
            static_nodes: graph.nodes.len(),
            matched: existing + newly_bound + name_only,
            existing_catalog_bindings: existing,
            new_canonical_bindings: newly_bound,
            name_only,
            ambiguous,
            unmatched,
            duplicate_name_groups: duplicate_groups.len(),
            baseline_catalog_entries: catalog_references.len(),
            baseline_catalog_numeric_entries: baseline_numeric_ids.len(),
        },
        duplicate_name_groups: duplicate_groups,
        catalog_entries_without_static_id: catalog_only,
        entries: report_entries,
    };
    let mut report_bytes = serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())?;
    report_bytes.push(b'\n');
    write_atomic(&report_path, &report_bytes)?;
    println!(
        "compiled {} static descriptors ({} bytes); existing={}, new={}, name_only={}, ambiguous={}, unmatched={}; report={}",
        graph.nodes.len(),
        table.len(),
        existing,
        newly_bound,
        name_only,
        ambiguous,
        unmatched,
        report_path.display()
    );
    Ok(())
}

fn storage_kind(storage: &str, graph_kind: &str, id: i32) -> Result<PocketStorageKind, String> {
    let pair = match storage {
        "travel" => (PocketStorageKind::Travel, "travel"),
        "pack-room" => (PocketStorageKind::PackRoom, "room"),
        "pack-direct" => (PocketStorageKind::PackDirect, "direct"),
        other => return Err(format!("map {id} has unknown storage kind {other}")),
    };
    if pair.1 != graph_kind {
        return Err(format!(
            "map {id} storage {storage} disagrees with graph kind {graph_kind}"
        ));
    }
    Ok(pair.0)
}

fn pack_document<'a>(
    source: &Path,
    storage: &CatalogStorage,
    cache: &'a mut BTreeMap<String, PackDocument>,
) -> Result<&'a PackDocument, String> {
    if !cache.contains_key(&storage.file) {
        let document: PackDocument = read_json(&source.join(&storage.file))?;
        cache.insert(storage.file.clone(), document);
    }
    Ok(cache.get(&storage.file).expect("pack was inserted"))
}

fn insert_alias(aliases: &mut BTreeSet<String>, original: &str, candidate: &str) {
    let candidate = candidate.trim();
    if !candidate.is_empty() && candidate != original {
        aliases.insert(candidate.to_owned());
    }
}

fn parse_arguments(arguments: &[String]) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let mut source = None;
    let mut output = None;
    let mut report = None;
    let mut index = 0;
    while index < arguments.len() {
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| format!("{} requires a path", arguments[index]))?;
        match arguments[index].as_str() {
            "--source" => source = Some(PathBuf::from(value)),
            "--output" => output = Some(PathBuf::from(value)),
            "--report" => report = Some(PathBuf::from(value)),
            other => return Err(format!("unknown argument {other}")),
        }
        index += 2;
    }
    match (source, output, report) {
        (Some(source), Some(output), Some(report)) => Ok((source, output, report)),
        _ => Err("usage: static-map-match-builder --source <BlueCGWeb full directory> --output <table> --report <json>".to_owned()),
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("cannot parse {}: {error}", path.display()))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let temporary = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .and_then(|value| value.to_str())
            .unwrap_or("out")
    ));
    fs::write(&temporary, bytes)
        .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
    if path.exists() {
        fs::remove_file(path)
            .map_err(|error| format!("cannot replace {}: {error}", path.display()))?;
    }
    fs::rename(&temporary, path)
        .map_err(|error| format!("cannot publish {}: {error}", path.display()))
}
