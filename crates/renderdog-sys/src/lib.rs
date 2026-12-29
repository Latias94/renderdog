//! Low-level FFI bindings for RenderDoc's in-application API (`renderdoc_app.h`, API 1.0–1.7).
//!
//! This crate ships pregenerated bindings and a single vendored MIT-licensed `renderdoc_app.h`
//! so downstream builds and `docs.rs` never require `libclang` or a Git submodule.
//!
//! Maintainers can regenerate bindings from the vendored header (or `RENDERDOG_SYS_HEADER`):
//!
//! - `RENDERDOG_SYS_REGEN_BINDINGS=1 cargo build -p renderdog-sys --features bindgen`
//! - or `python scripts/regen_bindings.py` from the workspace root
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg",
    html_favicon_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg"
)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
#![allow(missing_docs)]
#![allow(clippy::all)]

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
