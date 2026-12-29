//! Wire protocol and session metadata contract shared between `renderdog-cli` (Rust)
//! and the embedded Python 3.8 replay daemon (`python/renderdog_daemon.py`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Wire protocol version between the Rust CLI and the embedded Python 3.8 daemon.
pub const PROTOCOL_VERSION: u32 = 1;

/// Maximum NDJSON request frame size (4 MiB).
pub const MAX_FRAME_BYTES: usize = 4 * 1024 * 1024;

/// Default daemon idle auto-shutdown timeout in seconds (15 minutes).
pub const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 900;

/// Standard CLI exit codes (Unix / diff(1) convention).
pub const EXIT_OK: i32 = 0;
pub const EXIT_ASSERT_OR_DIFF_FAILED: i32 = 1;
pub const EXIT_ERROR: i32 = 2;

/// Bootstrap config written exclusively per launch (`bootstrap-<launch_id>.json`).
/// The daemon reads and unlinks this file immediately on startup so secrets never
/// travel via command-line arguments or `/proc/<pid>/environ`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonBootstrap {
    pub protocol_version: u32,
    pub launch_id: String,
    pub instance_id: String,
    pub token: String,
    pub capture_path: String,
    pub capture_mtime_ns: u128,
    pub capture_size: u64,
    pub session_file: String,
    pub ready_error_file: String,
    pub owner_lock_file: String,
    pub log_file: String,
    pub idle_timeout_s: u64,
    pub allow_eval: bool,
    pub is_elevated: bool,
}

/// Published atomically by the daemon to `session.json` once `owner.lock` is held,
/// `OpenCapture` succeeds, and the loopback TCP socket is listening.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionRecord {
    pub protocol_version: u32,
    pub launch_id: String,
    pub instance_id: String,
    pub pid: u32,
    pub port: u16,
    pub token: String,
    pub capture_path: String,
    pub capture_mtime_ns: u128,
    pub capture_size: u64,
    pub rd_version: String,
    pub api_type: String,
    pub allow_eval: bool,
    pub is_elevated: bool,
    pub started_at_unix: u64,
    pub state: SessionState,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    Ready,
    Failed,
}

/// Written by the daemon to `ready-<launch_id>.err.json` when startup fails before
/// publishing `session.json`, allowing the CLI to fail fast with the real error.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LaunchFailureRecord {
    pub launch_id: String,
    pub instance_id: String,
    pub error: String,
    #[serde(default)]
    pub traceback: String,
}

/// Pointer stored in `<state_dir>/active.json` recording the default active session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveSessionPointer {
    pub session_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    pub capture_path: String,
    pub instance_id: String,
}

/// Single NDJSON-RPC request line sent from CLI to daemon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest {
    pub id: u64,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

/// Single NDJSON-RPC response line returned from daemon to CLI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse {
    pub id: u64,
    pub ok: bool,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_code: Option<String>,
}

/// Canonical RPC method names implemented by `python/renderdog_daemon.py`.
pub mod methods {
    pub const PING: &str = "ping";
    pub const SHUTDOWN: &str = "shutdown";
    pub const INFO: &str = "info";
    pub const PASSES: &str = "passes";
    pub const ACTIONS: &str = "actions";
    pub const STATE: &str = "state";
    pub const BINDINGS: &str = "bindings";
    pub const SHADERS: &str = "shaders";
    pub const PIXEL_HISTORY: &str = "pixel_history";
    pub const PICK: &str = "pick";
    pub const BUFFER: &str = "buffer";
    pub const TEXTURES: &str = "textures";
    pub const RESOURCES: &str = "resources";
    pub const ANNOTATIONS: &str = "annotations";
    pub const SAVE_RT: &str = "save_rt";
    pub const SAVE_TEX: &str = "save_tex";
    pub const COUNTERS: &str = "counters";
    pub const EVAL: &str = "eval";
}

/// Standard RPC error codes returned by the daemon.
pub mod error_codes {
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const INSTANCE_MISMATCH: &str = "instance_mismatch";
    pub const EVAL_DISABLED: &str = "eval_disabled";
    pub const INVALID_REQUEST: &str = "invalid_request";
    pub const INVALID_PARAMS: &str = "invalid_params";
    pub const NOT_FOUND: &str = "not_found";
    pub const UNSUPPORTED: &str = "unsupported";
    pub const REPLAY_ERROR: &str = "replay_error";
    pub const BUSY: &str = "busy";
    pub const INTERNAL: &str = "internal";
}
