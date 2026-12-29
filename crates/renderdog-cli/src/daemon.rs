//! Serialize launch decisions with startup.lock. Only the worker owns owner.lock
//! across replay. A failed RPC is never evidence that a lock can be stolen.
#[cfg(test)]
mod tests;
use crate::{
    Result,
    cli::Options,
    embed::{self, private_dir, private_file},
    protocol::*,
    toolchain::{self, Tools, env_path},
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, TryLockError},
    io::{self, BufRead, BufReader, Write},
    net::{Ipv4Addr, TcpStream},
    path::{Path, PathBuf},
    process::ExitStatus,
    thread::sleep,
    time::{Duration, Instant, UNIX_EPOCH},
};

const PING_TIMEOUT: Duration = Duration::from_millis(1500);
const LOCK_TIMEOUT: Duration = Duration::from_secs(35);
#[derive(Debug, thiserror::Error)]
pub enum DaemonError {
    #[error("daemon is busy or unresponsive (owner.lock held), retry later")]
    BusyOrUnresponsive,
    #[error("refusing to reuse an elevated daemon from a non-elevated client")]
    Elevated,
    #[error("daemon has eval disabled, reopen with --allow-eval --reload")]
    EvalDisabled,
    #[error("daemon protocol version {0} incompatible with client version {PROTOCOL_VERSION}")]
    Protocol(u32),
    #[error("{code}: {message}")]
    Rpc { code: String, message: String },
}

pub fn state_dir(options: &Options) -> Result<PathBuf> {
    let path = options
        .state_dir
        .clone()
        .or_else(|| env_path("RENDERDOG_STATE_DIR"))
        .or_else(|| {
            #[cfg(windows)]
            {
                env_path("LOCALAPPDATA").map(|p| p.join("renderdog"))
            }
            #[cfg(unix)]
            {
                // SAFETY: geteuid has no preconditions.
                let uid = unsafe { libc::geteuid() };
                env_path("XDG_RUNTIME_DIR")
                    .or_else(|| env_path("XDG_CACHE_HOME"))
                    .map(|p| p.join("renderdog"))
                    .or_else(|| Some(format!("/tmp/renderdog-{uid}").into()))
            }
        })
        .ok_or("set --state-dir to a private directory")?;
    let root = std::path::absolute(path)?;
    private_dir(&root)?;
    Ok(root)
}

pub fn validate_key(name: &str) -> std::result::Result<String, String> {
    if name.len() > 128
        || !name.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        || name.ends_with('.')
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err("use a short session name containing letters, digits, '.', '-' or '_'".into());
    }
    Ok(name.to_owned())
}

pub fn canonical(path: &Path) -> Result<String> {
    let path = path
        .canonicalize()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let s = path.to_str().ok_or("capture path is not valid UTF-8")?;
    #[cfg(windows)]
    {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(format!(r"\\{unc}"));
        }
        if let Some(local) = s.strip_prefix(r"\\?\") {
            return Ok(local.to_owned());
        }
    }
    Ok(s.to_owned())
}
fn key_for(path: &str) -> String {
    format!("{:x}", Sha256::digest(path.as_bytes()))[..16].into()
}
fn stamp(path: &str) -> Result<(u128, u64)> {
    let m = fs::metadata(path)?;
    Ok((
        m.modified()?.duration_since(UNIX_EPOCH)?.as_nanos(),
        m.len(),
    ))
}
fn stale(r: &SessionRecord) -> bool {
    stamp(&r.capture_path).ok() != Some((r.capture_mtime_ns, r.capture_size))
}
fn remove(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}
fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(
            serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?,
        )),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}
fn try_lock(path: &Path) -> Result<Option<File>> {
    let f = private_file(path, false)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}
fn lock(path: &Path) -> Result<File> {
    let start = Instant::now();
    let mut delay = Duration::from_millis(10);
    loop {
        if let Some(f) = try_lock(path)? {
            return Ok(f);
        }
        if start.elapsed() >= LOCK_TIMEOUT {
            return Err(format!("timed out waiting for {}", path.display()).into());
        }
        sleep(delay);
        delay = (delay * 2).min(Duration::from_millis(200));
    }
}

fn exchange(port: u16, bytes: &[u8], timeout: Duration) -> Result<Vec<u8>> {
    let start = Instant::now();
    let mut socket = TcpStream::connect_timeout(
        &(Ipv4Addr::LOCALHOST, port).into(),
        timeout.min(PING_TIMEOUT),
    )?;
    socket.set_write_timeout(Some(timeout))?;
    socket.write_all(bytes)?;
    let mut input = BufReader::new(socket);
    let mut response = Vec::new();
    loop {
        let remaining = timeout
            .checked_sub(start.elapsed())
            .ok_or(io::ErrorKind::TimedOut)
            .map_err(io::Error::from)?;
        input.get_ref().set_read_timeout(Some(remaining))?;
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Err("incomplete daemon response".into());
        }
        if let Some(n) = chunk.iter().position(|b| *b == b'\n') {
            response.extend_from_slice(&chunk[..n]);
            return Ok(response);
        }
        response.extend_from_slice(chunk);
        let n = chunk.len();
        input.consume(n);
    }
}

type Exchange = fn(u16, &[u8], Duration) -> Result<Vec<u8>>;
pub struct Manager<'a> {
    pub root: PathBuf,
    options: &'a Options,
    elevated: bool,
    transport: Exchange,
}
pub struct Session {
    pub key: String,
    pub record: SessionRecord,
    pub launched: bool,
}
impl Session {
    pub fn summary(&self) -> Value {
        summary(&self.key, Some(&self.record), "ready")
    }
}
fn summary(key: &str, r: Option<&SessionRecord>, status: &str) -> Value {
    json!({"session":key,"status":status,"pid":r.map(|s|s.pid),"port":r.map(|s|s.port),"capture_path":r.map(|s|&s.capture_path),"api_type":r.map(|s|&s.api_type),"allow_eval":r.map(|s|s.allow_eval),"stale":r.is_none_or(stale)})
}
impl<'a> Manager<'a> {
    pub fn new(options: &'a Options) -> Result<Self> {
        let root = state_dir(options)?;
        private_dir(&root.join("sessions"))?;
        Ok(Self {
            root,
            options,
            elevated: toolchain::is_process_elevated()?,
            transport: exchange,
        })
    }
    fn request(
        &self,
        r: &SessionRecord,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value> {
        if r.is_elevated && !self.elevated {
            return Err(DaemonError::Elevated.into());
        }
        if r.protocol_version != PROTOCOL_VERSION {
            return Err(DaemonError::Protocol(r.protocol_version).into());
        }
        let req = RpcRequest {
            id: 1,
            method: method.into(),
            params,
            token: r.token.clone(),
            instance_id: Some(r.instance_id.clone()),
        };
        let mut bytes = serde_json::to_vec(&req)?;
        bytes.push(b'\n');
        if bytes.len() > MAX_FRAME_BYTES {
            return Err("request exceeds 4 MiB frame limit".into());
        }
        let reply: RpcResponse =
            serde_json::from_slice(&(self.transport)(r.port, &bytes, timeout)?)?;
        if req.id != reply.id {
            return Err("unexpected RPC response id".into());
        }
        if !reply.ok {
            let code = reply
                .error_code
                .unwrap_or_else(|| error_codes::INTERNAL.into());
            if code == error_codes::EVAL_DISABLED {
                return Err(DaemonError::EvalDisabled.into());
            }
            return Err(DaemonError::Rpc {
                code,
                message: reply.error.unwrap_or_else(|| method.into()),
            }
            .into());
        }
        Ok(reply.result.unwrap_or(Value::Null))
    }
    pub fn rpc(&self, session: &Session, method: &str, params: Value) -> Result<Value> {
        self.request(
            &session.record,
            method,
            params,
            Duration::from_secs(self.options.rpc_timeout),
        )
    }
    fn ping(&self, r: &SessionRecord) -> Result<()> {
        if r.state != SessionState::Ready {
            return Err(DaemonError::BusyOrUnresponsive.into());
        }
        match self.request(r, methods::PING, json!({}), PING_TIMEOUT) {
            Ok(v) => {
                if v["is_elevated"] == true && !self.elevated {
                    return Err(DaemonError::Elevated.into());
                }
                if v["instance_id"]
                    .as_str()
                    .is_some_and(|id| id != r.instance_id)
                {
                    return Err(DaemonError::Rpc {
                        code: error_codes::INSTANCE_MISMATCH.into(),
                        message: "ping replied for a different session".into(),
                    }
                    .into());
                }
                if let Some(version) = v["protocol_version"].as_u64()
                    && version != u64::from(PROTOCOL_VERSION)
                {
                    return Err(DaemonError::Protocol(version as u32).into());
                }
                Ok(())
            }
            Err(e) if e.is::<DaemonError>() => Err(e),
            Err(_) => Err(DaemonError::BusyOrUnresponsive.into()),
        }
    }
    fn active(&self) -> Result<ActiveSessionPointer> {
        let p: ActiveSessionPointer = read(&self.root.join("active.json"))?
            .ok_or("no active session, run renderdog open <rdc> or pass -c <rdc>")?;
        validate_key(&p.session_key)?;
        Ok(p)
    }
    fn dir(&self, key: &str) -> PathBuf {
        self.root.join("sessions").join(key)
    }
    fn target(&self, path: Option<&Path>) -> Result<(String, Option<String>)> {
        let path = path.map(canonical).transpose()?;
        if let Some(key) = &self.options.session {
            return Ok((validate_key(key)?, path));
        }
        if let Some(p) = path {
            return Ok((key_for(&p), Some(p)));
        }
        let active = self.active()?;
        Ok((active.session_key, Some(active.capture_path)))
    }
    pub fn open(&self, path: Option<&Path>, eval: bool, for_diff: bool) -> Result<Session> {
        let (key, path) = if for_diff {
            let p = canonical(path.ok_or("missing diff input")?)?;
            (key_for(&p), Some(p))
        } else {
            self.target(path.or(self.options.capture.as_deref()))?
        };
        let dir = self.dir(&key);
        private_dir(&dir)?;
        let _startup = lock(&dir.join("startup.lock"))?;
        let owner = dir.join("owner.lock");
        let meta = dir.join("session.json");
        let mut capture = path;
        let mut reused = None;
        let allow_eval = eval || self.options.allow_eval;
        if let Some(guard) = try_lock(&owner)? {
            if capture.is_none() {
                capture = read::<SessionRecord>(&meta)
                    .ok()
                    .flatten()
                    .map(|r| r.capture_path);
            }
            remove(&meta)?;
            drop(guard);
        } else {
            let r = read::<SessionRecord>(&meta)?.ok_or(DaemonError::BusyOrUnresponsive)?;
            self.ping(&r)?;
            let different = capture.as_ref().is_some_and(|p| p != &r.capture_path);
            let changed = stale(&r);
            if self.options.reload {
                capture.get_or_insert_with(|| r.capture_path.clone());
                self.shutdown(&dir, &r)?;
            } else {
                if different {
                    return Err(format!(
                        "session {key} already has another capture, pass --reload to replace it"
                    )
                    .into());
                }
                if allow_eval && !r.allow_eval {
                    return Err(DaemonError::EvalDisabled.into());
                }
                if changed {
                    let msg = "capture changed on disk, pass --reload to replay the new file";
                    if self.options.strict {
                        return Err(msg.into());
                    }
                    eprintln!("warning: {msg}");
                }
                reused = Some(r);
            }
        }
        let launched = reused.is_none();
        let record = match reused {
            Some(r) => r,
            None => self.launch(
                &dir,
                capture.ok_or("unknown session, specify a capture with -c <rdc>")?,
                allow_eval,
            )?,
        };
        if !for_diff {
            let pointer = ActiveSessionPointer {
                session_key: key.clone(),
                session_name: self.options.session.clone(),
                capture_path: record.capture_path.clone(),
                instance_id: record.instance_id.clone(),
            };
            let _guard = lock(&self.root.join("active.lock"))?;
            embed::atomic_write(
                &self.root.join("active.json"),
                &serde_json::to_vec(&pointer)?,
            )?;
        }
        Ok(Session {
            key,
            record,
            launched,
        })
    }

    fn launch(&self, dir: &Path, capture_path: String, allow_eval: bool) -> Result<SessionRecord> {
        let tools = Tools::find()?;
        let worker = embed::materialize(&self.root)?.join("renderdog_daemon.py");
        let (capture_mtime_ns, capture_size) = stamp(&capture_path)?;
        let launch_id = embed::random_hex::<16>()?;
        let bootstrap = dir.join(format!("bootstrap-{launch_id}.json"));
        let failure = dir.join(format!("ready-{launch_id}.err.json"));
        let config = DaemonBootstrap {
            protocol_version: PROTOCOL_VERSION,
            instance_id: embed::random_hex::<16>()?,
            token: embed::random_hex::<32>()?,
            launch_id,
            capture_path,
            capture_mtime_ns,
            capture_size,
            session_file: dir.join("session.json").display().to_string(),
            ready_error_file: failure.display().to_string(),
            owner_lock_file: dir.join("owner.lock").display().to_string(),
            log_file: dir.join("daemon.log").display().to_string(),
            idle_timeout_s: self.options.idle_timeout,
            allow_eval,
            is_elevated: self.elevated,
        };
        embed::write_new(&bootstrap, &serde_json::to_vec(&config)?)?;
        let mut command = tools.python(&worker);
        command.env("RENDERDOG_BOOTSTRAP_FILE", &bootstrap);
        let result = (|| {
            let mut child = toolchain::detached(&mut command).spawn()?;
            let result = wait_ready(
                || child.try_wait(),
                &config,
                Duration::from_secs(self.options.startup_timeout),
            );
            if result.is_err() {
                let _ = child.kill();
                let _ = child.wait();
            }
            result
        })();
        let _ = remove(&bootstrap);
        let _ = remove(&failure);
        result.map_err(|e| {
            let log = fs::read_to_string(&config.log_file).unwrap_or_default();
            format!("{e}\n{}\n{log}", config.log_file).into()
        })
    }
    fn shutdown(&self, dir: &Path, r: &SessionRecord) -> Result<()> {
        self.request(r, methods::SHUTDOWN, json!({}), PING_TIMEOUT)?;
        let _released = lock(&dir.join("owner.lock"))?;
        remove(&dir.join("session.json"))
    }
    fn keys(&self) -> Result<Vec<String>> {
        let mut keys = vec![];
        for entry in fs::read_dir(self.root.join("sessions"))? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && let Ok(name) = validate_key(&entry.file_name().to_string_lossy())
            {
                keys.push(name)
            }
        }
        keys.sort();
        Ok(keys)
    }
    pub fn sessions(&self) -> Result<Value> {
        let mut rows = vec![];
        for key in self.keys()? {
            let dir = self.dir(&key);
            private_dir(&dir)?;
            // Never take owner.lock while a launcher is handing it to Python.
            let Some(_startup) = try_lock(&dir.join("startup.lock"))? else {
                let r = read::<SessionRecord>(&dir.join("session.json"))
                    .ok()
                    .flatten();
                rows.push(summary(&key, r.as_ref(), "busy"));
                continue;
            };
            let guard = try_lock(&dir.join("owner.lock"))?;
            let r = read::<SessionRecord>(&dir.join("session.json"));
            let status = if guard.is_some() {
                if matches!(r, Ok(None)) {
                    continue;
                }
                "stale-dead"
            } else if r
                .as_ref()
                .ok()
                .and_then(Option::as_ref)
                .is_some_and(|s| self.ping(s).is_ok())
            {
                "ready"
            } else {
                "busy"
            };
            rows.push(summary(&key, r.ok().flatten().as_ref(), status));
        }
        Ok(Value::Array(rows))
    }
    pub fn close(&self, all: bool) -> Result<Value> {
        let keys = if all {
            self.keys()?
        } else {
            vec![self.target(self.options.capture.as_deref())?.0]
        };
        let mut closed = vec![];
        let mut errors = vec![];
        for key in keys {
            match self.close_key(&key, None) {
                Ok(()) => closed.push(key),
                Err(e) => errors.push(format!("{key}: {e}")),
            }
        }
        if !errors.is_empty() {
            return Err(errors.join("\n").into());
        }
        Ok(json!({"closed":closed}))
    }
    pub fn close_key(&self, key: &str, expected: Option<&str>) -> Result<()> {
        let dir = self.dir(key);
        private_dir(&dir)?;
        let _startup = lock(&dir.join("startup.lock"))?;
        let meta = dir.join("session.json");
        if let Some(_guard) = try_lock(&dir.join("owner.lock"))? {
            remove(&meta)?;
        } else {
            let r = read::<SessionRecord>(&meta)?.ok_or(DaemonError::BusyOrUnresponsive)?;
            if expected.is_some_and(|id| id != r.instance_id) {
                return Ok(());
            }
            self.ping(&r)?;
            self.shutdown(&dir, &r)?;
        }
        let _guard = lock(&self.root.join("active.lock"))?;
        if self.active().is_ok_and(|p| p.session_key == key) {
            remove(&self.root.join("active.json"))?;
        }
        Ok(())
    }
}
fn wait_ready(
    mut poll: impl FnMut() -> io::Result<Option<ExitStatus>>,
    b: &DaemonBootstrap,
    timeout: Duration,
) -> Result<SessionRecord> {
    let start = Instant::now();
    loop {
        let exit = poll()?;
        if let Some(f) = read::<LaunchFailureRecord>(Path::new(&b.ready_error_file))?
            && f.launch_id == b.launch_id
            && f.instance_id == b.instance_id
        {
            return Err(format!("{}\n{}", f.error, f.traceback).into());
        }
        if let Some(status) = exit {
            return Err(format!("qrenderdoc exited before startup: {status}").into());
        }
        if let Some(r) = read::<SessionRecord>(Path::new(&b.session_file))?
            && r.launch_id == b.launch_id
        {
            if r.instance_id != b.instance_id
                || r.token != b.token
                || r.protocol_version != PROTOCOL_VERSION
                || r.state != SessionState::Ready
                || r.is_elevated != b.is_elevated
                || r.allow_eval != b.allow_eval
                || try_lock(Path::new(&b.owner_lock_file))?.is_some()
            {
                return Err("invalid daemon readiness record or missing owner lock".into());
            }
            return Ok(r);
        }
        if start.elapsed() >= timeout {
            return Err("timed out starting qrenderdoc".into());
        }
        sleep(Duration::from_millis(50));
    }
}
