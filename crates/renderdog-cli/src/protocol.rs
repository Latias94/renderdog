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

/// Process exit code for success / assertion pass / identical frames.
pub const EXIT_OK: i32 = 0;
/// Process exit code for assertion mismatch or detected frame diff.
pub const EXIT_ASSERT_OR_DIFF_FAILED: i32 = 1;
/// Process exit code for runtime, IPC, RenderDoc, or CLI usage errors.
pub const EXIT_ERROR: i32 = 2;

/// Bootstrap config written exclusively per launch (`bootstrap-<launch_id>.json`).
///
/// The daemon reads and unlinks this file immediately on startup so secrets never
/// travel via command-line arguments or `/proc/<pid>/environ`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DaemonBootstrap {
    /// Expected NDJSON wire protocol version (must match [`PROTOCOL_VERSION`]).
    pub protocol_version: u32,
    /// Unique random identifier for this single spawn attempt.
    pub launch_id: String,
    /// Unique random identifier for the daemon instance published into `session.json`.
    pub instance_id: String,
    /// Per-session 256-bit hex authentication bearer token.
    pub token: String,
    /// Canonical filesystem path to the `.rdc` capture to open.
    pub capture_path: String,
    /// Capture file modification time in nanoseconds since the Unix epoch.
    pub capture_mtime_ns: u128,
    /// Capture file size in bytes when launched.
    pub capture_size: u64,
    /// Target path for the atomically published `session.json` metadata file.
    pub session_file: String,
    /// Target path for the startup failure record (`ready-<launch_id>.err.json`).
    pub ready_error_file: String,
    /// Path to the OS exclusive lock file held for the daemon's entire replay lifetime.
    pub owner_lock_file: String,
    /// Path to the daemon's append-only diagnostic log file.
    pub log_file: String,
    /// Idle duration in seconds after which the daemon cleanly shuts down.
    pub idle_timeout_s: u64,
    /// Whether the `eval` RPC is explicitly enabled for this session.
    pub allow_eval: bool,
    /// Whether the launcher process was running with elevated OS privileges.
    pub is_elevated: bool,
}

/// Published atomically by the daemon to `session.json` once `owner.lock` is held,
/// `OpenCapture` succeeds, and the loopback TCP socket is listening.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionRecord {
    /// Wire protocol version spoken by this daemon.
    pub protocol_version: u32,
    /// Launch identifier matching the originating [`DaemonBootstrap::launch_id`].
    pub launch_id: String,
    /// Unique instance identifier verified on every RPC and cleanup step.
    pub instance_id: String,
    /// Operating-system process ID of the `qrenderdoc` worker.
    pub pid: u32,
    /// Loopback TCP port (`127.0.0.1:<port>`) accepting authenticated NDJSON-RPC.
    pub port: u16,
    /// Per-session 256-bit hex authentication bearer token.
    pub token: String,
    /// Canonical path to the opened `.rdc` capture.
    pub capture_path: String,
    /// Modification timestamp of the capture when opened (nanoseconds since Unix epoch).
    pub capture_mtime_ns: u128,
    /// Byte length of the capture file when opened.
    pub capture_size: u64,
    /// RenderDoc runtime version string reported by `rd.GetVersionString()`.
    pub rd_version: String,
    /// Graphics API reported by `controller.GetAPIProperties().pipelineType`.
    pub api_type: String,
    /// Whether `eval` is permitted for this session.
    pub allow_eval: bool,
    /// Whether this daemon runs with elevated privileges.
    pub is_elevated: bool,
    /// Unix timestamp in seconds when the session became ready.
    pub started_at_unix: u64,
    /// Published lifecycle state of the session.
    pub state: SessionState,
}

/// Lifecycle state recorded in [`SessionRecord`].
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// Replay controller is initialized and accepting RPC requests.
    Ready,
    /// Startup or replay failed and the session is not queryable.
    Failed,
}

/// Written by the daemon to `ready-<launch_id>.err.json` when startup fails before
/// publishing `session.json`, allowing the CLI to fail fast with the real error.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LaunchFailureRecord {
    /// Launch identifier of the failed startup attempt.
    pub launch_id: String,
    /// Instance identifier of the failed startup attempt.
    pub instance_id: String,
    /// Redacted top-level error message.
    pub error: String,
    /// Redacted Python traceback captured during startup failure.
    #[serde(default)]
    pub traceback: String,
}

/// Pointer stored in `<state_dir>/active.json` recording the default active session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ActiveSessionPointer {
    /// Session directory key (hashed capture path or validated custom session name).
    pub session_key: String,
    /// Explicit user-chosen session name when `--session` was used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_name: Option<String>,
    /// Canonical path to the active `.rdc` capture.
    pub capture_path: String,
    /// Instance ID of the daemon that was active when this pointer was written.
    pub instance_id: String,
}

/// Single NDJSON-RPC request line sent from CLI to daemon.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcRequest {
    /// Unsigned request correlation ID echoed back in [`RpcResponse::id`].
    pub id: u64,
    /// Session bearer token validated in constant time by the daemon.
    pub token: String,
    /// Optional expected daemon instance ID to prevent cross-generation mismatch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// RPC method name from [`methods`].
    pub method: String,
    /// JSON object carrying method-specific arguments.
    #[serde(default)]
    pub params: Value,
}

/// Single NDJSON-RPC response line returned from daemon to CLI.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RpcResponse {
    /// Request correlation ID matching [`RpcRequest::id`].
    pub id: u64,
    /// `true` if the RPC succeeded; `false` if [`Self::error`] / [`Self::error_code`] is populated.
    pub ok: bool,
    /// Structured JSON payload returned on success.
    #[serde(default)]
    pub result: Option<Value>,
    /// Human-readable error message when `ok == false`.
    #[serde(default)]
    pub error: Option<String>,
    /// Stable machine-readable error code from [`error_codes`] when `ok == false`.
    #[serde(default)]
    pub error_code: Option<String>,
}

/// Canonical RPC method names implemented by `python/renderdog_daemon.py`.
pub mod methods {
    /// Health check returning daemon uptime, elevation, and instance metadata.
    pub const PING: &str = "ping";
    /// Gracefully stops the replay daemon and unpublishes its own `session.json`.
    pub const SHUTDOWN: &str = "shutdown";
    /// Returns capture metadata and action/draw/dispatch/resource counts.
    pub const INFO: &str = "info";
    /// Groups draw calls into render passes by markers, attachments, and pass boundaries.
    pub const PASSES: &str = "passes";
    /// Lists and filters frame actions by draw flags, marker/name substring, or 1.7 annotations.
    pub const ACTIONS: &str = "actions";
    /// Inspects pipeline state, viewports, scissors, blends, shaders, and decoded CBuffer values.
    pub const STATE: &str = "state";
    /// Inspects stage bindings and bindless `GetAllUsedDescriptors` at an event.
    pub const BINDINGS: &str = "bindings";
    /// Inspects bound shader metadata, messages, and optional `DisassembleShader` output.
    pub const SHADERS: &str = "shaders";
    /// Replays `PixelHistory` for a pixel on a render target or explicit texture.
    pub const PIXEL_HISTORY: &str = "pixel_history";
    /// Samples a single pixel via `PickPixel` (float/signed/unsigned channels).
    pub const PICK: &str = "pick";
    /// Reads and decodes a bounded slice of GPU buffer memory via `GetBufferData`.
    pub const BUFFER: &str = "buffer";
    /// Lists texture resources in the capture.
    pub const TEXTURES: &str = "textures";
    /// Lists all resources with kind and RenderDoc 1.7 object annotations.
    pub const RESOURCES: &str = "resources";
    /// Lists RenderDoc 1.7 command and object annotations across the capture.
    pub const ANNOTATIONS: &str = "annotations";
    /// Exports a bound render target to PNG/EXR/DDS/HDR via `SaveTexture`.
    pub const SAVE_RT: &str = "save_rt";
    /// Exports an explicit texture resource to PNG/EXR/DDS/HDR via `SaveTexture`.
    pub const SAVE_TEX: &str = "save_tex";
    /// Enumerates and fetches GPU performance counters.
    pub const COUNTERS: &str = "counters";
    /// Executes opt-in Python 3.8 probe code against the live `ReplayController`.
    pub const EVAL: &str = "eval";
}

/// Standard RPC error codes returned by the daemon.
pub mod error_codes {
    /// Missing or invalid bearer authentication token.
    pub const UNAUTHORIZED: &str = "unauthorized";
    /// Request targeted a stale or different daemon `instance_id`.
    pub const INSTANCE_MISMATCH: &str = "instance_mismatch";
    /// `eval` was invoked on a session started without `--allow-eval`.
    pub const EVAL_DISABLED: &str = "eval_disabled";
    /// Malformed JSON, oversized frame, or invalid request envelope.
    pub const INVALID_REQUEST: &str = "invalid_request";
    /// Invalid or out-of-range method parameter.
    pub const INVALID_PARAMS: &str = "invalid_params";
    /// Requested resource ID or name was not found in the capture.
    pub const NOT_FOUND: &str = "not_found";
    /// Requested RPC method or GPU capability is unsupported.
    pub const UNSUPPORTED: &str = "unsupported";
    /// RenderDoc replay or `eval` raised a runtime error.
    pub const REPLAY_ERROR: &str = "replay_error";
    /// Daemon replay queue is full, shutting down, or request timed out.
    pub const BUSY: &str = "busy";
    /// Unexpected internal daemon failure.
    pub const INTERNAL: &str = "internal";
}
