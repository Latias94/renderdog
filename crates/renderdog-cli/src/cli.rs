#[cfg(test)]
mod tests;
use crate::{
    Result,
    daemon::validate_key,
    protocol::{DEFAULT_IDLE_TIMEOUT_SECS, methods},
};
use clap::{Args, Parser, Subcommand};
use serde::Serialize;
use serde_json::{Value, json};
use std::{ffi::OsString, io::Read, path::PathBuf};

#[derive(Parser)]
#[command(
    name = "renderdog",
    version,
    about = "Capture and inspect RenderDoc frames with persistent replay sessions"
)]
pub struct Cli {
    #[command(flatten)]
    pub options: Options,
    #[command(subcommand)]
    pub command: Command,
}
#[derive(Args)]
pub struct Options {
    /// Print structured JSON.
    #[arg(long, global = true)]
    pub json: bool,
    /// Open or reuse a capture for this command.
    #[arg(short = 'c', long, global = true)]
    pub capture: Option<PathBuf>,
    /// Use a named session instead of the capture path hash.
    #[arg(long,global=true,value_parser=validate_key)]
    pub session: Option<String>,
    /// Private worker and session directory.
    #[arg(long, global = true)]
    pub state_dir: Option<PathBuf>,
    /// Daemon idle timeout in seconds.
    #[arg(long,global=true,default_value_t=DEFAULT_IDLE_TIMEOUT_SECS)]
    pub idle_timeout: u64,
    /// Replay RPC timeout in seconds.
    #[arg(long,global=true,default_value_t=120,value_parser=clap::value_parser!(u64).range(1..))]
    pub rpc_timeout: u64,
    /// Maximum worker startup time in seconds.
    #[arg(long,global=true,default_value_t=30,value_parser=clap::value_parser!(u64).range(1..))]
    pub startup_timeout: u64,
    /// Permit Python execution in a newly launched worker.
    #[arg(long, global = true)]
    pub allow_eval: bool,
    /// Restart the selected session from disk.
    #[arg(long, global = true)]
    pub reload: bool,
    /// Reject captures changed on disk.
    #[arg(long, global = true)]
    pub strict: bool,
    /// Suppress nonessential diagnostics.
    #[arg(long, global = true)]
    pub quiet: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Check RenderDoc, Vulkan layers and environment.
    Doctor,
    /// Launch an executable and trigger a frame capture.
    Capture(Capture),
    /// Open a capture and make it active.
    Open { rdc: PathBuf },
    /// List live and stale sessions.
    Sessions,
    /// Shut down the active or named session.
    Close {
        #[arg(long)]
        all: bool,
    },
    /// Extract the embedded thumbnail.
    Thumb {
        rdc: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
    },
    /// Open a capture in the RenderDoc GUI.
    Ui { rdc: PathBuf },
    #[command(flatten)]
    Replay(Replay),
    /// Check a pixel or action count (exit 1 on mismatch).
    #[command(subcommand)]
    Assert(Assertion),
    /// Compare render targets and frame structure (exit 1 on mismatch).
    Diff(Diff),
}
#[derive(Args)]
pub struct Capture {
    pub exe: PathBuf,
    #[arg(short = 'd', long, alias = "working-dir")]
    pub workdir: Option<PathBuf>,
    #[arg(long, alias = "capture-file")]
    pub template: Option<PathBuf>,
    #[arg(long)]
    pub open: bool,
    #[arg(long, default_value_t = 30)]
    pub timeout: u32,
    #[arg(last = true)]
    pub args: Vec<OsString>,
}
#[derive(Args, Serialize)]
pub struct Event {
    #[arg(long)]
    #[serde(rename = "event_id")]
    pub eid: Option<u32>,
}
#[derive(Args, Serialize)]
pub struct PixelArgs {
    pub x: u32,
    pub y: u32,
    #[command(flatten)]
    #[serde(flatten)]
    pub event: Event,
    #[arg(long, conflicts_with = "tex")]
    #[serde(rename = "rt_index")]
    pub rt: Option<u32>,
    #[arg(long)]
    #[serde(rename = "texture")]
    pub tex: Option<String>,
    #[arg(long)]
    pub mip: Option<u32>,
    #[arg(long)]
    pub slice: Option<u32>,
    #[arg(long)]
    pub sample: Option<u32>,
}
#[derive(Args, Serialize)]
pub struct Filter {
    #[arg(long)]
    pub only_draws: bool,
    #[arg(long)]
    pub marker: Option<String>,
    #[arg(long)]
    pub name: Option<String>,
    #[arg(long)]
    pub annotation: Option<String>,
}
#[derive(Subcommand)]
pub enum Replay {
    /// Summarize capture metadata and counts.
    Info,
    /// List render passes.
    Passes,
    /// List matching frame actions.
    Actions {
        #[command(flatten)]
        filter: Filter,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// Inspect pipeline state at an event.
    State {
        #[command(flatten)]
        event: Event,
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        viewport_index: Option<u32>,
    },
    /// List pipeline resource bindings.
    Bindings {
        /// Include bindings unused by the current shader.
        #[arg(long)]
        include_unused: bool,
        #[command(flatten)]
        event: Event,
        #[arg(long)]
        stage: Option<String>,
    },
    /// Inspect bound shaders.
    Shaders {
        #[arg(long)]
        target: Option<String>,
        #[command(flatten)]
        event: Event,
        #[arg(long)]
        stage: Option<String>,
        #[arg(long)]
        disassemble: bool,
    },
    /// Replay modifications to a pixel.
    PixelHistory(PixelArgs),
    /// Read a single pixel.
    Pick(PixelArgs),
    /// Read bytes from a buffer resource.
    Buffer {
        resource: String,
        /// hex, u32, i32, f32, f16 or an indirect command format.
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        max_bytes: Option<u64>,
        #[arg(long, default_value_t = 0)]
        offset: u64,
        #[arg(long, alias = "size")]
        length: Option<u64>,
        #[command(flatten)]
        event: Event,
    },
    /// List textures.
    Textures {
        #[arg(long)]
        name: Option<String>,
    },
    /// List resources.
    Resources {
        #[arg(long)]
        annotation: Option<String>,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        kind: Option<String>,
    },
    /// List action annotations.
    Annotations {
        #[arg(long)]
        key: Option<String>,
    },
    /// Export a render target.
    SaveRt {
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        mip: Option<u32>,
        #[arg(long)]
        slice: Option<u32>,
        #[arg(long)]
        sample: Option<u32>,
        #[arg(short, long)]
        output: PathBuf,
        #[command(flatten)]
        event: Event,
        #[arg(long, default_value_t = 0)]
        rt: u32,
    },
    /// Export a texture resource.
    SaveTex {
        #[arg(long)]
        format: Option<String>,
        #[arg(long)]
        sample: Option<u32>,
        resource: String,
        #[arg(short, long)]
        output: PathBuf,
        #[command(flatten)]
        event: Event,
        #[arg(long)]
        mip: Option<u32>,
        #[arg(long)]
        slice: Option<u32>,
    },
    /// Read GPU counters.
    Counters {
        #[arg(long, value_delimiter = ',')]
        counters: Vec<String>,
    },
    /// Run trusted Python code (use - to read stdin).
    Eval {
        #[command(flatten)]
        event: Event,
        #[arg(required_unless_present = "file", conflicts_with = "file")]
        code: Option<String>,
        #[arg(short, long)]
        file: Option<PathBuf>,
    },
}

pub fn params(value: impl Serialize) -> Value {
    let mut v = json!(value);
    if let Some(o) = v.as_object_mut() {
        o.retain(|_, v| !v.is_null());
    }
    v
}
pub fn rt_params(path: &std::path::Path, eid: Option<u32>, rt: u32) -> Result<Value> {
    Ok(params(
        json!({"path":std::path::absolute(path)?,"event_id":eid,"rt_index":rt}),
    ))
}
impl Replay {
    pub fn request(&self) -> Result<(&'static str, Value)> {
        use Replay::*;
        let (method, args) = match self {
            Info => (methods::INFO, json!({})),
            Passes => (methods::PASSES, json!({})),
            Actions { filter, limit } => {
                let mut v = json!(filter);
                v["limit"] = json!(limit);
                (methods::ACTIONS, v)
            }
            State {
                event,
                stage,
                viewport_index,
            } => (
                methods::STATE,
                json!({"event_id":event.eid,"stage":stage,"viewport_index":viewport_index}),
            ),
            Bindings {
                event,
                stage,
                include_unused,
            } => (
                methods::BINDINGS,
                json!({"event_id":event.eid,"stage":stage,"only_used":!include_unused}),
            ),
            Shaders {
                target,
                event,
                stage,
                disassemble,
            } => (
                methods::SHADERS,
                json!({"event_id":event.eid,"stage":stage,"disassemble":disassemble,"target":target}),
            ),
            PixelHistory(p) => (methods::PIXEL_HISTORY, json!(p)),
            Pick(p) => (methods::PICK, json!(p)),
            Buffer {
                format,
                max_bytes,
                resource,
                offset,
                length,
                event,
            } => (
                methods::BUFFER,
                json!({"resource":resource,"event_id":event.eid,"offset":offset,"length":length,"format":format,"max_bytes":max_bytes}),
            ),
            Textures { name } => (methods::TEXTURES, json!({"name":name})),
            Resources {
                name,
                kind,
                annotation,
            } => (
                methods::RESOURCES,
                json!({"name":name,"kind":kind,"annotation":annotation}),
            ),
            Annotations { key } => (methods::ANNOTATIONS, json!({"key":key})),
            SaveRt {
                output,
                event,
                rt,
                format,
                mip,
                slice,
                sample,
            } => {
                let mut args = rt_params(output, event.eid, *rt)?;
                args["format"] = json!(format);
                args["mip"] = json!(mip);
                args["slice"] = json!(slice);
                args["sample"] = json!(sample);
                (methods::SAVE_RT, args)
            }
            SaveTex {
                format,
                sample,
                resource,
                output,
                event,
                mip,
                slice,
            } => (
                methods::SAVE_TEX,
                json!({"resource":resource,"path":std::path::absolute(output)?,"event_id":event.eid,"mip":mip,"slice":slice,"format":format,"sample":sample}),
            ),
            Counters { counters } => (methods::COUNTERS, json!({"counters":counters})),
            Eval { code, file, event } => {
                let code = match (file, code.as_deref()) {
                    (Some(path), _) => std::fs::read_to_string(path)?,
                    (_, Some("-")) => {
                        let mut s = String::new();
                        std::io::stdin().read_to_string(&mut s)?;
                        s
                    }
                    (_, Some(s)) => s.to_owned(),
                    _ => return Err("missing code".into()),
                };
                (methods::EVAL, json!({"code":code,"event_id":event.eid}))
            }
        };
        Ok((method, params(args)))
    }
}
fn tolerance(s: &str) -> std::result::Result<f64, String> {
    s.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.)
        .ok_or_else(|| "expected a finite nonnegative tolerance".into())
}
fn rgba(s: &str) -> std::result::Result<[f64; 4], String> {
    if s.split(',').count() != 4 {
        return Err("expected r,g,b,a".into());
    }
    s.split(',')
        .filter_map(|x| x.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| "expected r,g,b,a".into())
}
#[derive(Subcommand)]
pub enum Assertion {
    /// Compare RGBA values with an absolute per-channel tolerance.
    Pixel {
        #[command(flatten)]
        pixel: PixelArgs,
        #[arg(long,value_parser=rgba)]
        expect: [f64; 4],
        #[arg(long,default_value="0",value_parser=tolerance)]
        tolerance: f64,
    },
    /// Check the number of actions matching all filters.
    Count {
        #[command(flatten)]
        filter: Filter,
        #[command(flatten)]
        bounds: Bounds,
    },
}
#[derive(Args)]
#[group(required = true, multiple = false)]
pub struct Bounds {
    #[arg(long)]
    pub eq: Option<u64>,
    #[arg(long)]
    pub min: Option<u64>,
    #[arg(long)]
    pub max: Option<u64>,
}
#[derive(Args)]
pub struct Diff {
    pub rdc_a: PathBuf,
    pub rdc_b: PathBuf,
    #[arg(long, default_value_t = 0)]
    pub rt: u32,
    #[arg(long)]
    pub eid_a: Option<u32>,
    #[arg(long)]
    pub eid_b: Option<u32>,
    /// Maximum normalized channel delta to ignore (0 to 1).
    #[arg(long,default_value="0",value_parser=tolerance)]
    pub tolerance: f64,
    #[arg(long)]
    pub save_diff: Option<PathBuf>,
    /// Process captures sequentially (default).
    #[arg(long)]
    pub serial: bool,
    /// Ignore structural differences in the exit status.
    #[arg(long)]
    pub pixel_only: bool,
}
