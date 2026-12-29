use crate::{
    Result,
    cli::Capture,
    daemon::{Manager, canonical},
    embed::{self, Scratch},
    toolchain::{Tools, spawn_detached},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    fs,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

pub fn thumb(rdc: &Path, output: &Path) -> Result<Value> {
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let out = Command::new(Tools::find()?.cmd)
        .args(["thumb", "-o"])
        .arg(output)
        .arg(rdc)
        .output()?;
    if !out.status.success() {
        return Err(format!(
            "thumb failed ({}): {}{}",
            out.status,
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
        .into());
    }
    Ok(json!({"path":output}))
}
pub fn ui(rdc: &Path) -> Result<Value> {
    let path = canonical(rdc)?;
    let child = spawn_detached(&Tools::find()?.gui, &[OsString::from(&path)], &[])?;
    Ok(json!({"capture_path":path,"pid":child.id()}))
}
fn target_ident(code: Option<i32>, text: &str) -> Result<u32> {
    // POSIX exit status only carries eight bits. Prefer the printed identifier.
    for line in text.lines().rev() {
        let line = line.to_ascii_lowercase();
        for marker in [
            "target control",
            "target ident",
            "ident:",
            "ident ",
            "connected on port",
            "launched as id",
            "launched with id",
        ] {
            if let Some((_, tail)) = line.split_once(marker)
                && let Some(id) = tail
                    .split(|c: char| !c.is_ascii_digit())
                    .find_map(|s| s.parse::<u32>().ok().filter(|v| *v > 1))
            {
                return Ok(id);
            }
        }
    }
    code.filter(|c| *c > 1).map(|c| c as u32).ok_or_else(|| {
        format!("renderdoccmd capture did not return a target identifier ({code:?}): {text}").into()
    })
}
pub fn run(manager: &Manager<'_>, args: &Capture) -> Result<Value> {
    let tools = Tools::find()?;
    let worker = embed::materialize(&manager.root)?.join("trigger_capture.py");
    let tmp = Scratch::new(&manager.root)?;
    let req = tmp.0.join("request.json");
    let resp = tmp.0.join("response.json");
    let mut cmd = Command::new(&tools.cmd);
    cmd.arg("capture");
    if let Some(dir) = &args.workdir {
        cmd.arg("-d").arg(dir);
    }
    if let Some(template) = &args.template {
        cmd.arg("-c").arg(template);
    }
    // An injected target may inherit the handles. A file avoids waiting for its EOF.
    let log = tmp.0.join("launch.log");
    let file = embed::private_file(&log, true)?;
    let status = cmd
        .arg(&args.exe)
        .args(&args.args)
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file)
        .status()?;
    drop(cmd);
    let target = target_ident(status.code(), &String::from_utf8_lossy(&fs::read(log)?))?;
    let request =
        json!({"target_ident":target,"host":"localhost","num_frames":1,"timeout_s":args.timeout});
    embed::write_new(&req, &serde_json::to_vec(&request)?)?;
    let mut child = tools
        .python(&worker)
        .env("RENDERDOG_CAPTURE_REQ", &req)
        .env("RENDERDOG_CAPTURE_RESP", &resp)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() > Duration::from_secs(u64::from(args.timeout) + 15) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("capture worker timed out".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let response: Value = serde_json::from_slice(
        &fs::read(resp).map_err(|e| format!("missing capture response ({status}): {e}"))?,
    )?;
    if response["ok"] == false || !response["error"].is_null() || !status.success() {
        return Err(format!("capture failed ({status}): {response}").into());
    }
    let result = response.get("result").unwrap_or(&response);
    let path = result["capture_path"]
        .as_str()
        .ok_or("worker returned no capture_path")?;
    if args.open {
        manager.open(Some(Path::new(path)), false, false)?;
    }
    Ok(
        json!({"target_ident":target,"capture_path":path,"frame_number":result["frame_number"],"api":result["api"]}),
    )
}
