# RenderDog Agent Guide (`AGENTS.md`)

Workspace map and non-negotiable engineering invariants for `renderdog` v0.4+.

## 1. Repository Map

| Path | Responsibility |
| :--- | :--- |
| `crates/renderdog-sys/` | Pregenerated FFI bindings for `renderdoc_app.h` (API 1.0–1.7) + single vendored MIT `vendor/renderdoc_app.h` (no Git submodule). |
| `crates/renderdog/` | Safe Rust in-app capture & 1.7 annotation SDK (`connect_injected`, `FrameCaptureGuard`, optional `raw-window-handle` feature). Must remain ultra-lightweight (never depend on `clap`/`serde`/`tokio`/`winit`). |
| `crates/renderdog-cli/` | Synchronous Rust CLI binary (`renderdog`) + embedded Python 3.8 persistent replay daemon (`python/`). |
| `crates/renderdog-cli/python/` | `renderdog_daemon.py` (IPC/auth/locks), `renderdog_handlers.py` (18 v1.47 RPC handlers), `trigger_capture.py` (TargetControl), `test_daemon.py`. |
| `skills/renderdog/SKILL.md` | Agent Skill for driving `renderdog` CLI with zero idle context overhead. |
| `scripts/regen_bindings.py` | Regenerates/checks `crates/renderdog-sys/src/bindings_pregenerated.rs` from `vendor/renderdoc_app.h`. |

## 2. Hard Invariants

1. **FFI memory safety (`crates/renderdog`)**:
   - Never materialize `&sys::RENDERDOC_API_1_7_0` from the `RENDERDOC_GetAPI` pointer (older runtimes return shorter prefix structs). Keep `NonNull<c_void>` and read individual fields via `ptr::addr_of!` only after verifying `requested_version >= min_version`.
   - RenderDoc 1.7 `SetObjectAnnotation` / `SetCommandAnnotation` require `valueVectorWidth = 0` for `Empty`, `String`, and `ApiObject`; `1` for scalars; `1..=4` for vectors.
   - `connect_injected()` must never load an unloaded RenderDoc module (`GetModuleHandleExW` on Windows with refcount paired with `FreeLibrary`; `RTLD_NOLOAD` on Linux; zero-dep `Err(NotAvailable)` on macOS/other targets).
   - `raw-window-handle` conversions must never coerce unsupported handles (e.g. Wayland) to `NULL` wildcard.
2. **Daemon ownership & Windows detachment (`crates/renderdog-cli`)**:
   - Separate `startup.lock` (CLI launch serialization) from lifetime-held `owner.lock` (daemon exclusively owns replay). If `owner.lock` is held and `ping` times out, return `BusyOrUnresponsive`; never spawn a duplicate daemon.
   - Use unique `launch_id` / `instance_id` per launch; unpublish `session.json` only when `instance_id` matches.
   - On Windows, spawn detached `qrenderdoc.exe` via `CreateProcessW` with `bInheritHandles = FALSE` (`DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP`) so parent stdout/stderr pipes never leak and hang callers.
   - `eval` is opt-in (`--allow-eval`) and bound to the session; non-elevated clients must refuse elevated daemons.
3. **Embedded Python 3.8 strictness (`crates/renderdog-cli/python/`)**:
   - Stock Windows RenderDoc embeds Python 3.8 (stdlib only). All `.py` files must pass `ast.parse(..., feature_version=(3, 8))` and run with zero third-party packages.
   - Keep all RenderDoc `rd.*` / `ReplayController` calls strictly on the daemon's main thread; perform socket I/O and auth checks on bounded worker threads with per-connection deadlines and anti-HTTP first-byte `{` rejection.
   - Always validate buffer bounds and apply `max_bytes` cap *before* calling `controller.GetBufferData`.

## 3. Verification Gates

```powershell
# Python 3.8 AST + unit/TCP tests
$env:PYTHONDONTWRITEBYTECODE = '1'
python -m unittest discover -s crates/renderdog-cli/python -v

# Rust formatting, lints, unit tests, doctests
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace --all-features
cargo test --workspace --doc --all-features
```
