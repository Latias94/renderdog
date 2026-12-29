# renderdog-sys

Low-level FFI bindings for RenderDoc's in-application API (`renderdoc_app.h`, API 1.0–1.7).

This crate ships:
- pregenerated Rust bindings (`src/bindings_pregenerated.rs`) so downstream crates and `docs.rs` never require `libclang`, and
- a single vendored MIT-licensed `vendor/renderdoc_app.h` (see `vendor/SOURCE.md` for upstream tag/commit/SHA-256).

## Regenerating bindings (maintainers)

```bash
python3 scripts/regen_bindings.py
# or verify without writing:
python3 scripts/regen_bindings.py --check
```

You can also override the header path via `RENDERDOG_SYS_HEADER=/path/to/renderdoc_app.h`.
