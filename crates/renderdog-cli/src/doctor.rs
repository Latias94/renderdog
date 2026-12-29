use crate::{
    Result,
    toolchain::{Tools, env_path, is_process_elevated},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, path::PathBuf, process::Command};

const VARS: [&str; 7] = [
    "VK_INSTANCE_LAYERS",
    "VK_LAYER_PATH",
    "VK_LOADER_DEBUG",
    "ENABLE_VULKAN_RENDERDOC_CAPTURE",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "QT_QPA_PLATFORM",
];
type Environment = BTreeMap<&'static str, Option<String>>;
fn registered(output: &str) -> bool {
    let text = output.to_ascii_lowercase();
    ![
        "not registered",
        "not correctly",
        "needs attention",
        "not installed",
        "incorrectly",
        "not properly",
        "requires attention",
    ]
    .iter()
    .any(|s| text.contains(s))
        && [
            "correctly registered",
            "already registered",
            "is registered",
            "properly registered",
        ]
        .iter()
        .any(|s| text.contains(s))
}
fn warnings(layer: &str, elevated: bool, vars: &Environment) -> Vec<String> {
    let mut messages = vec![];
    if !registered(layer) {
        messages.push("Check 'renderdoccmd vulkanlayer --explain', then run 'renderdoccmd vulkanlayer --register --user' if needed".into());
    }
    if elevated {
        messages.push("Running elevated can prevent per-user Vulkan layer discovery. Run renderdog in a normal shell".into());
    }
    for key in &VARS[..4] {
        if vars
            .get(key)
            .and_then(Option::as_deref)
            .is_some_and(|v| !v.is_empty())
        {
            let fix = if cfg!(windows) {
                format!("Remove-Item Env:{key}")
            } else {
                format!("unset {key}")
            };
            messages.push(format!(
                "{key} overrides Vulkan loader behavior. To test without it run '{fix}'"
            ));
        }
    }
    #[cfg(target_os = "linux")]
    if VARS[4..]
        .iter()
        .all(|k| vars.get(k).is_none_or(Option::is_none))
    {
        messages.push("No display detected. Replay uses QT_QPA_PLATFORM=offscreen. Set DISPLAY or WAYLAND_DISPLAY for ui".into())
    }
    messages
}
fn manifests(tools: Option<&Tools>) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(t) = tools
        && let Some(dir) = t.cmd.parent()
    {
        dirs.extend([dir.to_path_buf(), dir.join("x86")]);
    }
    if let Some(paths) = env::var_os("VK_LAYER_PATH") {
        dirs.extend(env::split_paths(&paths));
    }
    #[cfg(unix)]
    {
        for base in ["/etc", "/usr/share", "/usr/local/share"] {
            dirs.push(PathBuf::from(base).join("vulkan/implicit_layer.d"));
        }
        for p in [
            env_path("XDG_DATA_HOME"),
            env_path("HOME").map(|p| p.join(".local/share")),
            env_path("HOME").map(|p| p.join(".config")),
        ]
        .into_iter()
        .flatten()
        {
            dirs.push(p.join("vulkan/implicit_layer.d"));
        }
    }
    #[cfg(windows)]
    if let Some(p) = env_path("VULKAN_SDK") {
        dirs.push(p.join("Bin"));
    }
    let mut files: Vec<_> = dirs
        .iter()
        .flat_map(|dir| {
            [
                dir.join("renderdoc_capture.json"),
                dir.join("renderdoc.json"),
            ]
        })
        .filter(|p| p.is_file())
        .collect();
    files.sort();
    files.dedup();
    files
}
pub fn run(quiet: bool) -> Result<Value> {
    let elevated = is_process_elevated()?;
    let vars = VARS
        .into_iter()
        .map(|key| (key, env::var(key).ok()))
        .collect();
    let tools = Tools::find();
    let mut issues = vec![];
    let mut probe = |args: &[&str]| {
        let Ok(tools) = &tools else {
            return String::new();
        };
        match Command::new(&tools.cmd).args(args).output() {
            Ok(out) => {
                if !out.status.success() {
                    issues.push(format!(
                        "renderdoccmd {} exited with {}",
                        args.join(" "),
                        out.status
                    ))
                }
                format!(
                    "{}\n{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                )
                .trim()
                .to_owned()
            }
            Err(e) => {
                issues.push(format!("renderdoccmd {} failed: {e}", args.join(" ")));
                String::new()
            }
        }
    };
    let version = probe(&["version"]);
    let explanation = probe(&["vulkanlayer", "--explain"]);
    if let Err(e) = &tools {
        issues.push(e.to_string());
    }
    let tools = tools.ok();
    let files = manifests(tools.as_ref());
    if files.is_empty() {
        issues.push("No RenderDoc implicit layer manifest found. Check the installation with 'renderdoccmd vulkanlayer --explain'".into())
    }
    issues.extend(warnings(&explanation, elevated, &vars));
    if !quiet {
        for msg in &issues {
            eprintln!("warning: {msg}");
        }
    }
    Ok(
        json!({"renderdoccmd":tools.as_ref().map(|t|&t.cmd),"qrenderdoc":tools.as_ref().map(|t|&t.gui),"version":version,"vulkan_registered":registered(&explanation),"vulkan_explain":explanation,"manifests":files,"environment":vars,"is_elevated":elevated,"warnings":issues}),
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registration() {
        assert!(registered(
            "The RenderDoc vulkan layer appears to be correctly registered."
        ));
        for text in [
            "not correctly registered",
            "incorrectly registered",
            "Layer needs attention",
            "",
        ] {
            assert!(!registered(text));
            assert!(
                warnings(text, false, &Environment::new())
                    .iter()
                    .any(|s| s.contains("--register"))
            );
        }
    }
    #[test]
    fn elevation_and_overrides() {
        let issues = warnings(
            "is registered",
            true,
            &Environment::from([("VK_LAYER_PATH", Some("custom".into()))]),
        );
        assert!(issues.iter().any(|s| s.contains("elevated")));
        assert!(issues.iter().any(|s| s.contains("VK_LAYER_PATH")));
        assert!(!issues.iter().any(|s| s.contains("--register")));
    }
}
