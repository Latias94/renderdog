# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

- None.

## [0.4.0] - 2026-12-29

### Breaking Changes

- **Workspace reset (`6` crates -> `3` crates)**: Removed `renderdog-replay` (C++ internal Replay ABI shim), `renderdog-winit` (replaced by `renderdog`'s `raw-window-handle` feature), `renderdog-automation`, and `renderdog-mcp`; out-of-process debugging is now unified in the single `renderdog-cli` crate (binary: `renderdog`) paired with an on-demand Agent Skill (`skills/renderdog/SKILL.md`).
- **`renderdog` connection entrypoints**: Removed `RenderDocInApp::new()`, which implicitly fell back to `LoadLibrary`/`dlopen`; migrate optional/production hooks to `RenderDocInApp::connect_injected()` (cross-platform Windows `GetModuleHandleExW` + Linux `RTLD_NOLOAD`), or opt in explicitly with `load()`, `load_default()`, or `connect_or_load_default()`.
- **MSRV floor**: Raised the Minimum Supported Rust Version to Rust `1.89` (required for `std::fs::File::try_lock`).
- **Removed Git submodule**: Removed `third-party/renderdoc`; `renderdog-sys` now vendors the single MIT-licensed `renderdoc_app.h` from RenderDoc `v1.47` (API `1.7.0`).

### Added

- **`renderdog-cli` (`renderdog` binary)**: Added a zero-compile, persistent-session RenderDoc CLI that runs an authenticated loopback NDJSON-RPC replay daemon inside stock `qrenderdoc --python` (no C++ compiler or standalone `renderdoc.pyd` build required), with `startup.lock`/`owner.lock` isolation, per-launch secret handoff, Windows `CreateProcessW(bInheritHandles=FALSE)` pipe-safe detachment, and opt-in `--allow-eval` Python 3.8 probing.
- **3D frame inspection & CI verification**: Added `doctor`, `capture` (TargetControl), `open`/`sessions`/`close`, `thumb`, `ui`, `info`, `passes`, `actions`, `state` (with decoded constant buffer variable values), `bindings` (with bindless `GetAllUsedDescriptors`), `shaders` (`DisassembleShader` across all 14 stages including Task/Mesh/RayTracing), `pixel-history`, `pick`, `buffer` (bounds-capped before `GetBufferData`, supporting `hex`/`u32`/`i32`/`f32`/`f16`/`draw-indirect`/`draw-indexed-indirect`/`dispatch-indirect`), `textures`, `resources`, `annotations`, `save-rt`, `save-tex`, `counters`, `assert pixel`/`assert count`, and pure-Rust PNG `diff` (MAE, PSNR, changed bounding box, heatmap PNG, Unix `0`/`1`/`2` exit codes).
- **RenderDoc 1.7 annotation closed loop**: Structured dot-path annotations written from Rust via `renderdog` (`set_object_annotation` / `set_command_annotation`) are directly filterable in `renderdog actions --annotation`, `renderdog resources --annotation`, and `renderdog annotations`.
- **`renderdog` SDK ergonomics**: Added RAII `FrameCaptureGuard` (`start_frame_capture_guard` with overlap rejection, API 1.4-checked `discard()` returning guard ownership on older runtimes, and non-panicking `Drop`) and an optional `raw-window-handle` feature supporting Win32, Xlib, and Xcb while rejecting unsupported handles instead of coercing them to `NULL` wildcards.
- **Agent Skill & documentation**: Added [skills/renderdog/SKILL.md](https://github.com/Latias94/renderdog/blob/main/skills/renderdog/SKILL.md), [AGENTS.md](https://github.com/Latias94/renderdog/blob/main/AGENTS.md), and complete `missing_docs`-checked Rustdoc across `renderdog` and `renderdog-cli`.

### Fixed

- **SDK FFI safety on older RenderDoc runtimes**: Replaced whole-struct `&RENDERDOC_API_1_7_0` references with version-gated raw pointer field reads (`NonNull<c_void>` + `ptr::addr_of!`), eliminating out-of-bounds reference UB when negotiating API versions earlier than `1.7.0`.
- **RenderDoc 1.7 `String` and `ApiObject` annotations**: Fixed `valueVectorWidth` to `0` for `AnnotationValue::Empty`, `AnnotationValue::String`, and `AnnotationValue::ApiObject` (previously `1`, which RenderDoc `v1.47` rejected with status code `3`).
- **Windows DLL lifetime and Unicode paths**: Switched `connect_injected()` on Windows from `GetModuleHandleA` to refcounted `GetModuleHandleExW` paired with `FreeLibrary` on `Drop`, and switched explicit `load()` to UTF-16 `LoadLibraryW`.
- **Cross-platform SDK compilation**: Removed unconditional `libloading` dependency on non-Linux targets so `renderdog` compiles with zero dynamic-loading FFI dependencies on macOS/WASM and returns `Err(InAppError::NotAvailable)`.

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

### Changed

- Automation: `RenderDocInstallation` is now the main entrypoint for typed bundle and replay workflows.
- Capture/export: Actions and bindings JSONL are now handled as a single bundle workflow, with optional thumbnail saving and opening the capture in the UI.
- Replay: Output export now uses explicit event selection (`last_drawcall` or `event:<id>`), with `last_drawcall` as the default.
- Replay: Texture and output metadata now use typed, flatter fields that are easier to compare across Rust APIs and MCP tool results.
- Paths: Relative capture and output paths are normalized against the caller's working directory across automation and MCP workflows.

### Fixed

- qrenderdoc: Fixed headless `qrenderdoc --python` workflows with RenderDoc's embedded Python runtime.
- Windows: Fixed replay output serialization so normalized paths do not mix slash styles in generated requests.
- Diagnostics: Fixed RenderDoc version parsing for CLI strings such as `renderdoccmd x64 v1.44 ...`.
- Bindings: Fixed pregenerated binding checks across platforms where bindgen may choose different C integer aliases for RenderDoc enum wrappers.
- CI: Fixed clippy, binding regeneration, and workspace crate publish-order checks.

## [0.2.0] - 2026-01-10

### Added

- Export a searchable bindings index (`*.bindings.jsonl`) via `qrenderdoc --python` for fast offline querying.
- Headless replay helpers (via `qrenderdoc --python`): list textures, pick pixels, and save textures to PNG.
- MCP replay tools: `renderdoc_replay_list_textures`, `renderdoc_replay_pick_pixel`, `renderdoc_replay_save_texture_png`, and `renderdoc_replay_save_outputs_png`.
- MCP event search & one-shot bundle workflows (`renderdoc_find_events`, `renderdoc_find_events_and_save_outputs_png`, `renderdoc_capture_and_export_bundle_jsonl`, `renderdoc_export_bundle_jsonl`).
- Practical RenderDoc debugging playbook and GPU marker guide.

### Fixed

- Made `qrenderdoc --python` scripts deterministic and non-interactive via request/response JSON files, fixed Vulkan `Descriptor` output target handling, and normalized caller `cwd`-relative paths.

## [0.1.0] - 2026-01-09

### Added

- Initial release of `renderdog` (API 1.0–1.6), `renderdog-sys`, `renderdog-automation`, `renderdog-mcp`, and `renderdog-winit`.

[Unreleased]: https://github.com/Latias94/renderdog/compare/v0.4.0...HEAD
[0.4.0]: https://github.com/Latias94/renderdog/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/Latias94/renderdog/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/Latias94/renderdog/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/Latias94/renderdog/releases/tag/v0.1.0
