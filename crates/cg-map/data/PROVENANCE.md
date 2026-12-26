# BlueCG static map archive provenance

`bluecg-static-maps.hmapack` is a compiled binary archive, not a copy of the source JSON corpus.

- Source project: BlueCGWeb `protocol/maps/full` (`manifest.json`, `catalog.json`, `raw/travel`, `raw/packs`).
- Source observation timestamp: `2026-12-25T09:48:17.164Z`.
- Builder: `tools/static-map-pack-builder` (`HMWMAP01`, format version 1).
- Contents: 4,215 documents, 53,898,578 logical cells, 21,819,730 archive bytes.
- SHA-256: `A1DAC1112D85BEEA67A2B0235118BD219C33D560798355B9F1B7FC616063EC18`.
- Excluded: the deprecated converted-map experiment subtree, WebP texture pages and all source collection/analysis tools.

The archive stores little-endian `g`/`o` Uint16 layers, the packed `walk` bitmap, dimensions, entry/gate coordinates, names and per-map variant identity. Every map is independently Deflate-compressed for lazy random access at runtime.
