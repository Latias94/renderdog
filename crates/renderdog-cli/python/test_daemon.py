"""Run with python -m unittest discover -s crates/renderdog-cli/python -v."""

import ast
import json
import os
from pathlib import Path
import queue
import socket
import struct
import sys
import tempfile
import threading
import time
from types import SimpleNamespace as Obj
import unittest
from unittest.mock import MagicMock, Mock, call, patch

import renderdog_daemon as daemon
import renderdog_handlers as handlers
import trigger_capture


HERE = Path(__file__).resolve().parent
TEX = "ResourceId::50"
BUF = "ResourceId::71"
NULL = "ResourceId::0"


class SD:
    def __init__(self, name, kind, value):
        self.type = Obj(basetype="SDBasic." + kind)
        self.data = Obj(basic=Obj(u=value))
        self.name = name
        self.value = value

    def NumChildren(self):
        return len(self.value)

    def GetChild(self, i):
        return self.value[i]

    def AsInt(self):
        return self.value

    AsFloat = AsBool = AsResourceId = AsString = AsInt


def fake_rd():
    annotation = SD("root", "Struct", [SD("nara", "Struct", [
        SD("bindless", "Struct", [SD("slot", "UnsignedInteger", 7)])])])
    draw = Obj(eventId=2, customName="", GetName=lambda sf: "DrawIndexed", flags=1,
               children=[], outputs=[TEX, NULL], events=[Obj(eventId=2, annotations=annotation),
                                                        Obj(eventId=8, annotations=None)])
    marker = Obj(eventId=1, customName="Opaque", flags=4, children=[draw], events=[])
    present = Obj(eventId=3, customName="Present", flags=8, children=[], events=[])
    resources = [Obj(resourceId=TEX, name="Scene Color", type="Texture", annotations=annotation),
                 Obj(resourceId="ResourceId::51", name="Scene Color Old", type="Texture"),
                 Obj(resourceId=BUF, name="Indirect", type="Buffer")]
    textures = [Obj(resourceId=r.resourceId, format=Obj(Name=lambda: "RGBA16F"), width=80,
                    height=40, depth=1, mips=4, arraysize=3, msSamp=2) for r in resources[:2]]
    buffers = [Obj(resourceId=BUF, length=2**32)]
    cb = Obj(name="Materials", bufferBacked=True, byteSize=256)
    push = Obj(name="Push", bufferBacked=False, byteSize=16)
    reflection = Obj(constantBlocks=[cb, push], readOnlyResources=[Obj(name="albedo")],
                     readWriteResources=[], samplers=[])
    used = Obj(access=Obj(index=0, arrayElement=0), sampler=Obj(object="Sampler"),
               descriptor=Obj(resource=BUF, byteOffset=64, byteSize=256))
    pipe = Obj(GetOutputTargets=lambda: [Obj(resource=TEX), Obj(resource=NULL)],
               GetDepthTarget=lambda: Obj(resource=NULL), GetViewport=lambda i: Obj(width=80),
               GetScissor=lambda i: Obj(height=40), GetColorBlends=lambda: [],
               GetStencilFaces=lambda: (Obj(reference=1), Obj(reference=2)),
               GetRasterState=lambda: Obj(frontCCW=True), GetDepthTestState=lambda: Obj(depthWrites=True),
               GetVBuffers=lambda: [], GetIBuffer=lambda: Obj(resourceId=BUF),
               GetPrimitiveTopology=lambda: "TriangleList", GetGraphicsPipelineObject=lambda: "pso",
               GetComputePipelineObject=lambda: "compute", GetShader=lambda s: "ps" if s == 4 else NULL,
               GetShaderEntryPoint=lambda s: "main", GetShaderReflection=lambda s: reflection,
               GetConstantBlocks=lambda stage, only: [used], GetSamplers=lambda stage, only: [used],
               GetReadOnlyResources=lambda stage, only: [used], GetReadWriteResources=lambda s, only: [],
               GetShaderMessages=lambda: [Obj(stage="Pixel", message="debug")])
    matrix = Obj(type="Float", name="transform", members=[], rows=2, columns=2,
                 value=Obj(f32v=(1.0, 2.0, 3.0, 4.0)))
    variables = [Obj(name="params", type="Struct", members=[matrix], rows=1, columns=1)]
    pixel = Obj(floatValue=(1.0, 0.0, 0.5, 1.0), intValue=(-1, 0, 0, 1), uintValue=(1, 2, 3, 4))
    value = Obj(IsValid=lambda: True, col=pixel, depth=0.5, stencil=4)
    mod = Obj(eventId=2, Passed=lambda: False, directShaderWrite=False, primitiveID=5, fragIndex=3,
              depthTestFailed=True, preMod=value, shaderOut=Obj(IsValid=lambda: False), postMod=value)
    closed = []
    ctrl = Obj(GetRootActions=lambda: [marker, present], GetResources=lambda: resources,
               GetTextures=lambda: textures, GetBuffers=lambda: buffers, GetStructuredFile=lambda: "sf",
               GetAPIProperties=lambda: Obj(pipelineType="Vulkan"), SetFrameEvent=Mock(),
               GetPipelineState=lambda: pipe, GetCBufferVariableContents=Mock(return_value=variables),
               DisassembleShader=Mock(return_value="assembly"), PixelHistory=Mock(return_value=[mod]),
               PickPixel=Mock(return_value=pixel), GetBufferData=Mock(return_value=b""),
               SaveTexture=Mock(return_value=0), EnumerateCounters=lambda: [1, 2],
               DescribeCounter=lambda c: Obj(name="GPU Time" if c == 1 else "Samples", unit="unit",
                                             resultByteWidth=8, resultType="Float" if c == 1 else "UInt"),
               FetchCounters=lambda cs: [Obj(counter=c, eventId=2, value=Obj(d=0.01, u64=100)) for c in cs],
               Shutdown=lambda: closed.append("controller"))
    cap = Obj(OpenFile=Mock(return_value=0), LocalReplaySupport=lambda: True,
              OpenCapture=Mock(return_value=(0, ctrl)), Shutdown=lambda: closed.append("cap"))
    rd = Obj(ResultCode=Obj(Succeeded=0), GlobalEnvironment=Obj, ReplayOptions=Obj,
             OpenCaptureFile=lambda: cap, InitialiseReplay=Mock(), GetVersionString=lambda: "1.47",
             ShutdownReplay=lambda: closed.append("rd"), ActionFlags=Obj(Drawcall=1, Dispatch=2),
             ResourceId=Obj(Null=lambda: NULL), ShaderStage=Obj(Pixel=4, Vertex=0),
             Subresource=lambda *args: args, CompType=Obj(Typeless="Typeless"),
             TextureSave=lambda: Obj(slice=Obj(), sample=Obj()),
             FileType=Obj(PNG=1, DDS=2, HDR=3, EXR=4), closed=closed,
             TargetControlMessageType=Obj(NewCapture=1, Disconnected=2))
    return rd, cap, ctrl


class Handlers(unittest.TestCase):
    def setUp(self):
        self.rd, self.cap, self.ctrl = fake_rd()
        self.ctx = handlers.ReplayContext(self.rd, self.ctrl, self.cap,
                                          dict(instance_id="a", token="hidden", allow_eval=True))

    def rpc(self, method, **params):
        result = handlers.dispatch(self.ctx, method, params)
        json.dumps(result, allow_nan=False)
        return result

    def test_python38_and_protocol(self):
        for path in HERE.rglob("*.py"):
            ast.parse(path.read_text(encoding="utf-8"), str(path), feature_version=(3, 8))
        self.assertEqual(set(handlers.HANDLERS), set(
            "ping shutdown info passes actions state bindings shaders pixel_history pick buffer "
            "textures resources annotations save_rt save_tex counters eval".split()))

    def test_info_passes_actions_annotations(self):
        info = self.rpc("info")
        self.assertNotIn("token", info)
        self.assertEqual((info["draw_count"], info["dispatch_count"], info["resource_count"]), (1, 0, 3))
        self.assertEqual(self.rpc("passes")["passes"][0]["name"], "Opaque")
        key = "nara.bindless.slot"
        for expression in [key, key + "=7"]:
            row = self.rpc("actions", annotation=expression, marker="opa", only_draws=True)["actions"][0]
            self.assertEqual(row["event_id"], 2)
            self.assertEqual(handlers.flatten_annotations(row["annotations"]), {key: 7})
        self.assertEqual(self.rpc("actions", annotation=key + "=8")["count"], 0)
        self.assertEqual(self.rpc("actions", limit=1)["count"], 1)
        self.assertEqual(len(self.rpc("annotations", key=key)["annotations"]), 2)
        self.ctx.actions[1][0].events.pop(0)
        self.ctx.actions[1][0].events[-1].annotations = {"fallback": True}
        self.assertEqual(self.rpc("actions", annotation="fallback=true")["count"], 1)

    def test_sd_limits(self):
        values = [(-5, "SignedInteger"), (True, "Boolean"), (2.5, "Float"), (TEX, "Resource"),
                  (9, "Enum"), (10, "GPUAddress"), (1, "Buffer"), (None, "Null"), ("hello", "String")]
        tree = SD("obj", "Chunk", [SD("a", "Array", [SD("", k, v) for v, k in values])])
        self.assertEqual(handlers.sd_to_json(tree)["a"], [v for v, k in values])
        self.assertEqual(handlers.sd_to_json(tree, max_nodes=3), {"a": [-5]})
        self.assertEqual(handlers.sd_to_json(tree, max_depth=1), {"a": []})
        self.assertEqual(handlers.sd_to_json(tree, max_str_len=2)["a"][-1], "he")

    def test_state_and_cbuffers(self):
        result = self.rpc("state", eid=2)
        self.assertTrue(result["raster"]["front_ccw"])
        block, push = result["stages"]["Pixel"]["cbuffers"]
        matrix = block["variables"][0]["members"][0]
        self.assertEqual(matrix["value"], [[1, 2], [3, 4]])
        self.assertFalse(push["buffer_backed"])
        self.assertEqual(self.ctrl.GetCBufferVariableContents.call_args_list, [
            call("pso", "ps", 4, "main", 0, BUF, 64, 256), call("pso", "ps", 4, "main", 1, NULL, 0, 0)])
        for kind, field in handlers._VALUE_FIELDS.items():
            var = Obj(name="test", rows=1, columns=1, members=[], type=kind,
                      value=Obj(**{field: [0x3C00 if kind == "Half" else 1]}))
            self.assertEqual(handlers._variable(var)["value"], 1)
        var.type, var.value = "Half", Obj(f16v=[0.25])
        self.assertEqual(handlers._variable(var)["value"], 0.25)

    def test_bindings_shaders_force_event(self):
        row = self.rpc("bindings", stage="ps", event_id=2)["stages"]["Pixel"]
        self.assertEqual(row["srvs"][0]["name"], "albedo")
        self.assertEqual(row["samplers"][0]["resource_id"], "Sampler")
        sh = self.rpc("shaders", event_id=2, disassemble=True)
        self.assertEqual(sh["stages"]["Pixel"]["disassembly"], "assembly")
        self.assertEqual(self.ctrl.SetFrameEvent.call_args_list, [call(2, True)] * 2)

    def test_pick_history(self):
        result = self.rpc("pick", x=1, y=2, tex="50", mip=1, slice=2, sample=1)
        self.ctrl.PickPixel.assert_called_once_with(TEX, 1, 2, (1, 2, 1), "Typeless")
        self.assertEqual(result["rgba_f32"], [1, 0, 0.5, 1])
        self.assertEqual(result["rgba_i32"][0], -1)
        self.assertEqual(result["rgba_u32"][3], 4)
        row = self.rpc("pixel_history", x=1, y=2, rt_index=0)["history"][0]
        self.assertTrue(row["failures"]["depth_test_failed"])
        self.assertEqual(len(row["failures"]), 11)
        self.assertFalse(row["passed"])
        self.assertIsNone(row["shader_out"])
        self.assertEqual(row["post_mod"]["stencil"], 4)
        self.assertRaises(handlers.RpcError, self.rpc, "pick", x=80, y=1)

    def test_buffer_limits_before_read(self):
        read = self.ctrl.GetBufferData
        self.rpc("buffer", resource="71", offset=123)
        read.assert_called_once_with(BUF, 123, 65536)
        self.rpc("buffer", resource=BUF, length=2**35, max_bytes=2**31)
        read.assert_called_with(BUF, 0, 1048576)
        self.rpc("buffer", resource="Indir", offset=2**32 - 5, length=100)
        read.assert_called_with(BUF, 2**32 - 5, 5)
        read.reset_mock()
        for offset in (-1, 2**32 + 1):
            self.assertRaises(handlers.RpcError, self.rpc, "buffer", resource=BUF, offset=offset)
        self.rpc("buffer", resource=BUF, offset=2**32)
        self.rpc("buffer", resource=BUF, max_bytes=0)
        read.assert_not_called()

    def test_buffer_decoding(self):
        for fmt, layout, values, key, expected in [
                ("draw-indexed-indirect", "<IIIiI", (1, 2, 3, -77, 4), "vertexOffset", -77),
                ("draw-indirect", "<IIII", (1, 2, 3, 4), "firstInstance", 4),
                ("dispatch-indirect", "<III", (2, 4, 8), "groupCountZ", 8),
                ("f16", "<e", (0.25,), None, 0.25), ("f32", "<f", (0.5,), None, 0.5),
                ("u32", "<I", (2**32 - 1,), None, 2**32 - 1), ("i32", "<i", (-1,), None, -1)]:
            self.ctrl.GetBufferData.return_value = struct.pack(layout, *values)
            row = self.rpc("buffer", resource=BUF, format=fmt)["data"][0]
            self.assertEqual(row[key] if key else row, expected)
        self.assertEqual(self.rpc("buffer", resource=BUF)["data"], "ffffffff")

    def test_textures_resources_save_and_ambiguity(self):
        self.assertEqual(self.rpc("resources", kind="buffer")["resources"][0]["name"], "Indirect")
        self.assertEqual(len(self.rpc("textures", name="old")["textures"]), 1)
        with self.assertRaisesRegex(handlers.RpcError, "Scene Color Old") as error:
            self.rpc("save_tex", resource="Scene", path="a.png")
        self.assertEqual(error.exception.code, "invalid_params")
        self.assertEqual(self.rpc("save_rt", path="a.png", rt=0)["event_id"], 2)
        for ext in ["dds", "exr", "hdr", "png"]:
            self.rpc("save_tex", resource="Scene Color", slice=2, mip=1, sample=1, path="a." + ext)
            save, path = self.ctrl.SaveTexture.call_args[0]
            self.assertEqual((save.resourceId, save.slice.sliceIndex, save.sample.sampleIndex), (TEX, 2, 1))
            self.assertEqual(save.destType, getattr(self.rd.FileType, ext.upper()))
        self.ctx.actions[1][0].flags = 0
        self.assertEqual(self.rpc("save_rt", path="a.png")["event_id"], 3)
        self.ctrl.SaveTexture.return_value = 1
        self.assertRaises(handlers.RpcError, self.rpc, "save_rt", path="a.png")

    def test_counters_and_eval(self):
        self.assertEqual([r["value"] for r in self.rpc("counters")["counters"]], [0.01, 100])
        self.assertEqual(len(self.rpc("counters", counters=["samples"])["counters"]), 1)
        output = self.rpc("eval", event_id=2, code=(
            "print(rd.GetVersionString(), res_name('50'))\n"
            "assert pipe is controller.GetPipelineState() and cap.LocalReplaySupport()\n"
            "result = [structured_file, flatten_annotations(sd_to_json({'k': {'v': 3}})), float('nan')]"))
        self.assertEqual(output, {"stdout": "1.47 Scene Color\n", "result": ["sf", {"k.v": 3}, None]})
        stdout = sys.stdout
        self.assertRaises(handlers.RpcError, self.rpc, "eval", code="raise SystemExit(2)")
        self.assertIs(stdout, sys.stdout)
        cyclic = self.rpc("eval", code="result = []; result.extend([result, result])")
        self.assertEqual(cyclic["result"], [None, None])

    def test_error_codes(self):
        self.ctx.session["allow_eval"] = False
        for code, method, params in [
                ("invalid_params", "shaders", {"stage": "unknown"}),
                ("invalid_params", "bindings", {"only_used": 1}),
                ("not_found", "buffer", {"resource": "123"}),
                ("unsupported", "other", {}), ("eval_disabled", "eval", {"code": "pass"})]:
            with self.subTest(method=method), self.assertRaises(handlers.RpcError) as error:
                self.rpc(method, **params)
            self.assertEqual(error.exception.code, code)


class Daemon(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory(dir=str(HERE))
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.rd, self.cap, self.ctrl = fake_rd()
        self.cfg = dict(protocol_version=1, launch_id="launch", instance_id="current", token="secret!",
                        capture_path="example.rdc", capture_mtime_ns=1234, capture_size=999,
                        idle_timeout_s=3, is_elevated=False, allow_eval=False)
        for key, filename in (("session_file", "session.json"), ("owner_lock_file", "owner.lock"),
                              ("ready_error_file", "ready-error.json"), ("log_file", "daemon.log")):
            self.cfg[key] = str(self.root / filename)
        self.session = Path(self.cfg["session_file"])
        self.failure = Path(self.cfg["ready_error_file"])

    def run_daemon(self, config=None):
        with self.assertRaises(SystemExit) as exc:
            daemon.run_daemon_from_bootstrap(config or self.cfg, self.rd)
        self.assertEqual(exc.exception.code, 0)

    def test_bootstrap_unlinked_even_on_parse_failure(self):
        path = self.root / "bootstrap.json"
        with patch.dict(os.environ, RENDERDOG_BOOTSTRAP_FILE=str(path)):
            path.write_text(json.dumps(self.cfg), encoding="utf-8")
            self.assertEqual(daemon.read_bootstrap(), self.cfg)
            self.assertFalse(path.exists())
            path.write_text("{", encoding="utf-8")
            self.assertRaises(ValueError, daemon.read_bootstrap)
            self.assertFalse(path.exists())

    def test_startup_failure_cleanup_redaction(self):
        self.cap.OpenCapture.side_effect = RuntimeError("failed " + self.cfg["token"])
        self.run_daemon()
        failure = json.loads(self.failure.read_text())
        self.assertEqual(set(failure), {"launch_id", "instance_id", "error", "traceback"})
        self.assertIn("failed", failure["error"])
        self.assertNotIn(self.cfg["token"], self.failure.read_text() + Path(self.cfg["log_file"]).read_text())
        self.assertEqual(self.rd.closed, ["cap", "rd"])
        self.assertFalse(self.session.exists())
        self.assertFalse(list(self.root.glob("*.tmp")))
        with daemon.owner_lock(self.cfg["owner_lock_file"]):
            self.run_daemon()
        self.assertEqual(json.loads(self.failure.read_text())["error"], "session owner lock already held")
        self.rd.InitialiseReplay.assert_called_once()

    def test_atomic_publish_and_idle(self):
        self.cfg["idle_timeout_s"] = 0
        published = []
        replace = os.replace

        def record(source, dest):
            tmp = Path(source)
            published.append((tmp.parent, tmp.suffix, json.loads(tmp.read_text()), tmp.stat().st_mode))
            replace(source, dest)

        with patch.object(os, "replace", side_effect=record):
            self.run_daemon()
        self.assertFalse(self.failure.exists())
        self.assertFalse(self.session.exists())
        self.assertEqual(self.rd.closed, ["controller", "cap", "rd"])
        parent, suffix, meta, mode = published[0]
        self.assertEqual((parent, suffix, meta["state"]), (self.root, ".tmp", "ready"))
        self.assertEqual(set(meta), set("protocol_version launch_id instance_id pid port token capture_path "
                                        "capture_mtime_ns capture_size rd_version api_type allow_eval "
                                        "is_elevated started_at_unix state".split()))
        self.assertGreater(meta["port"], 0)
        if os.name != "nt":
            self.assertEqual(mode & 0o777, 0o600)

    def test_startup_stages(self):
        for stage, closed in [("OpenFile", ["cap", "rd"]), ("LocalReplaySupport", ["cap", "rd"]),
                              ("GetStructuredFile", ["controller", "cap", "rd"])]:
            with self.subTest(stage=stage):
                self.rd, self.cap, self.ctrl = fake_rd()
                obj = self.ctrl if stage == "GetStructuredFile" else self.cap
                with patch.object(obj, stage, side_effect=RuntimeError(stage)):
                    self.run_daemon()
                self.assertEqual(json.loads(self.failure.read_text())["error"], stage)
                self.assertEqual(self.rd.closed, closed)
                self.assertFalse(self.session.exists())
                self.failure.unlink()

    def test_acceptor_rejects_ninth_connection(self):
        server = daemon.Server(self.cfg)
        self.addCleanup(server.close)
        self.assertEqual(server.requests.maxsize, 16)
        for _ in range(8):
            self.assertTrue(server.slots.acquire(False))
        conn = Mock()
        with patch.object(server, "sock") as sock:
            sock.accept.side_effect = [(conn, None), OSError()]
            server._accept()
        conn.close.assert_called_once()
        conn.recv.assert_not_called()
        self.assertEqual(server.clients, [])

    @unittest.skipUnless(os.name == "nt", "Windows replacement retry")
    def test_replace_retry(self):
        with patch.object(os, "replace", side_effect=PermissionError) as replace:
            self.assertRaises(PermissionError, daemon.atomic_json, self.session, {})
        self.assertEqual(replace.call_count, 10)
        self.assertFalse(list(self.root.glob("*.tmp")))

    def frame(self, method="ping", **kwargs):
        req = dict(id=42, method=method, token=self.cfg["token"])
        req.update(kwargs)
        return json.dumps(req).encode("utf-8") + b"\n"

    def test_pre_queue_checks_and_deadline(self):
        requests = queue.Queue(maxsize=1)
        conn = MagicMock()
        for data, code in [(self.frame(token="bad"), "unauthorized"),
                           (self.frame(instance_id="old"), "instance_mismatch"),
                           (self.frame("eval"), "eval_disabled"),
                           (self.frame(id=-1), "invalid_request"), (b"{]\n", "invalid_request")]:
            conn.recv.return_value = data
            self.assertEqual(daemon._request(conn, self.cfg, requests)["error_code"], code)
            self.assertTrue(requests.empty())
        requests.put(None)
        conn.recv.return_value = self.frame()
        self.assertEqual(daemon._request(conn, self.cfg, requests)["error_code"], "busy")
        conn.recv.return_value = b"GET / HTTP/1.1"
        self.assertIsNone(daemon._request(conn, self.cfg, requests))
        conn.recv.return_value = b"{" * 65536
        self.assertEqual(daemon._request(conn, self.cfg, requests)["error_code"], "invalid_request")
        conn.recv.side_effect = [b"{", b'"']
        with patch.object(time, "monotonic", side_effect=[0, 0, 4, 5.1]):
            self.assertIsNone(daemon._read_frame(conn))
        self.assertEqual(conn.settimeout.call_args_list[-2:], [call(5.0), call(1.0)])

    def test_replay_queue_main_thread_and_new_generation(self):
        self.cfg["allow_eval"] = True
        original = daemon.Server.replay
        errors = []
        responses = []
        client = None

        def run_client(server):
            try:
                self.assertEqual(json.loads(self.session.read_text())["state"], "ready")
                self.run_daemon(dict(self.cfg, instance_id="loser", launch_id="second"))
                self.assertEqual(json.loads(self.failure.read_text())["error"],
                                 "session owner lock already held")
                daemon.atomic_json(self.session, {"instance_id": "newer"})
                code = "import threading\nprint('ok')\nresult=threading.get_ident()"
                for data in (self.frame(), self.frame("eval", params={"code": code}),
                             self.frame("unknown"), self.frame("shutdown")):
                    conn = MagicMock()
                    conn.recv.return_value = data
                    self.assertTrue(server.slots.acquire(False))
                    daemon._serve_client(conn, server.config, server.requests, server.slots)
                    conn.settimeout.assert_called_with(10.0)
                    wire = conn.sendall.call_args[0][0]
                    self.assertTrue(wire.endswith(b"\n"))
                    responses.append(json.loads(wire))
            except BaseException as exc:
                errors.append(exc)
                server.stop.set()

        def replay(server, module, ctx):
            nonlocal client
            client = threading.Thread(target=run_client, args=(server,), daemon=True)
            client.start()
            original(server, module, ctx)

        with patch.object(daemon.Server, "replay", replay):
            self.run_daemon()
        self.assertIsNotNone(client)
        client.join(2)
        if errors:
            raise errors[0]
        ping, evaluation, unknown, shutdown = responses
        self.assertEqual(ping["id"], 42)
        self.assertNotIn("token", ping["result"])
        self.assertIn("idle_remaining_s", ping["result"])
        self.assertEqual(evaluation["result"], {"stdout": "ok\n", "result": threading.get_ident()})
        self.assertEqual(unknown["error_code"], "unsupported")
        self.assertEqual(shutdown["result"], {"instance_id": "current", "stopping": True})
        self.assertEqual(json.loads(self.session.read_text()), {"instance_id": "newer"})
        self.assertEqual(self.rd.closed, ["controller", "cap", "rd"])

    def _tcp_session(self, allow_eval):
        self.cfg.update(allow_eval=allow_eval, idle_timeout_s=12)
        errors = []
        ready = threading.Event()
        start = daemon.Server.start
        servers = []

        def start_server(server):
            port = start(server)
            servers.append(server)
            ready.set()
            return port

        def client():
            try:
                self.assertTrue(ready.wait(3))
                deadline = time.monotonic() + 3
                while not self.session.exists() and time.monotonic() < deadline:
                    time.sleep(0.01)
                addr = ("127.0.0.1", json.loads(self.session.read_text())["port"])

                def exchange(data, timeout=2):
                    with socket.create_connection(addr, timeout=timeout) as sock:
                        sock.sendall(data)
                        with sock.makefile("rb") as stream:
                            line = stream.readline()
                        return json.loads(line) if line else None

                self.assertTrue(exchange(self.frame())["ok"])
                self.assertEqual(exchange(self.frame(token="bad"))["error_code"], "unauthorized")
                self.assertEqual(exchange(self.frame(instance_id="old"))["error_code"], "instance_mismatch")
                self.assertIsNone(exchange(b"GET / HTTP/1.1\r\n"))
                result = exchange(self.frame("eval", params={"code": "result=7"}))
                if allow_eval:
                    self.assertEqual(result["result"]["result"], 7)
                else:
                    self.assertEqual(result["error_code"], "eval_disabled")
                    with socket.create_connection(addr, timeout=8) as slow:
                        begin = time.monotonic()
                        slow.sendall(b'{"id":')
                        self.assertTrue(exchange(self.frame())["ok"])
                        self.assertEqual(slow.recv(1), b"")
                        self.assertGreaterEqual(time.monotonic() - begin, 4.8)
                daemon.atomic_json(self.session, {"instance_id": "new"})
                self.assertTrue(exchange(self.frame("shutdown"))["result"]["stopping"])
            except BaseException as exc:
                errors.append(exc)
                if servers:
                    servers[0].stop.set()

        thread = threading.Thread(target=client, daemon=True)
        thread.start()
        with patch.object(daemon.Server, "start", start_server):
            self.run_daemon()
        thread.join(3)
        self.assertFalse(thread.is_alive())
        if errors:
            raise errors[0]
        self.assertEqual(json.loads(self.session.read_text())["instance_id"], "new")
        self.assertEqual(self.rd.closed, ["controller", "cap", "rd"])

    def test_real_tcp(self):
        # Probe a separate listener so daemon errors can never cause a skip.
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
            probe.bind(("127.0.0.1", 0))
            probe.listen(1)
            try:
                socket.create_connection(probe.getsockname(), timeout=2).close()
            except PermissionError as exc:
                self.skipTest("OS denied loopback TCP: {}".format(exc))
        self._tcp_session(False)
        self.rd, self.cap, self.ctrl = fake_rd()
        self.session.unlink()
        self._tcp_session(True)

    def test_target_control(self):
        req = dict(host="localhost", target_ident=25, num_frames=2, timeout_s=1)
        request, response = self.root / "req.json", self.root / "resp.json"
        target = Mock()
        self.rd.CreateTargetControl = Mock(return_value=target)
        new = Obj(type=1, newCapture=Obj(path="a.rdc", frameNumber=13, api="Vulkan"))
        with patch.dict(os.environ, RENDERDOG_CAPTURE_REQ=str(request), RENDERDOG_CAPTURE_RESP=str(response)), \
                patch.dict(sys.modules, renderdoc=self.rd):
            for timeout, messages, expected in [(1, [None, new], None), (1, [Obj(type=2)], "disconnected"),
                                                (0, [], "Timed out")]:
                request.write_text(json.dumps(dict(req, timeout_s=timeout)))
                target.ReceiveMessage.side_effect = messages
                trigger_capture.main()
                result = json.loads(response.read_text())
                if expected:
                    self.assertFalse(result["ok"])
                    self.assertIn(expected, result["error"])
                else:
                    self.assertEqual(result, dict(ok=True, capture_path="a.rdc", frame_number=13, api="Vulkan"))
        self.rd.CreateTargetControl.assert_called_with("localhost", 25, "renderdog", True)
        target.TriggerCapture.assert_called_with(2)
        target.ReceiveMessage.assert_called_with(None)
        self.assertEqual(target.Shutdown.call_count, 3)
        self.assertEqual(self.rd.closed, ["rd"] * 3)


if __name__ == "__main__":
    unittest.main()
