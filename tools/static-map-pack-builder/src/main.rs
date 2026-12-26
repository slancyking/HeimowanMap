use cg_core::Cell;
use cg_map::{
    decode_grid_layer, decode_walk_bitmap, StaticGate, StaticMap, StaticMapArchiveBuilder,
    StaticMapKind,
};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize)]
struct Manifest {
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    kind: String,
    #[serde(default)]
    id: Option<i32>,
    #[serde(default)]
    line: Option<u16>,
    #[serde(default)]
    pack: Option<String>,
    path: String,
}

#[derive(Deserialize)]
struct Catalog {
    nodes: Vec<CatalogNode>,
}

#[derive(Deserialize)]
struct CatalogNode {
    id: i32,
    name: String,
}

#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    w: Option<u32>,
    #[serde(default)]
    h: Option<u32>,
    #[serde(default)]
    g: Option<String>,
    #[serde(default)]
    o: Option<String>,
    #[serde(default)]
    walk: Option<String>,
    #[serde(default)]
    enter: Option<[i32; 2]>,
    #[serde(default)]
    gates: Option<Vec<[i32; 3]>>,
    #[serde(default)]
    puk: Option<bool>,
    #[serde(default)]
    rooms: Option<BTreeMap<String, Room>>,
}

#[derive(Deserialize)]
struct Room {
    #[serde(default)]
    name: Option<String>,
    w: u32,
    h: u32,
    g: String,
    o: String,
    walk: String,
    #[serde(default)]
    enter: Option<[i32; 2]>,
    #[serde(default)]
    puk: Option<bool>,
}

struct LayerFields<'a> {
    width: u32,
    height: u32,
    ground: &'a str,
    objects: &'a str,
    walk: &'a str,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("static-map-pack-builder: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let (source, output) = parse_arguments(&arguments)?;
    let manifest_path = source.join("manifest.json");
    let manifest: Manifest = read_json(&manifest_path)?;
    let catalog: Catalog = read_json(&source.join("catalog.json"))?;
    let names: BTreeMap<i32, String> = catalog
        .nodes
        .into_iter()
        .map(|node| (node.id, node.name))
        .collect();

    let mut builder = StaticMapArchiveBuilder::new();
    let mut cell_count = 0_u64;
    for asset in &manifest.assets {
        let relative = safe_relative(&asset.path)?;
        let document: Document = read_json(&source.join("raw").join(relative))?;
        match asset.kind.as_str() {
            "travel" | "travel-variant" => {
                let id = asset
                    .id
                    .ok_or_else(|| format!("manifest asset {} has no id", asset.path))?;
                let line = if asset.kind == "travel-variant" {
                    asset
                        .line
                        .ok_or_else(|| format!("variant {} has no line", asset.path))?
                } else {
                    0
                };
                let puk = document.puk.unwrap_or(false);
                let map = StaticMap::from_layers(
                    id,
                    line,
                    if line == 0 {
                        StaticMapKind::Travel
                    } else {
                        StaticMapKind::TravelVariant
                    },
                    document
                        .name
                        .clone()
                        .or_else(|| names.get(&id).cloned())
                        .unwrap_or_else(|| format!("地图 {id}")),
                    puk,
                    document
                        .w
                        .ok_or_else(|| format!("{} has no w", asset.path))?,
                    document
                        .h
                        .ok_or_else(|| format!("{} has no h", asset.path))?,
                    decode_grid_layer(
                        document
                            .g
                            .as_deref()
                            .ok_or_else(|| format!("{} has no g", asset.path))?,
                        document.w.unwrap(),
                        document.h.unwrap(),
                    )
                    .map_err(|error| format!("{} ground: {error}", asset.path))?,
                    decode_grid_layer(
                        document
                            .o
                            .as_deref()
                            .ok_or_else(|| format!("{} has no o", asset.path))?,
                        document.w.unwrap(),
                        document.h.unwrap(),
                    )
                    .map_err(|error| format!("{} objects: {error}", asset.path))?,
                    decode_walk_bitmap(
                        document
                            .walk
                            .as_deref()
                            .ok_or_else(|| format!("{} has no walk", asset.path))?,
                        document.w.unwrap(),
                        document.h.unwrap(),
                    )
                    .map_err(|error| format!("{} walk: {error}", asset.path))?,
                    document.enter.map(|point| Cell::new(point[0], point[1])),
                    document
                        .gates
                        .unwrap_or_default()
                        .into_iter()
                        .map(|gate| StaticGate {
                            cell: Cell::new(gate[0], gate[1]),
                            destination_map: gate[2],
                        })
                        .collect(),
                )
                .map_err(|error| format!("{}: {error}", asset.path))?;
                cell_count += map.cell_count() as u64;
                builder.add(map).map_err(|error| error.to_string())?;
            }
            "pack" => {
                if asset.pack.as_deref() == Some("city") {
                    let map = build_direct_city(1000, &names, &document, &asset.path)?;
                    cell_count += map.cell_count() as u64;
                    builder.add(map).map_err(|error| error.to_string())?;
                    continue;
                }
                let rooms = document
                    .rooms
                    .as_ref()
                    .ok_or_else(|| format!("pack {} has no rooms table", asset.path))?;
                for (raw_id, room) in rooms {
                    let id = raw_id
                        .parse::<i32>()
                        .map_err(|_| format!("{} room id {raw_id} is invalid", asset.path))?;
                    let map = build_room(id, &names, room, &asset.path)?;
                    cell_count += map.cell_count() as u64;
                    builder.add(map).map_err(|error| error.to_string())?;
                }
            }
            other => return Err(format!("unsupported manifest asset kind {other}")),
        }
    }

    let maps = builder.len();
    let archive = builder.finish();
    if let Some(parent) = output.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
    }
    let temporary = output.with_extension("hmapack.tmp");
    fs::write(&temporary, &archive)
        .map_err(|error| format!("cannot write {}: {error}", temporary.display()))?;
    if output.exists() {
        fs::remove_file(&output)
            .map_err(|error| format!("cannot replace {}: {error}", output.display()))?;
    }
    fs::rename(&temporary, &output)
        .map_err(|error| format!("cannot publish {}: {error}", output.display()))?;
    println!(
        "compiled {maps} maps, {cell_count} cells, {} bytes -> {}",
        archive.len(),
        output.display()
    );
    Ok(())
}

fn build_direct_city(
    id: i32,
    names: &BTreeMap<i32, String>,
    document: &Document,
    source: &str,
) -> Result<StaticMap, String> {
    let fields = LayerFields {
        width: document.w.ok_or_else(|| format!("{source} has no w"))?,
        height: document.h.ok_or_else(|| format!("{source} has no h"))?,
        ground: document
            .g
            .as_deref()
            .ok_or_else(|| format!("{source} has no g"))?,
        objects: document
            .o
            .as_deref()
            .ok_or_else(|| format!("{source} has no o"))?,
        walk: document
            .walk
            .as_deref()
            .ok_or_else(|| format!("{source} has no walk"))?,
    };
    let map = build_map(
        id,
        0,
        StaticMapKind::PackDirect,
        names
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "法蘭城".to_owned()),
        document.puk.unwrap_or(false),
        &fields,
        document.enter,
    )?;
    Ok(map)
}

fn build_room(
    id: i32,
    names: &BTreeMap<i32, String>,
    room: &Room,
    source: &str,
) -> Result<StaticMap, String> {
    let fields = LayerFields {
        width: room.w,
        height: room.h,
        ground: &room.g,
        objects: &room.o,
        walk: &room.walk,
    };
    build_map(
        id,
        0,
        StaticMapKind::PackRoom,
        room.name
            .clone()
            .or_else(|| names.get(&id).cloned())
            .unwrap_or_else(|| format!("地图 {id}")),
        room.puk.unwrap_or(false),
        &fields,
        room.enter,
    )
    .map_err(|error| format!("{source} room {id}: {error}"))
}

fn build_map(
    id: i32,
    line: u16,
    kind: StaticMapKind,
    name: String,
    puk: bool,
    fields: &LayerFields<'_>,
    enter: Option<[i32; 2]>,
) -> Result<StaticMap, String> {
    StaticMap::from_layers(
        id,
        line,
        kind,
        name,
        puk,
        fields.width,
        fields.height,
        decode_grid_layer(fields.ground, fields.width, fields.height).map_err(|e| e.to_string())?,
        decode_grid_layer(fields.objects, fields.width, fields.height)
            .map_err(|e| e.to_string())?,
        decode_walk_bitmap(fields.walk, fields.width, fields.height).map_err(|e| e.to_string())?,
        enter.map(|point| Cell::new(point[0], point[1])),
        Vec::new(),
    )
    .map_err(|error| error.to_string())
}

fn parse_arguments(arguments: &[String]) -> Result<(PathBuf, PathBuf), String> {
    let mut source = None;
    let mut output = None;
    let mut index = 0;
    while index < arguments.len() {
        let flag = &arguments[index];
        let value = arguments
            .get(index + 1)
            .ok_or_else(|| format!("{flag} requires a path"))?;
        match flag.as_str() {
            "--source" => source = Some(PathBuf::from(value)),
            "--output" => output = Some(PathBuf::from(value)),
            other => return Err(format!("unknown argument {other}")),
        }
        index += 2;
    }
    match (source, output) {
        (Some(source), Some(output)) => Ok((source, output)),
        _ => Err(
            "usage: static-map-pack-builder --source <BlueCGWeb full directory> --output <archive>"
                .to_owned(),
        ),
    }
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let bytes =
        fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map_err(|error| format!("cannot parse {}: {error}", path.display()))
}

fn safe_relative(path: &str) -> Result<PathBuf, String> {
    let relative = Path::new(path);
    if relative.is_absolute()
        || relative
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!("manifest path {path:?} is not relative"));
    }
    Ok(relative.to_path_buf())
}
