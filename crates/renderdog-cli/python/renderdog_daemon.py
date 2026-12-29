"""Loopback NDJSON server. Only the thread running main may touch replay objects."""

import contextlib
import hmac
import json
import os
import queue
import socket
import sys
import tempfile
import threading
import time
import traceback

PROTOCOL_VERSION = 1
MAX_FRAME_BYTES = 4 * 1024 * 1024
READ_TIMEOUT = 5.0
WRITE_TIMEOUT = 10.0


def read_bootstrap():
    path = os.environ["RENDERDOG_BOOTSTRAP_FILE"]
    config = None
    try:
        with open(path, encoding="utf-8") as stream:
            config = json.load(stream)
    finally:
        try:
            os.unlink(path)
        except OSError as exc:
            if config is None:
                raise
            _failure(config, exc, True)
            raise SystemExit(0) from None
    return config


def atomic_json(path, record):
    fd, tmp = tempfile.mkstemp(dir=os.path.dirname(os.path.abspath(path)), suffix=".tmp")
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as stream:
            json.dump(record, stream, allow_nan=False)
        for attempt in range(10):
            try:
                os.replace(tmp, path)
                return
            except OSError:
                if os.name != "nt" or attempt == 9:
                    raise
                time.sleep(0.02)
    finally:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(tmp)


class OwnerBusy(Exception):
    def __init__(self):
        super().__init__("session owner lock already held")


@contextlib.contextmanager
def _windows_lock(path):
    import ctypes as ct
    from ctypes import wintypes as win

    class Overlapped(ct.Structure):
        _fields_ = [("Internal", ct.c_size_t), ("InternalHigh", ct.c_size_t),
                    ("Offset", win.DWORD), ("OffsetHigh", win.DWORD), ("hEvent", win.HANDLE)]

    kernel = ct.WinDLL("kernel32", use_last_error=True)
    kernel.CreateFileW.argtypes = [win.LPCWSTR, win.DWORD, win.DWORD, win.LPVOID,
                                  win.DWORD, win.DWORD, win.HANDLE]
    kernel.CreateFileW.restype = win.HANDLE
    kernel.CloseHandle.argtypes = [win.HANDLE]
    kernel.CloseHandle.restype = win.BOOL
    fields = [win.DWORD, win.DWORD, win.DWORD, ct.POINTER(Overlapped)]
    kernel.LockFileEx.argtypes = [win.HANDLE, win.DWORD] + fields
    kernel.UnlockFileEx.argtypes = [win.HANDLE] + fields
    kernel.LockFileEx.restype = kernel.UnlockFileEx.restype = win.BOOL
    # GENERIC_READ | GENERIC_WRITE, share read/write/delete, OPEN_ALWAYS.
    handle = kernel.CreateFileW(path, 0xC0000000, 7, None, 4, 0x80, None)
    if handle == win.HANDLE(-1).value:
        raise ct.WinError(ct.get_last_error())
    try:
        overlapped = Overlapped()
        region = (0, 0xFFFFFFFF, 0xFFFFFFFF, ct.byref(overlapped))
        # LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY
        if not kernel.LockFileEx(handle, 2 | 1, *region):
            error = ct.get_last_error()
            if error == 33:  # ERROR_LOCK_VIOLATION
                raise OwnerBusy()
            raise ct.WinError(error)
        try:
            yield
        finally:
            kernel.UnlockFileEx(handle, *region)
    finally:
        kernel.CloseHandle(handle)


@contextlib.contextmanager
def owner_lock(path):
    if os.name == "nt":
        with _windows_lock(path):
            yield
    else:
        import fcntl
        with os.fdopen(os.open(path, os.O_RDWR | os.O_CREAT, 0o600), "r+b") as stream:
            try:
                fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise OwnerBusy() from None
            yield


def _error(request_id, code, message):
    return {"id": request_id, "ok": False, "error_code": code, "error": message}


def _read_frame(conn):
    deadline = time.monotonic() + READ_TIMEOUT
    buf = bytearray()
    while len(buf) <= MAX_FRAME_BYTES:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            return None
        conn.settimeout(remaining)
        part = conn.recv(min(65536, MAX_FRAME_BYTES + 1 - len(buf)))
        if not part or (not buf and part[0] != 0x7B):
            return None
        end = part.find(b"\n")
        if end >= 0:
            buf.extend(part[:end])
            return buf
        buf.extend(part)
    raise ValueError("request exceeds 4 MiB")


def _request(conn, config, requests):
    try:
        frame = _read_frame(conn)
        if frame is None:
            return None
        req = json.loads(frame.decode("utf-8"))
    except (ValueError, RecursionError):
        return _error(0, "invalid_request", "Invalid JSON or oversized request")
    rid = req.get("id")
    if type(rid) is not int or not 0 <= rid < 2**64:
        return _error(0, "invalid_request", "Expected unsigned request id")
    token = req.get("token")
    if not isinstance(token, str) or not hmac.compare_digest(
            token.encode("utf-8", "surrogatepass"), config["token"].encode("utf-8")):
        return _error(rid, "unauthorized", "Invalid token")
    if req.get("instance_id") not in (None, config["instance_id"]):
        return _error(rid, "instance_mismatch", "Session instance changed")
    if not isinstance(req.get("method"), str):
        return _error(rid, "invalid_request", "Expected method name")
    if req["method"] == "eval" and not config["allow_eval"]:
        return _error(rid, "eval_disabled", "Evaluation is disabled for this session")
    del req["token"]
    reply = queue.Queue(maxsize=1)
    try:
        requests.put_nowait((req, reply))
    except queue.Full:
        return _error(rid, "busy", "Replay queue is full")
    try:
        return reply.get(timeout=300.0)
    except queue.Empty:
        return _error(rid, "busy", "Replay request timed out")


def _serve_client(conn, config, requests, slots):
    try:
        with conn:
            response = _request(conn, config, requests)
            if response is not None:
                try:
                    data = json.dumps(response, allow_nan=False, separators=(",", ":"))
                except (ValueError, TypeError, RecursionError):
                    data = json.dumps(_error(response["id"], "internal", "Cannot encode RPC result"))
                # Python 3.5+ applies this timeout to the entire sendall.
                conn.settimeout(WRITE_TIMEOUT)
                conn.sendall(data.encode("utf-8") + b"\n")
    except OSError:
        pass
    finally:
        slots.release()


class Server:
    def __init__(self, config):
        self.config = config
        self.requests = queue.Queue(maxsize=16)
        self.slots = threading.Semaphore(8)
        self.stop = threading.Event()
        self.clients = []
        self.acceptor = threading.Thread(target=self._accept, daemon=True)
        self.sock = socket.socket(socket.AF_INET, socket.SOCK_STREAM)

    def start(self):
        self.sock.bind(("127.0.0.1", 0))
        self.sock.listen(16)
        self.sock.settimeout(0.25)
        self.acceptor.start()
        return self.sock.getsockname()[1]

    def _accept(self):
        while not self.stop.is_set():
            try:
                conn, _ = self.sock.accept()
            except socket.timeout:
                continue
            except OSError:
                self.stop.set()
                break
            if not self.slots.acquire(blocking=False):
                conn.close()
                continue
            self.clients = [t for t in self.clients if t.is_alive()]
            thread = threading.Thread(target=_serve_client, daemon=True,
                                      args=(conn, self.config, self.requests, self.slots))
            try:
                thread.start()
            except RuntimeError:
                conn.close()
                self.slots.release()
                continue
            self.clients.append(thread)

    def close(self):
        self.stop.set()
        self.sock.close()
        if self.acceptor.is_alive():
            self.acceptor.join()
        # Flush the shutdown reply and release queued clients before interpreter exit.
        deadline = time.monotonic() + WRITE_TIMEOUT
        while any(t.is_alive() for t in self.clients) and time.monotonic() < deadline:
            try:
                req, reply = self.requests.get(timeout=0.02)
                reply.put(_error(req["id"], "busy", "Session is stopping"))
            except queue.Empty:
                pass

    def replay(self, handlers, ctx):
        while not self.stop.is_set():
            try:
                req, reply = self.requests.get(timeout=0.5)
            except queue.Empty:
                if time.monotonic() - ctx.last_active >= self.config["idle_timeout_s"]:
                    break
                continue
            ctx.last_active = time.monotonic()
            try:
                result = handlers.dispatch(ctx, req["method"], req.get("params"))
                response = {"id": req["id"], "ok": True, "result": result}
                if req["method"] == "shutdown":
                    self.stop.set()
            except handlers.RpcError as exc:
                response = _error(req["id"], exc.code, str(exc))
            except Exception as exc:
                response = _error(req["id"], "internal", str(exc))
            reply.put(response)


def _unpublish(config):
    path = config["session_file"]
    with contextlib.suppress(OSError, ValueError):
        with open(path, encoding="utf-8") as stream:
            session = json.load(stream)
        if isinstance(session, dict) and session.get("instance_id") == config["instance_id"]:
            os.unlink(path)


def _failure(config, exc, startup):
    def redact(message):
        token = config.get("token")
        return message.replace(token, "[redacted]") if isinstance(token, str) and token else message

    record = {"launch_id": config["launch_id"], "instance_id": config["instance_id"],
              "error": redact(str(exc)), "traceback": redact(traceback.format_exc())}
    if startup:
        with contextlib.suppress(OSError):
            atomic_json(config["ready_error_file"], record)
    with contextlib.suppress(OSError):
        fd = os.open(config["log_file"], os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
        with os.fdopen(fd, "a", encoding="utf-8") as log:
            log.write(record["traceback"] + "\n")


def run_daemon_from_bootstrap(bootstrap_dict, rd_module=None):
    config = bootstrap_dict
    published = False
    try:
        with owner_lock(config["owner_lock_file"]), contextlib.ExitStack() as cleanup:
            if config["protocol_version"] != PROTOCOL_VERSION:
                raise ValueError("Unsupported protocol version")
            if not isinstance(config["token"], str) or not config["token"]:
                raise ValueError("Expected a non-empty session token")
            if not isinstance(config["allow_eval"], bool):
                raise ValueError("Expected a boolean allow_eval setting")
            if rd_module is None:
                import renderdoc as rd_module
            import renderdog_handlers as handlers

            rd = rd_module
            cleanup.callback(_unpublish, config)
            rd.InitialiseReplay(rd.GlobalEnvironment(), [])
            cleanup.callback(rd.ShutdownReplay)
            cap = rd.OpenCaptureFile()
            cleanup.callback(cap.Shutdown)
            status = cap.OpenFile(config["capture_path"], "", None)
            if status != rd.ResultCode.Succeeded:
                raise RuntimeError("OpenFile failed: " + str(status))
            if not cap.LocalReplaySupport():
                raise RuntimeError("Capture does not support local replay")
            status, controller = cap.OpenCapture(rd.ReplayOptions(), None)
            if controller is not None:
                cleanup.callback(controller.Shutdown)
            if status != rd.ResultCode.Succeeded or controller is None:
                raise RuntimeError("OpenCapture failed: " + str(status))

            server = Server(config)
            cleanup.callback(server.close)
            port = server.start()
            fields = ("protocol_version", "launch_id", "instance_id", "token", "capture_path",
                      "capture_mtime_ns", "capture_size", "allow_eval", "is_elevated")
            session = {key: config[key] for key in fields}
            session.update(pid=os.getpid(), port=port, rd_version=str(rd.GetVersionString()),
                           api_type=str(controller.GetAPIProperties().pipelineType),
                           started_at_unix=int(time.time()), state="ready")
            ctx = handlers.ReplayContext(rd, controller, cap, session, config["idle_timeout_s"])
            atomic_json(config["session_file"], session)
            published = True
            server.replay(handlers, ctx)
    except Exception as exc:
        _failure(config, exc, not published)
    raise SystemExit(0)


if __name__ == "__main__":
    bootstrap = read_bootstrap()
    sys.dont_write_bytecode = True
    # qrenderdoc supplies the script filename in the code object, but omits __file__.
    worker = sys._getframe().f_code.co_filename
    sys.path.insert(0, os.path.dirname(os.path.abspath(worker)))
    run_daemon_from_bootstrap(bootstrap)
