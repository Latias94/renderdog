<p align="center">
  <img src="https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg" width="96" height="96" alt="renderdog icon" />
</p>

# renderdog-cli

Zero-compile, persistent-session RenderDoc CLI (`renderdog`) for AI agents, graphics engineers, and CI pipelines on Windows and Linux.

## Install

```bash
cargo install renderdog-cli
```

Requires a standard RenderDoc installation (`qrenderdoc` + `renderdoccmd`), auto-detected from `RENDERDOG_RENDERDOC_DIR`, Scoop, Program Files, or `PATH`. No C++ compiler or standalone `renderdoc.pyd` build is required.

## Core Commands

- **Environment & Sessions**: `doctor`, `capture`, `open`, `sessions`, `close`, `thumb`, `ui`
- **Frame Inspection**: `info`, `passes`, `actions`, `state`, `bindings`, `shaders`, `pixel-history`, `pick`, `buffer`, `textures`, `resources`, `annotations`, `save-rt`, `save-tex`, `counters`
- **Verification & Escape Hatch**: `assert pixel`, `assert count`, `diff` (pure-Rust PNG pixel metrics + heatmap), `eval` (opt-in via `--allow-eval`)

Use `--json` on any command for structured JSON output. Exit codes: `0` pass/ok, `1` assertion/diff mismatch, `2` error.

See the [workspace README](https://github.com/Latias94/renderdog) and [Agent Skill](https://github.com/Latias94/renderdog/blob/main/skills/renderdog/SKILL.md) for full workflows.
