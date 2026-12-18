# Development Provenance

- This repository has a new Git history and does not copy the C# implementation.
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

