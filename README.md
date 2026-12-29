<p align="center">
  <img src="assets/icon.svg" width="128" height="128" alt="renderdog icon" />
</p>

<h1 align="center">renderdog</h1>

<p align="center">
  <strong>Modern Rust RenderDoc 1.7 in-application SDK + zero-compile, persistent-session AI graphics debugging CLI for Windows &amp; Linux.</strong>
</p>

<p align="center">
  <a href="https://github.com/Latias94/renderdog/actions/workflows/ci.yml"><img src="https://github.com/Latias94/renderdog/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://crates.io/crates/renderdog"><img src="https://img.shields.io/crates/v/renderdog.svg" alt="crates.io" /></a>
  <a href="https://docs.rs/renderdog"><img src="https://docs.rs/renderdog/badge.svg" alt="docs.rs" /></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/MSRV-1.89-blue.svg" alt="MSRV 1.89" /></a>
  <a href="LICENSE-MIT"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg" alt="License: MIT OR Apache-2.0" /></a>
</p>

<p align="center">
  <sub>This project is <strong>not affiliated with RenderDoc</strong>. RenderDoc is developed by Baldur Karlsson at <a href="https://github.com/baldurk/renderdoc">baldurk/renderdoc</a>.</sub>
</p>

---

## Architecture at a Glance

```text
┌─────────────────────────────────────────────┐       ┌──────────────────────────────────────────────────┐
│  Your Rust Renderer / Engine                │       │  Terminal / CI / AI Agent (Claude, Codex, AGY)   │
│  `cargo add renderdog` (API 1.0–1.7)        │       │  `renderdog` CLI  +  skills/renderdog/SKILL.md   │
│   • connect_injected() (0-load, refcounted) │       │   • doctor / capture / open / sessions / close   │
│   • FrameCaptureGuard (RAII)                │       │   • passes / actions / state / bindings / shaders│
│   • set_object/command_annotation() (1.7)   │       │   • pixel-history / pick / buffer / save-rt      │
└──────────────────────┬──────────────────────┘       │   • assert / diff (PNG heatmap) / opt-in eval    │
                       │ writes .rdc + 1.7 annotations└────────────────────────┬─────────────────────────┘
                       ▼                                                       │ authenticated loopback
              ┌────────────────┐                                               │ NDJSON-RPC (owner.lock)
              │   frame.rdc    │ ◄─────────────────────────────────────────────▼─────────────────────────┐
              └────────────────┘          Stock `qrenderdoc --python` Persistent Replay Daemon           │
                                          (Zero C++ build · No custom renderdoc.pyd · Stock Scoop / MSI) │
                                          └──────────────────────────────────────────────────────────────┘
```

### Why `renderdog`?

- **Modern Rust In-App SDK (`renderdog`, API `1.0`–`1.7`)**:
  - Runtime version negotiation (`1.7.0` down to `1.0.0`) using raw pointer field projection (`NonNull<c_void>` + `ptr::addr_of!`) — never forms out-of-bounds references on older RenderDoc runtimes.
  - Safe-by-default `RenderDocInApp::connect_injected()` (Windows refcounted `GetModuleHandleExW`, Linux `RTLD_NOLOAD`, zero-dependency compile-time `NotAvailable` on macOS/WASM).
  - RAII `FrameCaptureGuard`, optional `raw-window-handle` 0.6 feature (Win32/Xlib/Xcb), and full **RenderDoc 1.7** structured object/command annotations.
  - Zero `libclang` / Git submodule requirement at build time (`renderdog-sys` ships pregenerated bindings + a single vendored MIT `renderdoc_app.h` from RenderDoc `v1.47`).
- **Zero-Compile Persistent-Session CLI (`renderdog-cli` / binary `renderdog`)**:
  - Drives stock `qrenderdoc --python` directly (works out of the box with Scoop, official Windows MSI, or Linux distro packages — no Visual Studio build, no compiling `renderdoc.pyd` from source, no C++ Replay ABI lock-in).
  - Keeps one detached replay owner hot per capture (`startup.lock` + lifetime `owner.lock`, Windows `CreateProcessW(bInheritHandles=FALSE)` zero-pipe-hang detachment) so iterative queries reuse the loaded GPU `ReplayController` instead of cold-starting `qrenderdoc` every command.
  - **RenderDoc 1.7 Annotation Closed Loop**: Structured dot-path annotations emitted by your Rust renderer via `renderdog` are directly searchable via `renderdog actions --annotation`, `renderdog resources --annotation`, and `renderdog annotations`.
  - Ships with an on-demand Agent Skill ([skills/renderdog/SKILL.md](skills/renderdog/SKILL.md)) so AI coding agents pay zero idle context tokens.

---

## Workspace Crates

| Crate | Binary / Role | crates.io |
| :--- | :--- | :--- |
| [`crates/renderdog-sys`](crates/renderdog-sys) | Low-level FFI bindings for `renderdoc_app.h` (API 1.0–1.7, pregenerated + vendored header) | `renderdog-sys` |
| [`crates/renderdog`](crates/renderdog) | Lightweight, safe Rust in-app capture & 1.7 annotation SDK | `renderdog` |
| [`crates/renderdog-cli`](crates/renderdog-cli) | Synchronous Rust CLI (`renderdog`) + embedded Python 3.8 persistent replay daemon | `renderdog-cli` |

## Platform Support

| Platform | `renderdog` SDK | `renderdog` CLI |
| :--- | :--- | :--- |
| **Windows (x86_64)** | Primary (`GetModuleHandleExW` / `LoadLibraryW`) | Primary (DX12, Vulkan, D3D11, OpenGL; Scoop / MSI / PATH) |
| **Linux (x86_64)** | Supported (`RTLD_NOLOAD` / `dlopen`) | Supported (Vulkan, OpenGL; automatic `QT_QPA_PLATFORM=offscreen` when headless) |
| **macOS / WASM / other** | Compiles cleanly with zero dynamic-loading deps; returns `Err(InAppError::NotAvailable)` | Not supported (use Metal validation + Xcode `.gputrace` on macOS) |

---

## Installation

```bash
# In-app Rust SDK for your game engine or renderer
cargo add renderdog
# Optional raw-window-handle 0.6 helpers (Win32 / Xlib / Xcb):
cargo add renderdog --features raw-window-handle

# Persistent-session CLI (`renderdog` binary)
cargo install renderdog-cli
```

Prebuilt Windows (`x86_64-pc-windows-msvc`) and Linux (`x86_64-unknown-linux-gnu`) release archives (bundling `renderdog` + `skills/renderdog/SKILL.md` + `SHA256SUMS.txt`) are published on [GitHub Releases](https://github.com/Latias94/renderdog/releases).

### RenderDoc Prerequisites (for CLI)

Install any standard RenderDoc distribution providing `qrenderdoc` and `renderdoccmd` (for example `scoop install renderdoc` or the official installer from <https://renderdoc.org/builds>). `renderdog` detects RenderDoc automatically via:

1. `RENDERDOG_RENDERDOC_DIR`
2. Windows defaults (`%USERPROFILE%\scoop\apps\renderdoc\current`, `%ProgramFiles%\RenderDoc`, `%LOCALAPPDATA%\Programs\RenderDoc`)
3. `PATH`

Check installation health and Vulkan layer registration with:

```bash
renderdog doctor
```

---

## Quick Start: In-App SDK (`renderdog`)

```rust,no_run
use renderdog::{GlResourceReference, InAppError, RenderDocInApp};

fn render_frame(gl_ubo_name: u32, draw: impl FnOnce()) -> Result<(), InAppError> {
    // Zero-load connect: safe to leave enabled in production builds.
    let Ok(rd) = RenderDocInApp::connect_injected() else {
        draw();
        return Ok(());
    };

    if rd.supports_annotations() {
        let ubo = GlResourceReference::new(0x82E0, gl_ubo_name); // GL_BUFFER
        rd.set_object_annotation(None, ubo, "engine.resource.role", "color_params")?;
    }

    let guard = rd.start_frame_capture_guard(None, None)?;
    let _ = rd.set_capture_title("Main Frame");
    draw();
    guard.finish()?;
    Ok(())
}
```

Full API documentation is available on [docs.rs/renderdog](https://docs.rs/renderdog), in [crates/renderdog/README.md](crates/renderdog/README.md), and in `crates/renderdog/examples/`.

---

## Quick Start: Persistent-Session CLI (`renderdog`)

```bash
# 1) Open a capture once into a hot background replay daemon (becomes active session)
renderdog open captures/frame.rdc
# Or launch an executable, trigger a capture via TargetControl, and open immediately:
renderdog capture path/to/app.exe --open -- --scene demo

# 2) Inspect passes, draw calls, and RenderDoc 1.7 annotations
renderdog passes
renderdog actions --only-draws --marker MainPass
renderdog actions --only-draws --annotation engine.entity_id=42
renderdog resources --annotation engine.resource.role=color_params
renderdog annotations

# 3) Root-cause a pixel, pipeline state, bindless descriptors, shader, or buffer
renderdog pixel-history 960 540 --eid 142
renderdog pick 960 540 --eid 142
renderdog state --eid 142 --json
renderdog bindings --eid 142 --include-unused
renderdog shaders --eid 142 --stage pixel --disassemble
renderdog buffer ColorParamsUBO --eid 142 --format f32 --length 16
renderdog buffer IndirectArgs --eid 142 --format draw-indexed-indirect

# 4) Export PNGs, assert in CI, and diff two frames with a visual heatmap
renderdog save-rt --eid 142 -o out/rt0.png
renderdog save-tex ColorTex --eid 142 -o out/color.png
renderdog assert pixel 960 540 --eid 142 --expect 0.25,0.75,0.5,1.0 --tolerance 0.02
renderdog assert count --only-draws --marker MainPass --eq 12
renderdog diff before.rdc after.rdc --save-diff out/diff_heatmap.png

# 5) Opt-in Python 3.8 eval escape hatch inside the live ReplayController
renderdog open captures/frame.rdc --allow-eval --reload
renderdog eval --eid 142 'result = {"api": str(controller.GetAPIProperties().pipelineType)}'

# 6) Inspect or shut down background daemons
renderdog sessions
renderdog close --all
```

### Command Reference

| Group | Commands |
| :--- | :--- |
| **Environment & Capture** | `doctor`, `capture`, `thumb`, `ui` |
| **Session Lifecycle** | `open`, `sessions`, `close` (`--all`), global `-c/--capture`, `--session`, `--reload`, `--allow-eval`, `--idle-timeout` |
| **Frame Inspection** | `info`, `passes`, `actions`, `state`, `bindings`, `shaders`, `pixel-history`, `pick`, `buffer`, `textures`, `resources`, `annotations`, `save-rt`, `save-tex`, `counters` |
| **CI & Escape Hatch** | `assert pixel`, `assert count`, `diff` (`--save-diff`, `--tolerance`, `--pixel-only`), `eval` (opt-in) |

**Conventions**: Compact TSV/text on `stdout` by default; pass `--json` on any command for structured JSON. Diagnostics always write to `stderr`. Exit codes follow Unix/diff conventions: `0` = ok/pass/match, `1` = assertion/diff mismatch, `2` = error.

### Using with AI Coding Agents

Point your agent (Claude Code, Codex, Antigravity) to [skills/renderdog/SKILL.md](skills/renderdog/SKILL.md) (also bundled in every release archive). Agents invoke `renderdog` directly via the terminal on demand — zero always-on MCP context bloat, full pipe composability, and direct PNG inspection.

---

## Migrating from `0.3.x`

| `0.3.x` | `0.4.0` Replacement |
| :--- | :--- |
| `RenderDocInApp::new()` | `RenderDocInApp::connect_injected()` (zero-load) or explicit `load()` / `load_default()` / `connect_or_load_default()` |
| `renderdog-winit` | `renderdog = { version = "0.4", features = ["raw-window-handle"] }` |
| `renderdog-automation` + `renderdog-mcp` | `renderdog-cli` (`renderdog` binary) + [skills/renderdog/SKILL.md](skills/renderdog/SKILL.md) |
| `renderdog-replay` (C++/cxx ABI shim) | Removed; replaced by stock `qrenderdoc --python` persistent replay daemon in `renderdog-cli` |
| `third-party/renderdoc` Git submodule | Removed; single vendored MIT `crates/renderdog-sys/vendor/renderdoc_app.h` |

See [CHANGELOG.md](CHANGELOG.md) for complete release notes and [docs/guides/gpu-markers.md](docs/guides/gpu-markers.md) / [docs/playbooks/fret-clip-mask.md](docs/playbooks/fret-clip-mask.md) for debugging workflows.

## License

Dual-licensed under `MIT OR Apache-2.0`. See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE).
