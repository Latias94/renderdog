use crate::Result;
use std::{
    env,
    ffi::{OsStr, OsString},
    io,
    path::{Path, PathBuf},
    process::Command,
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
        for (key, parts) in [
            (
                "USERPROFILE",
                &["scoop", "apps", "renderdoc", "current"][..],
            ),
            ("ProgramFiles", &["RenderDoc"][..]),
            ("LOCALAPPDATA", &["Programs", "RenderDoc"][..]),
        ] {
            if let Some(mut dir) = env_path(key) {
                for part in parts {
                    dir.push(part);
                }
                dirs.push(dir);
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

    pub fn spawn_detached_python(
        &self,
        worker: &Path,
        extra_env: &[(&str, &OsStr)],
    ) -> io::Result<DetachedChild> {
        let args = [OsString::from("--python"), worker.as_os_str().to_owned()];
        let mut envs: Vec<(&str, OsString)> =
            vec![("PYTHONDONTWRITEBYTECODE", OsString::from("1"))];
        #[cfg(target_os = "linux")]
        if ["DISPLAY", "WAYLAND_DISPLAY", "QT_QPA_PLATFORM"]
            .iter()
            .all(|v| env::var_os(v).is_none())
        {
            envs.push(("QT_QPA_PLATFORM", OsString::from("offscreen")));
        }
        for (k, v) in extra_env {
            envs.push((k, (*v).to_owned()));
        }
        spawn_detached(&self.gui, &args, &envs)
    }
}

fn binary(dir: &Path, name: &str) -> Option<PathBuf> {
    let path = dir.join(format!("{name}{}", env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}

/// Detached child process handle that never inherits parent stdout/stderr pipes.
pub struct DetachedChild {
    #[cfg(windows)]
    process: windows_sys::Win32::Foundation::HANDLE,
    #[cfg(windows)]
    pid: u32,
    #[cfg(not(windows))]
    child: std::process::Child,
}

impl DetachedChild {
    pub fn id(&self) -> u32 {
        #[cfg(windows)]
        {
            self.pid
        }
        #[cfg(not(windows))]
        {
            self.child.id()
        }
    }

    /// Returns `Ok(Some(exit_code))` if the child has exited, `Ok(None)` if still running.
    pub fn try_wait(&mut self) -> io::Result<Option<i32>> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
                System::Threading::{GetExitCodeProcess, WaitForSingleObject},
            };
            // SAFETY: `self.process` is a valid process handle owned by `DetachedChild`.
            let wait = unsafe { WaitForSingleObject(self.process, 0) };
            if wait == WAIT_TIMEOUT {
                return Ok(None);
            }
            if wait != WAIT_OBJECT_0 {
                return Err(io::Error::last_os_error());
            }
            let mut code: u32 = 0;
            // SAFETY: `self.process` is valid and `code` is writable.
            if unsafe { GetExitCodeProcess(self.process, &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(code as i32))
        }
        #[cfg(not(windows))]
        {
            Ok(self.child.try_wait()?.map(|s| s.code().unwrap_or(-1)))
        }
    }

    pub fn kill_and_wait(&mut self) {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{TerminateProcess, WaitForSingleObject};
            // SAFETY: `self.process` is a valid process handle owned by `DetachedChild`.
            unsafe {
                TerminateProcess(self.process, 1);
                WaitForSingleObject(self.process, 5000);
            }
        }
        #[cfg(not(windows))]
        {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(windows)]
impl Drop for DetachedChild {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        // SAFETY: `self.process` is closed exactly once on drop.
        unsafe {
            CloseHandle(self.process);
        }
    }
}

/// Spawns a fully detached process that inherits zero parent stdio pipes.
///
/// On Windows, `std::process::Command` with `Stdio::null()` still invokes `CreateProcessW`
/// with `bInheritHandles = TRUE`, leaking inheritable parent stdout/stderr pipes (causing
/// PowerShell/Python/CI callers to hang waiting for pipe EOF). Calling `CreateProcessW`
/// directly with `bInheritHandles = FALSE` prevents all handle inheritance atomically.
pub fn spawn_detached(
    program: &Path,
    args: &[OsString],
    extra_env: &[(&str, OsString)],
) -> io::Result<DetachedChild> {
    #[cfg(windows)]
    {
        spawn_detached_windows(program, args, extra_env)
    }
    #[cfg(not(windows))]
    {
        let mut command = Command::new(program);
        command.args(args);
        for (k, v) in extra_env {
            command.env(k, v);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: only async-signal-safe setsid and errno retrieval after fork.
            unsafe {
                command.pre_exec(|| {
                    if libc::setsid() == -1 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
        }
        let child = command
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        Ok(DetachedChild { child })
    }
}

#[cfg(windows)]
fn spawn_detached_windows(
    program: &Path,
    args: &[OsString],
    extra_env: &[(&str, OsString)],
) -> io::Result<DetachedChild> {
    use std::{collections::BTreeMap, os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            CREATE_NEW_PROCESS_GROUP, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DETACHED_PROCESS,
            PROCESS_INFORMATION, STARTUPINFOW,
        },
    };

    let mut app_wide: Vec<u16> = program.as_os_str().encode_wide().collect();
    app_wide.push(0);

    let mut cmdline = quote_windows_arg(program.as_os_str());
    for arg in args {
        cmdline.push(' ');
        cmdline.push_str(&quote_windows_arg(arg));
    }
    let mut cmdline_wide: Vec<u16> = OsStr::new(&cmdline).encode_wide().collect();
    cmdline_wide.push(0);

    // Windows requires CREATE_UNICODE_ENVIRONMENT blocks to be sorted case-insensitively by name.
    let mut env_map: BTreeMap<String, (OsString, OsString)> = BTreeMap::new();
    for (k, v) in env::vars_os() {
        env_map.insert(k.to_string_lossy().to_ascii_uppercase(), (k, v));
    }
    for (k, v) in extra_env {
        env_map.insert(k.to_ascii_uppercase(), (OsString::from(k), v.clone()));
    }
    let mut env_block: Vec<u16> = Vec::new();
    for (_, (k, v)) in env_map {
        env_block.extend(k.encode_wide());
        env_block.push(b'=' as u16);
        env_block.extend(v.encode_wide());
        env_block.push(0);
    }
    env_block.push(0);

    let mut si: STARTUPINFOW = unsafe { std::mem::zeroed() };
    si.cb = size_of::<STARTUPINFOW>() as u32;
    let mut pi: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let flags = DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_UNICODE_ENVIRONMENT;
    // SAFETY: all wide buffers are NUL-terminated and live across the call; `bInheritHandles` is 0.
    let ok = unsafe {
        CreateProcessW(
            app_wide.as_ptr(),
            cmdline_wide.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            0, // bInheritHandles = FALSE: never inherit parent stdout/stderr pipes!
            flags,
            env_block.as_ptr().cast(),
            ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: thread handle is not needed after launch.
    unsafe {
        CloseHandle(pi.hThread);
    }
    Ok(DetachedChild {
        process: pi.hProcess,
        pid: pi.dwProcessId,
    })
}

/// Quotes a single argument following MSVCRT / `CommandLineToArgvW` escaping rules.
#[cfg(any(windows, test))]
fn quote_windows_arg(arg: &OsStr) -> String {
    let s = arg.to_string_lossy();
    let needs_quotes = s.is_empty() || s.bytes().any(|b| matches!(b, b' ' | b'\t' | b'"'));
    if !needs_quotes {
        return s.into_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in s.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                backslashes = 0;
                out.push('"');
            }
            other => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(other);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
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
            return Err(io::Error::last_os_error().into());
        }
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let error = io::Error::last_os_error();
        CloseHandle(token);
        if ok == 0 {
            return Err(error.into());
        }
    }
    Ok(elevation.TokenIsElevated != 0)
}

#[cfg(test)]
mod tests {
    use super::quote_windows_arg;
    use std::ffi::OsStr;

    #[test]
    fn windows_arg_quoting_handles_spaces_quotes_and_trailing_backslashes() {
        assert_eq!(quote_windows_arg(OsStr::new("plain")), "plain");
        assert_eq!(quote_windows_arg(OsStr::new("")), "\"\"");
        assert_eq!(
            quote_windows_arg(OsStr::new(r"C:\Program Files\RenderDoc\")),
            r#""C:\Program Files\RenderDoc\\""#
        );
        assert_eq!(
            quote_windows_arg(OsStr::new(r#"a "b\" c"#)),
            r#""a \"b\\\" c""#
        );
    }
}
