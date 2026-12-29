---
name: renderdog
description: >-
  Capture, replay, inspect, diff, and assert RenderDoc (.rdc) GPU frames from the terminal via the
  zero-compile persistent-session `renderdog` CLI on Windows and Linux (DX12, Vulkan, D3D11, OpenGL).
  Use when diagnosing rendering bugs (black screen, wrong pixel color, culling/depth/stencil failure,
  shader/CBuffer mismatch, bindless descriptors, indirect draw args, RenderDoc 1.7 annotations) or
  running visual/frame regression diffs.
---

# RenderDog CLI (`renderdog`)

Persistent-session RenderDoc debugging for AI coding agents on Windows and Linux. Drives stock `qrenderdoc --python` (zero C++ build, no standalone `renderdoc.pyd` required) with a background replay owner per capture so follow-up queries reuse the hot GPU `ReplayController`.

> **Platform scope**: Windows and Linux (DX12 / Vulkan / D3D11 / OpenGL). Do not use RenderDoc for macOS Metal debugging (use Metal validation + Xcode `.gputrace`).

## 1. Golden Debugging Loop

```bash
# 1) Verify RenderDoc + Vulkan layer health (only when troubleshooting setup)
renderdog doctor

# 2) Open a capture once into a hot persistent session (becomes the active session)
renderdog open path/to/frame.rdc
# Or capture a live executable and open immediately:
renderdog capture path/to/app.exe --open -- --scene demo

# 3) Map passes, draw calls, or jump directly via RenderDoc 1.7 annotations
renderdog passes
renderdog actions --only-draws --marker MainPass
renderdog actions --only-draws --annotation engine.entity_id=42
renderdog resources --annotation engine.role=bindless_slots
renderdog annotations

# 4) Diagnose a broken pixel ("Why is pixel (x, y) black/wrong?")
renderdog pixel-history 960 540 --eid <eid>
renderdog pick 960 540 --eid <eid>

# 5) Inspect exact pipeline state, CBuffer values, descriptors, shaders & buffers
renderdog state --eid <eid> --json
renderdog bindings --eid <eid> --include-unused
renderdog shaders --eid <eid> --stage pixel --disassemble
renderdog buffer <res_id_or_name> --eid <eid> --format draw-indexed-indirect
renderdog buffer <res_id_or_name> --eid <eid> --format f32 --offset 0 --length 64

# 6) Export visual evidence (inspect exported PNGs with your image reader)
renderdog save-rt --eid <eid> -o out/rt0.png
renderdog save-tex <res_id_or_name> --eid <eid> -o out/tex.png

# 7) Verify a fix automatically (exit 0 = pass, 1 = mismatch, 2 = error)
renderdog open path/to/frame.rdc --reload
renderdog assert pixel 960 540 --eid <eid> --expect 0.25,0.75,0.5,1.0 --tolerance 0.02
renderdog assert count --only-draws --marker MainPass --eq 12
renderdog diff before.rdc after.rdc --save-diff out/diff_heatmap.png

# 8) Clean up background replay daemons when finished
renderdog close --all
```

## 2. Output, Session & Security Rules

- **Compact TSV by default, `--json` for structured parsing**: Every command accepts `--json` anywhere on the command line. Data goes to `stdout`; warnings and errors go to `stderr`.
- **Exit codes**: `0` = success / assertion pass / frames match; `1` = assertion fail / frames differ; `2` = runtime, IPC, or usage error.
- **Stale captures**: If your app overwrites the same `.rdc` path while a session is open, pass `--reload` (`renderdog open frame.rdc --reload` or `renderdog pick ... --reload`) to cleanly restart the worker against the new file.
- **Session management**:
  - Use `-c <file.rdc>` to target a capture without changing your workflow; use `--session <name>` to manage multiple named sessions.
  - Run `renderdog sessions` to see active/busy/stale daemons; run `renderdog close --all` when done to free GPU VRAM.
- **Controlled `eval` escape hatch**:
  - Arbitrary Python execution inside the live `ReplayController` is **disabled by default**.
  - Opt in explicitly per session when needed for custom engine layouts (e.g. unpacking custom bindless tables):
    ```bash
    renderdog open frame.rdc --allow-eval --reload
    renderdog eval --eid 142 'result = {"draws": len(controller.GetRootActions())}'
    renderdog eval --eid 142 -f probe.py
    ```
  - **Embedded Python constraint**: Stock Windows RenderDoc embeds **Python 3.8** (stdlib only — no PIL/numpy, no `X | Y` unions, no `match/case`).
  - Pre-bound variables inside `eval`: `rd`, `controller`, `cap`, `structured_file`, `pipe`, `sd_to_json`, `flatten_annotations`, `res_name`. Assign JSON-serializable output to `result` or `print(...)`.

## 3. Buffer Unpack Formats

`renderdog buffer <resource>` caps read length *before* calling `GetBufferData` (default `--max-bytes 65536`, hard cap `1048576`):
- `hex`, `u32`, `i32`, `f32`, `f16`
- `draw-indirect` (`vertex_count`, `instance_count`, `first_vertex`, `first_instance`)
- `draw-indexed-indirect` (`index_count`, `instance_count`, `first_index`, signed `vertex_offset`, `first_instance`)
- `dispatch-indirect` (`group_count_x`, `group_count_y`, `group_count_z`)

## 4. Pairing with the Rust `renderdog` SDK (1.7 Annotation Closed Loop)

When the target renderer is written in Rust, integrate the `renderdog` crate (`RenderDocInApp::connect_injected()`) and attach structured dot-path RenderDoc 1.7 annotations (`set_object_annotation`, `set_command_annotation`). Those exact key-value pairs are immediately searchable in `renderdog actions --annotation`, `renderdog resources --annotation`, and `renderdog annotations`.
