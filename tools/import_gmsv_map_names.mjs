#!/usr/bin/env node
// Import classic official-server map names from a GMSV data directory.
//
// MapTransName.txt is conventionally GBK encoded and maps the first five
// digits of each server-side map resource to a display name.  Only numeric
// map files present in the BlueCG client are emitted; curated entries already
// maintained by the app keep their names, aliases and annotations.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const OUTPUT = path.join(ROOT, "crates", "cg-guide", "data", "gmsv_maps.json");
const CURATED = [
  path.join(ROOT, "crates", "cg-guide", "data", "bluecg_maps.json"),
  path.join(ROOT, "crates", "cg-guide", "data", "bluecg_wiki_maps.json"),
];

function argument(name) {
  const index = process.argv.indexOf(name);
  return index >= 0 ? process.argv[index + 1] : undefined;
}

const mapTransName = argument("--map-trans");
const clientMapDirectory = argument("--client-map-dir");
if (!mapTransName || !clientMapDirectory) {
  throw new Error(
    "usage: node tools/import_gmsv_map_names.mjs --map-trans <MapTransName.txt> --client-map-dir <BlueCG/map/0>",
  );
}

function numericMapIds(file) {
  const ids = new Set();
  for (const entry of JSON.parse(fs.readFileSync(file, "utf8")).maps ?? []) {
    const match = /\/0\/(\d+)\.dat$/.exec(entry.id ?? "");
    if (match) ids.add(Number.parseInt(match[1], 10));
  }
  return ids;
}

function shouldSkip(stem, name) {
  if (/sample|testfloor|bgm/i.test(stem) || /bgm/i.test(name)) return "technical";
  if (/[?？]/.test(name) || /^\d+$/.test(name) || name.length < 2) return "ambiguous";
  if (/^地[图圖]\s*\d+$/.test(name)) return "generic";
  return null;
}

const curatedIds = new Set();
for (const file of CURATED) {
  for (const id of numericMapIds(file)) curatedIds.add(id);
}

const clientIds = new Set(
  fs
    .readdirSync(clientMapDirectory, { withFileTypes: true })
    .filter((entry) => entry.isFile() && /^\d+\.dat$/i.test(entry.name))
    .map((entry) => Number.parseInt(entry.name, 10)),
);

const input = fs.readFileSync(mapTransName);
const text = new TextDecoder("gbk").decode(input);
const seenIds = new Set();
const maps = [];
const skipped = new Map();

for (const rawLine of text.split(/\r?\n/)) {
  if (!rawLine.trim()) continue;
  const tab = rawLine.indexOf("\t");
  if (tab < 0) continue;
  const stem = rawLine.slice(0, tab).trim();
  const rawName = rawLine.slice(tab + 1).trim();
  const name = rawName.split("|", 2)[0].trim().replace(/\s+/g, " ");
  const match = /^(?:cg2_|cg_|ex_)?(\d{5})/i.exec(stem);
  if (!match) continue;
  const numericId = Number.parseInt(match[1], 10);
  if (seenIds.has(numericId)) continue;
  seenIds.add(numericId);

  let reason = null;
  if (!clientIds.has(numericId)) reason = "not-in-client";
  else if (curatedIds.has(numericId)) reason = "already-curated";
  else reason = shouldSkip(stem, name);
  if (reason) {
    skipped.set(reason, (skipped.get(reason) ?? 0) + 1);
    continue;
  }

  maps.push({
    id: `bluecg:map/0/${numericId}.dat`,
    name,
    bindings: [
      {
        profile: "bluecg",
        relative_path: `map\\0\\${numericId}.dat`,
      },
    ],
    _sort: numericId,
  });
}

maps.sort((left, right) => left._sort - right._sort);
for (const entry of maps) delete entry._sort;

const output = {
  source: {
    format: "GMSV MapTransName.txt",
    encoding: "gbk",
    scope: "classic official map names shared with the BlueCG client",
    map_trans_name_sha256: crypto.createHash("sha256").update(input).digest("hex"),
    imported_maps: maps.length,
  },
  maps,
};
fs.writeFileSync(OUTPUT, `${JSON.stringify(output, null, 2)}\n`, "utf8");
console.log(
  JSON.stringify(
    {
      output: path.relative(ROOT, OUTPUT),
      imported: maps.length,
      skipped: Object.fromEntries([...skipped].sort()),
    },
    null,
    2,
  ),
);
