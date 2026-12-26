# Development Provenance

- Game file formats and client behavior are implemented from written behavioral
  specifications and synthetic test fixtures.
- Local game files may be used for optional conformance tests, but they are
  never committed or included in release archives.
- Runtime integration is read-only: no process memory writes, DLL injection,
  remote threads, game function calls, input automation, or packet modification.
- The product name, icon, theme, and interface are original to this project.
- The application icon is deterministically drawn by
  `tools/generate-app-icon.ps1` and embedded into release executables from
  `assets/app-icon.png`.
- BlueCG builds embed the compact static gate graph and map-directory match
  table compiled from the archive in BlueCGWeb, which in turn was derived from
  public BlueCG Pocket static map JSON and the public client's fixed corridor
  table. The graph supplies exit labels and map-library relationship hints;
  route planning remains limited to the current map. Snapshot dates, SHA-256
  values, evidence-bit semantics and limits are documented in
  `crates/cg-route/data/SOURCES.md` and `docs/bluecg-static-map-matching.md`.
  Runtime operation is fully offline; the game remains authoritative for
  dynamic exits and landing cells.

