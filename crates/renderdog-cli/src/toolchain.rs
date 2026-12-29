use crate::Result;
use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub fn env_path(name: &str) -> Option<PathBuf> {
    env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub struct Tools {
    pub gui: PathBuf,
    pub cmd: PathBuf,
}

impl Tools {
    pub fn find() -> Result<Self> {
        let mut dirs = Vec::new();
        dirs.extend(env_path("RENDERDOG_RENDERDOC_DIR"));
        #[cfg(windows)]
        for (key, suffix) in [
            ("USERPROFILE", "scoop/apps/renderdoc/current"),
            ("ProgramFiles", "RenderDoc"),
            ("LOCALAPPDATA", "Programs/RenderDoc"),
        ] {
            if let Some(base) = env_path(key) {
                dirs.push(base.join(suffix));
            }
        }
        for dir in dirs {
            if let (Some(gui), Some(cmd)) =
                (binary(&dir, "qrenderdoc"), binary(&dir, "renderdoccmd"))
            {
                return Ok(Self { gui, cmd });
            }
        }
        let path = env::var_os("PATH").unwrap_or_default();
        let search = |name| {
            env::split_paths(&path)
                .filter(|p| !p.as_os_str().is_empty())
                .find_map(|dir| binary(&dir, name))
        };
        if let (Some(gui), Some(cmd)) = (search("qrenderdoc"), search("renderdoccmd")) {
            return Ok(Self { gui, cmd });
        }
        Err("Install RenderDoc and set RENDERDOG_RENDERDOC_DIR to the directory containing qrenderdoc and renderdoccmd".into())
    }
    pub fn python(&self, worker: &Path) -> Command {
        let mut c = Command::new(&self.gui);
        c.arg("--python")
            .arg(worker)
            .env("PYTHONDONTWRITEBYTECODE", "1");
        #[cfg(target_os = "linux")]
        if ["DISPLAY", "WAYLAND_DISPLAY", "QT_QPA_PLATFORM"]
            .iter()
            .all(|v| env::var_os(v).is_none())
        {
            c.env("QT_QPA_PLATFORM", "offscreen");
        }
        c
    }
}
fn binary(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

pub fn detached(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: only async-signal-safe setsid and errno retrieval after fork.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(std::io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
}

#[cfg(unix)]
pub fn is_process_elevated() -> Result<bool> {
    // SAFETY: geteuid has no preconditions.
    Ok(unsafe { libc::geteuid() } == 0)
}
#[cfg(windows)]
pub fn is_process_elevated() -> Result<bool> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    let mut token = 0;
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut size = 0;
    // SAFETY: the handle is closed once after use and both output buffers live through the call.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let error = std::io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error.into());
        }
    }
    Ok(elevation.TokenIsElevated != 0)
}
