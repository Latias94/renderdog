use super::*;
use crate::{
    cli::{Cli, Command},
    embed::Scratch,
};
use clap::Parser;
use std::{net::TcpListener, process::ExitCode};

fn reply(_: u16, frame: &[u8], _: Duration) -> Result<Vec<u8>> {
    assert_eq!(frame.last(), Some(&b'\n'));
    let request: RpcRequest = serde_json::from_slice(frame)?;
    assert_eq!(request.instance_id.as_deref(), Some("instance"));
    assert_eq!(request.token, "secret");
    let result = match request.method.as_str() {
        methods::PING => json!({"protocol_version":PROTOCOL_VERSION}),
        methods::PICK => json!({"rgba_f32":[1,0,0,1]}),
        methods::INFO => json!({"draw_count":2,"dispatch_count":1,"resource_count":4}),
        methods::PASSES => json!({"passes":[{"draw_count":2}]}),
        methods::SAVE_RT => {
            assert_eq!(request.params["rt_index"], 2);
            let path = Path::new(request.params["path"].as_str().unwrap());
            let right = path.ends_with("b.png");
            assert_eq!(request.params["event_id"], if right { 9 } else { 8 });
            let mut enc = png::Encoder::new(File::create(path)?, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header()?.write_image_data(&[0, 0, 0, 255])?;
            json!({"path":path})
        }
        methods::ACTIONS => {
            assert_eq!(request.params["only_draws"], true);
            json!({"actions":[{"flags":"ActionFlags.Dispatch"},{"flags":"ActionFlags.Drawcall"}]})
        }
        other => panic!("unexpected {other}"),
    };
    let mut bytes = serde_json::to_vec(&json!({"id":request.id,"ok":true,"result":result}))?;
    bytes.push(b'\n');
    Ok(bytes)
}

struct Fixture {
    options: Options,
    owner: Option<File>,
    record: SessionRecord,
    listener: TcpListener,
    _dir: Scratch,
}
impl Fixture {
    fn new() -> Self {
        let dir = Scratch::new(&std::env::temp_dir()).unwrap();
        let mut options = Cli::parse_from(["renderdog", "info", "--session", "test"]).options;
        options.state_dir = Some(dir.0.clone());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let manager = Manager::new(&options).unwrap();
        let path = manager.dir("test");
        private_dir(&path).unwrap();
        let owner = Some(lock(&path.join("owner.lock")).unwrap());
        let capture = dir.0.join("capture.rdc");
        fs::write(&capture, b"data").unwrap();
        let capture_path = canonical(&capture).unwrap();
        let (capture_mtime_ns, capture_size) = stamp(&capture_path).unwrap();
        let record = SessionRecord {
            protocol_version: PROTOCOL_VERSION,
            launch_id: "launch".into(),
            instance_id: "instance".into(),
            pid: 123,
            port: listener.local_addr().unwrap().port(),
            token: "secret".into(),
            capture_path,
            capture_mtime_ns,
            capture_size,
            rd_version: "version".into(),
            api_type: "Vulkan".into(),
            allow_eval: false,
            is_elevated: false,
            started_at_unix: 100,
            state: SessionState::Ready,
        };
        Self {
            options,
            owner,
            record,
            listener,
            _dir: dir,
        }
    }
    fn manager(&self) -> Manager<'_> {
        let mut m = Manager::new(&self.options).unwrap();
        m.elevated = false;
        embed::atomic_write(
            &m.dir("test").join("session.json"),
            &serde_json::to_vec(&self.record).unwrap(),
        )
        .unwrap();
        m
    }
    fn serve(&self, run: impl FnOnce(&Manager<'_>)) {
        let mut manager = self.manager();
        // Some CI sandboxes allow bind but deny loopback connections. In that
        // case keep exercising the exact request frames and on-disk lock state.
        match TcpStream::connect(self.listener.local_addr().unwrap()) {
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                eprintln!("loopback denied ({e}), testing in-memory NDJSON transport");
                manager.transport = reply;
                run(&manager);
            }
            Err(e) => panic!("{e}"),
            Ok(wakeup) => {
                let (mut stop, _) = self.listener.accept().unwrap();
                stop.set_nonblocking(true).unwrap();
                self.listener.set_nonblocking(true).unwrap();
                std::thread::scope(|scope| {
                    scope.spawn(|| {
                        loop {
                            if let Ok((mut socket, _)) = self.listener.accept() {
                                socket.set_nonblocking(false).unwrap();
                                socket
                                    .set_read_timeout(Some(Duration::from_secs(5)))
                                    .unwrap();
                                let mut frame = vec![];
                                BufReader::new(&socket)
                                    .read_until(b'\n', &mut frame)
                                    .unwrap();
                                socket
                                    .write_all(&reply(0, &frame, PING_TIMEOUT).unwrap())
                                    .unwrap();
                            } else if matches!(std::io::Read::read(&mut stop, &mut [0]), Ok(0)) {
                                break;
                            } else {
                                std::thread::yield_now()
                            }
                        }
                    });
                    let _guard = wakeup;
                    run(&manager);
                });
            }
        }
    }
}
#[test]
fn serial_diff_reuses_two_sessions_and_preserves_active() {
    let f = Fixture::new();
    f.serve(|m| {
        m.open(None, false, false).unwrap();
        let mut owners = Vec::new();
        let mut cli = Cli::parse_from([
            "renderdog",
            "diff",
            "a.rdc",
            "b.rdc",
            "--eid-a",
            "8",
            "--eid-b",
            "9",
            "--rt",
            "2",
        ]);
        let Command::Diff(ref mut args) = cli.command else {
            panic!()
        };
        for path in [&mut args.rdc_a, &mut args.rdc_b] {
            *path = m.root.join(&*path);
            fs::write(&path, b"fake").unwrap();
            let mut r = f.record.clone();
            r.capture_path = canonical(path).unwrap();
            (r.capture_mtime_ns, r.capture_size) = stamp(&r.capture_path).unwrap();
            let dir = m.dir(&key_for(&r.capture_path));
            private_dir(&dir).unwrap();
            owners.push(lock(&dir.join("owner.lock")).unwrap());
            embed::atomic_write(&dir.join("session.json"), &serde_json::to_vec(&r).unwrap())
                .unwrap();
        }
        let (report, pass) = crate::diff::run(m, args).unwrap();
        assert!(pass);
        assert_eq!(report["structure"]["a"]["dispatch_count"], 1);
        assert_eq!(m.active().unwrap().session_key, "test");
        assert!(
            fs::read_dir(&m.root).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("tmp-"))
        );
    });
}
#[test]
fn held_live_owner_reused_and_listed() {
    Fixture::new().serve(|m| {
        let session = m.open(None, false, false).unwrap();
        assert!(!session.launched);
        assert_eq!(m.active().unwrap().instance_id, "instance");
        let rows = m.sessions().unwrap();
        assert_eq!(rows[0]["status"], "ready");
        assert_eq!(rows[0]["stale"], false);
        assert!(!rows.to_string().contains("secret"));
        assert!(!m.root.join("worker").exists());
    });
}
#[test]
fn unresponsive_owner_never_replaced() {
    let f = Fixture::new();
    let m = f.manager();
    let err = m.open(None, false, false).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<DaemonError>(),
        Some(DaemonError::BusyOrUnresponsive)
    ));
    assert!(m.dir("test").join("session.json").exists());
    assert!(!m.root.join("worker").exists());
}
#[test]
fn non_elevated_client_refuses_elevated_owner() {
    let mut f = Fixture::new();
    f.record.is_elevated = true;
    let err = f.manager().open(None, false, false).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<DaemonError>(),
        Some(DaemonError::Elevated)
    ));
}
#[test]
fn eval_disabled_and_version_mismatch() {
    let mut f = Fixture::new();
    f.serve(|m| {
        assert!(
            m.open(None, true, false)
                .err()
                .unwrap()
                .to_string()
                .contains("--allow-eval --reload")
        )
    });
    f.record.protocol_version += 1;
    let err = f.manager().open(None, false, false).err().unwrap();
    assert!(matches!(
        err.downcast_ref::<DaemonError>(),
        Some(DaemonError::Protocol(_))
    ));
}
#[test]
fn both_stamp_fields_matter() {
    let mut f = Fixture::new();
    f.record.capture_size += 1;
    f.serve(|m| assert_eq!(m.open(None, false, false).unwrap().summary()["stale"], true));
    f.record.capture_size -= 1;
    f.record.capture_mtime_ns += 1;
    f.options.strict = true;
    f.serve(|m| {
        assert!(
            m.open(None, false, false)
                .err()
                .unwrap()
                .to_string()
                .contains("--reload")
        )
    });
}
#[test]
fn dead_metadata_and_pointer_cleaned() {
    let mut f = Fixture::new();
    f.serve(|m| {
        m.open(None, false, false).unwrap();
    });
    f.owner.take();
    let m = f.manager();
    assert_eq!(m.sessions().unwrap()[0]["status"], "stale-dead");
    m.close(true).unwrap();
    assert!(m.active().is_err());
    assert_eq!(m.sessions().unwrap(), json!([]));
}
#[test]
fn assertion_statuses() {
    Fixture::new().serve(|manager| {
        for (args, status) in [
            ("pixel 1 1 --expect 1,0,0,1", 0),
            ("pixel 1 1 --expect 0,0,0,1", 1),
            ("count --only-draws --eq 2", 0),
            ("count --only-draws --min 3", 1),
            ("count --only-draws --max 2", 0),
        ] {
            let cli = Cli::parse_from(
                ["renderdog", "assert"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            );
            let Command::Assert(assertion) = cli.command else {
                panic!()
            };
            assert_eq!(
                crate::finish(crate::assert_cmd::run(manager, &assertion).map(|(_, pass)| pass)),
                ExitCode::from(status)
            );
        }
    });
}

#[test]
fn readiness_requires_launch_identity_and_held_lock_and_surfaces_traceback() {
    let mut f = Fixture::new();
    let dir = f.manager().dir("test");
    let path = |name: &str| dir.join(name).display().to_string();
    let mut b = DaemonBootstrap {
        protocol_version: PROTOCOL_VERSION,
        launch_id: "unrelated".into(),
        instance_id: f.record.instance_id.clone(),
        token: f.record.token.clone(),
        capture_path: f.record.capture_path.clone(),
        capture_mtime_ns: f.record.capture_mtime_ns,
        capture_size: f.record.capture_size,
        session_file: path("session.json"),
        ready_error_file: path("ready-launch.err.json"),
        owner_lock_file: path("owner.lock"),
        log_file: path("daemon.log"),
        idle_timeout_s: 900,
        allow_eval: false,
        is_elevated: false,
    };
    let poll = || Ok(None);
    assert!(
        wait_ready(poll, &b, Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("timed out")
    );
    b.launch_id = f.record.launch_id.clone();
    assert_eq!(wait_ready(poll, &b, Duration::ZERO).unwrap(), f.record);
    f.owner.take();
    assert!(
        wait_ready(poll, &b, Duration::ZERO)
            .unwrap_err()
            .to_string()
            .contains("owner lock")
    );
    let failure = LaunchFailureRecord {
        launch_id: b.launch_id.clone(),
        instance_id: b.instance_id.clone(),
        error: "OpenCapture failed".into(),
        traceback: "traceback detail".into(),
    };
    embed::atomic_write(
        Path::new(&b.ready_error_file),
        &serde_json::to_vec(&failure).unwrap(),
    )
    .unwrap();
    let err = wait_ready(|| Ok(Some(ExitStatus::default())), &b, Duration::ZERO).unwrap_err();
    assert_eq!(err.to_string(), "OpenCapture failed\ntraceback detail");
}
