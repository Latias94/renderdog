# renderdog

[![CI](https://github.com/Latias94/renderdog/actions/workflows/ci.yml/badge.svg)](https://github.com/Latias94/renderdog/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/renderdog.svg)](https://crates.io/crates/renderdog)
[![docs.rs](https://docs.rs/renderdog/badge.svg)](https://docs.rs/renderdog)

**Modern Rust RenderDoc 1.7 in-application SDK + zero-compile, persistent-session AI graphics debugging CLI for Windows & Linux.**

This project is **not affiliated with RenderDoc**. RenderDoc itself is developed by Baldur Karlsson:
https://github.com/baldurk/renderdoc

## Why `renderdog`?

1. **Modern Rust In-App SDK (`renderdog`, API 1.0–1.7)**:
   - Safe runtime version negotiation (`1.7.0` down to `1.0.0`) with zero out-of-bounds struct references on older RenderDoc runtimes.
   - Safe-by-default `RenderDocInApp::connect_injected()` (`GetModuleHandleExW` refcounted on Windows, `RTLD_NOLOAD` on Linux, zero-dependency compile-time no-op returning `NotAvailable` on macOS/other platforms).
   - RAII `FrameCaptureGuard`, optional `raw-window-handle` feature, and full **RenderDoc 1.7 `SetObjectAnnotation` / `SetCommandAnnotation`** support.
   - Zero `libclang` / `bindgen` requirement at build time (`renderdog-sys` ships pregenerated bindings + a single vendored MIT `renderdoc_app.h`).
2. **Zero-Compile Persistent-Session CLI (`renderdog-cli` / binary `renderdog`)**:
   - Drives **stock `qrenderdoc --python`** directly (works out of the box with Scoop / official Windows MSI / distro packages — no Visual Studio build, no compiling `renderdoc.pyd` from source, no C++ Replay ABI lock-in).
   - Keeps a single detached replay daemon hot per capture so iterative queries (`passes`, `actions`, `state`, `bindings`, `shaders`, `pixel-history`, `pick`, `buffer`, `save-rt`, `assert`, `diff`, opt-in `eval`) reuse the loaded GPU `ReplayController` instead of cold-starting `qrenderdoc` every command.
   - **RenderDoc 1.7 Annotation Closed Loop**: Structured dot-path annotations written by your Rust engine via `renderdog` are directly filterable in `renderdog actions --annotation`, `renderdog resources --annotation`, and `renderdog annotations`.
   - Ships with an on-demand Agent Skill ([skills/renderdog/SKILL.md](skills/renderdog/SKILL.md)) for Claude Code, Codex, and Antigravity (zero idle context tokens).

## Workspace Crates

| Crate | Purpose |
| :--- | :--- |
| [`renderdog-sys`](crates/renderdog-sys) | Low-level FFI bindings for `renderdoc_app.h` (API 1.0–1.7, pregenerated + vendored header). |
| [`renderdog`](crates/renderdog) | Safe Rust in-application capture & annotation SDK for game engines and renderers. |
| [`renderdog-cli`](crates/renderdog-cli) | Persistent-session RenderDoc CLI (`renderdog`) for AI agents, terminal workflows, and CI. |

## Platform Support

- **Windows (x86_64)**: Primary target for in-app capture and CLI replay/inspection (DX12, Vulkan, D3D11, OpenGL).
- **Linux (x86_64)**: Supported for in-app capture (`RTLD_NOLOAD` / `dlopen`) and CLI replay/inspection (Vulkan, OpenGL; sets `QT_QPA_PLATFORM=offscreen` automatically when no display env is present).
- **macOS & other targets**: RenderDoc does not support Metal debugging. The `renderdog` library crate compiles cleanly with zero platform dynamic-loading dependencies and returns `Err(InAppError::NotAvailable)` so cross-platform engines can depend on `renderdog` unconditionally.

## Installation

```bash
# Engine / renderer in-app SDK
cargo add renderdog
# Optional raw-window-handle integration (Win32 / Xlib / Xcb):
cargo add renderdog --features raw-window-handle

# CLI tool (`renderdog` binary)
cargo install renderdog-cli
```

Prebuilt binaries for Windows and Linux are also attached to GitHub Releases.

### Prerequisites for `renderdog` CLI

Install stock RenderDoc (`qrenderdoc` + `renderdoccmd`), e.g. `scoop install renderdoc` or the official installer. `renderdog` auto-detects:
1. `RENDERDOG_RENDERDOC_DIR`
2. Windows default locations (`%USERPROFILE%\scoop\apps\renderdoc\current`, `%ProgramFiles%\RenderDoc`, `%LOCALAPPDATA%\Programs\RenderDoc`)
3. `PATH`

Verify your setup with:

```bash
renderdog doctor
```

## Quick Start: In-App SDK (`renderdog`)

```rust,no_run
use renderdog::{AnnotationValue, RenderDocInApp};

// Safe for production builds: only attaches if RenderDoc is already loaded in-process.
if let Ok(rd) = RenderDocInApp::connect_injected() {
    let guard = rd.start_frame_capture_guard(None, None)?;
    if rd.supports_annotations() {
        // Attach structured RenderDoc 1.7 annotations searchable via `renderdog` CLI.
        let _ = rd.set_capture_title("Main Frame");
    }
    // ... render frame ...
    guard.finish()?;
}
# Ok::<(), renderdog::InAppError>(())
```

See [crates/renderdog/README.md](crates/renderdog/README.md) and `crates/renderdog/examples/` for full examples including `set_object_annotation`, `set_command_annotation`, and `raw-window-handle`.

## Quick Start: Persistent-Session CLI (`renderdog`)

```bash
# Open a capture once into a hot background replay daemon
renderdog open captures/frame.rdc

# Inspect passes, actions, and RenderDoc 1.7 annotations
renderdog passes
renderdog actions --only-draws --marker MainPass
renderdog actions --only-draws --annotation nara.entity_id=42
renderdog resources --annotation nara.resource.role=color_params_ubo
renderdog annotations

# Root-cause a pixel or draw call
renderdog pixel-history 960 540 --eid 142
renderdog pick 960 540 --eid 142
renderdog state --eid 142 --json
renderdog bindings --eid 142 --include-unused
renderdog shaders --eid 142 --stage pixel --disassemble
renderdog buffer ColorParamsUBO --eid 142 --format f32 --length 16
renderdog buffer IndirectArgs --eid 142 --format draw-indexed-indirect

# Export images, run CI assertions, and diff two captures
renderdog save-rt --eid 142 -o out/rt0.png
renderdog assert pixel 960 540 --eid 142 --expect 0.25,0.75,0.5,1.0 --tolerance 0.02
renderdog assert count --only-draws --marker MainPass --eq 1
renderdog diff before.rdc after.rdc --save-diff out/diff_heatmap.png

# Opt-in Python 3.8 eval escape hatch inside the live ReplayController
renderdog open captures/frame.rdc --allow-eval --reload
renderdog eval --eid 142 'result = {"api": str(controller.GetAPIProperties().pipelineType)}'

# Clean up background daemons
renderdog close --all
```

Every command outputs compact TSV/text by default and supports `--json` for structured machine output. Exit codes follow Unix/diff conventions (`0` = ok/pass, `1` = assertion/diff mismatch, `2` = error).

## Using with AI Agents

Install or point your agent to [skills/renderdog/SKILL.md](skills/renderdog/SKILL.md). Agents invoke `renderdog` directly via the terminal on demand — zero always-on MCP context bloat, full shell composability, and direct PNG inspection.

## Migrating from `0.3.x`

`0.4.0` is a clean architectural reset:
- **Removed `renderdog-replay`**: C++ Replay ABI bindings are replaced by the stock `qrenderdoc --python` persistent daemon inside `renderdog-cli`.
- **Removed `renderdog-winit`**: Replaced by `renderdog --features raw-window-handle` (zero `winit` version churn).
- **Removed `renderdog-automation` & `renderdog-mcp`**: Replaced by the single `renderdog` CLI binary (`renderdog-cli`) + `skills/renderdog/SKILL.md`.
- **`renderdog` SDK breaking changes**: `RenderDocInApp::new()` was removed in favor of explicit `connect_injected()` (recommended) / `load()` / `load_default()` / `connect_or_load_default()`. See [CHANGELOG.md](CHANGELOG.md).

## License

Dual-licensed under `MIT OR Apache-2.0`. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
