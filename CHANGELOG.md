# Changelog

All notable changes to this project will be documented in this file.

The format is based on Keep a Changelog, and this project adheres to Semantic Versioning.

## [0.4.0] - 2026-12-29

### Breaking Changes

- **Workspace reset (6 crates → 3 crates)**:
  - Removed `renderdog-replay` (C++/cxx internal ABI shim), `renderdog-winit` (replaced by `renderdog`'s `raw-window-handle` feature), `renderdog-automation`, and `renderdog-mcp`.
  - Replaced out-of-process automation and always-on MCP with a single zero-compile, persistent-session CLI crate `renderdog-cli` (binary: `renderdog`) plus an on-demand Agent Skill (`skills/renderdog/SKILL.md`).
- **`renderdog` SDK connection API**:
  - Removed `RenderDocInApp::new()` (which implicitly fell back to `LoadLibrary`/`dlopen`). Use `RenderDocInApp::connect_injected()` (zero-load, cross-platform Windows + Linux `RTLD_NOLOAD`), or opt in explicitly via `load()`, `load_default()`, or `connect_or_load_default()`.
- **Minimum Supported Rust Version**: Set `rust-version = "1.89"` (required for `std::fs::File::try_lock`).
- **Removed `third-party/renderdoc` Git submodule**: `renderdog-sys` now vendors the single MIT-licensed `vendor/renderdoc_app.h` (RenderDoc v1.47 / API 1.7.0).

### Added

- **`renderdog-cli` (`renderdog` binary)**:
  - Persistent headless replay daemon running inside stock `qrenderdoc --python` (zero C++ build, no standalone `renderdoc.pyd` required) with `startup.lock` / lifetime `owner.lock` ownership separation, per-launch bootstrap secret handoff, bounded multi-threaded loopback NDJSON-RPC with anti-HTTP/CSRF guard, and Windows `CreateProcessW(bInheritHandles=FALSE)` zero-pipe-leak detachment.
  - Full 3D inspection surface: `doctor`, `capture`, `open`, `sessions`, `close`, `thumb`, `ui`, `info`, `passes`, `actions`, `state` (with unpacked CBuffer variable values), `bindings` (bindless-aware `GetAllUsedDescriptors`), `shaders` (`DisassembleShader` across all 14 stages including Task/Mesh/RayTracing), `pixel-history`, `pick`, `buffer` (bounds-capped before `GetBufferData`, with `draw-indirect`, `draw-indexed-indirect`, `dispatch-indirect`, `f16`/`f32`/`u32`/`i32`/`hex`), `textures`, `resources`, `annotations`, `save-rt`, `save-tex`, `counters`.
  - RenderDoc 1.7 annotation closed loop: filter `actions` and `resources` by dotted key-value paths (`--annotation key[=val]`) written from Rust via `renderdog`.
  - Automated CI verification: `assert pixel`, `assert count`, and `diff` (pure-Rust PNG pixel comparison with MAE/PSNR/changed bounding box + heatmap PNG, Unix `0`/`1`/`2` exit codes).
  - Controlled `eval` escape hatch (disabled by default; opt in explicitly via `--allow-eval`).
- **`renderdog` SDK**:
  - RAII `FrameCaptureGuard` (`start_frame_capture_guard`) with overlap rejection, exact `(device, window)` pairing, API 1.4-checked `discard()` returning guard ownership on unsupported runtimes, and non-panicking `Drop`.
  - Optional `raw-window-handle` feature supporting Win32, Xlib, and Xcb while rejecting unsupported handles explicitly (never coercing to `NULL` wildcard).
- **Agent Skill & Docs**: Added `skills/renderdog/SKILL.md` and `AGENTS.md`.

### Fixed

- **SDK FFI memory safety**: Replaced whole-struct `&RENDERDOC_API_1_7_0` references with version-gated raw pointer field reads (`NonNull<c_void>` + `ptr::addr_of!`), eliminating potential UB when connecting to older RenderDoc runtimes with shorter API tables.
- **RenderDoc 1.7 `String` / `ApiObject` annotations**: Fixed `valueVectorWidth` to `0` for `Empty`, `String`, and `ApiObject` (previously `1`, which RenderDoc 1.47 rejected with error code `3`).
- **Windows DLL lifetime**: `connect_injected()` now uses `GetModuleHandleExW` to increment the module reference count (paired with `FreeLibrary` on `Drop`), and `load()` uses UTF-16 `LoadLibraryW` for Unicode paths.
- **macOS & non-Linux targets**: `renderdog` no longer pulls `libloading`/`libc`/`windows-sys` on unsupported targets and returns `Err(InAppError::NotAvailable)` cleanly.

## [0.3.0] - 2026-05-03

### Breaking Changes

- RenderDoc: Updated the bundled API snapshot to RenderDoc 1.44. Replay sessions and diagnostics now expect a matching RenderDoc 1.44 runtime and report version mismatches explicitly.
- `renderdog-sys`: If you regenerate bindings yourself, provide the workspace RenderDoc submodule or `RENDERDOG_SYS_HEADER`; the published crate now relies on pregenerated bindings instead of shipping a fallback header.
- Automation/MCP: Simplified capture/export/find/replay request and response JSON into flatter workflow-oriented payloads. If you construct MCP requests by hand or deserialize tool output, review the updated examples before upgrading.
- In-app: Removed the deprecated `RenderDog` alias. Use `RenderDocInApp`.
- Automation/MCP: Removed obsolete low-level capture and command entrypoints. Use the bundle, replay, and diagnostics workflows instead.

### Added

- In-app: Richer object and command annotation helpers when RenderDoc API 1.7.0 is available.
- Linux: In-app helpers that can connect to an already-loaded RenderDoc library without loading a new one first.
- Replay: Experimental `renderdog-replay` crate for stateful replay sessions, currently covering texture listing, pixel picking, and texture PNG export.
- Diagnostics: Structured RenderDoc environment reports in `renderdog-automation` and `renderdog-mcp`, including installation discovery, `renderdoccmd` version probing, Vulkan layer analysis, warnings, and suggested fix commands.

## [0.2.0] - 2026-01-10

- Export searchable bindings index, headless replay helpers, playbooks, and MCP workflows.

## [0.1.0] - 2026-01-09

- Initial release of `renderdog`, `renderdog-sys`, `renderdog-automation`, `renderdog-mcp`, and `renderdog-winit`.
