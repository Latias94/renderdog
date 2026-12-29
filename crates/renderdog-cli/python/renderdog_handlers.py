"""RenderDoc replay handlers. All functions run on the replay thread."""

import contextlib
import io
import json
import math
import os
import re
import struct
import time


STAGES = ("Vertex", "Hull", "Domain", "Geometry", "Pixel", "Compute", "Task", "Mesh",
          "RayGen", "Intersection", "AnyHit", "ClosestHit", "Miss", "Callable")
STAGE_ALIASES = dict(zip(("vs", "hs", "ds", "gs", "ps", "cs", "as", "ms"), STAGES))
STAGE_ALIASES.update(fs="Pixel", fragment="Pixel")


class RpcError(Exception):
    def __init__(self, code, message):
        super().__init__(message)
        self.code = code


def invalid(message):
    raise RpcError("invalid_params", message)


def uint(p, key, default=None, maximum=0xFFFFFFFF):
    value = p.get(key)
    if value is None:
        value = default
    if type(value) is not int or not 0 <= value <= maximum:
        invalid("Expected {} in [0, {}]".format(key, maximum))
    return value


def enum_name(value):
    return str(getattr(value, "name", value)).split(".")[-1]


def safe_json(value, ancestors=()):
    """Detach SWIG objects and keep NaN/Inf and cyclic eval results off the wire."""
    if isinstance(value, float) and not math.isfinite(value):
        return None
    if value is None or isinstance(value, (str, int, float, bool)):
        return value
    if isinstance(value, (dict, list, tuple, set)):
        if len(ancestors) >= 32 or id(value) in ancestors:
            return None
        ancestors += (id(value),)
        if isinstance(value, dict):
            return {str(k): safe_json(v, ancestors) for k, v in value.items()}
        return [safe_json(v, ancestors) for v in value]
    if isinstance(value, (bytes, bytearray)):
        return value.hex()
    return str(value)


def sd_to_json(obj, max_depth=8, max_nodes=2048, max_str_len=4096):
    """Convert structured data, limiting traversal even for very wide arrays."""
    remaining = max_nodes

    def visit(node, depth):
        nonlocal remaining
        if remaining <= 0 or depth > max_depth:
            return None
        remaining -= 1
        if node is None or isinstance(node, (int, float, bool)):
            return safe_json(node)
        if isinstance(node, str):
            return node[:max_str_len]
        kind = enum_name(getattr(getattr(node, "type", None), "basetype", None))
        if isinstance(node, (dict, list, tuple)) or kind in ("Struct", "Chunk", "Array"):
            array = isinstance(node, (list, tuple)) or kind == "Array"
            out = [] if array else {}
            if depth >= max_depth:
                return out
            if isinstance(node, dict):
                items = node.items()
            elif isinstance(node, (list, tuple)):
                items = enumerate(node)
            else:
                items = ((None, node.GetChild(i)) for i in range(node.NumChildren()))
            for key, child in items:
                if array:
                    out.append(visit(child, depth + 1))
                else:
                    name = child.name if key is None else key
                    out[str(name)[:max_str_len]] = visit(child, depth + 1)
                if remaining <= 0:
                    break
            return out
        if kind == "Null":
            return None
        if kind == "Resource":
            return str(node.AsResourceId())[:max_str_len]
        if kind == "String":
            return node.AsString()[:max_str_len]
        if kind == "Float":
            return safe_json(float(node.AsFloat()))
        if kind == "Boolean":
            return bool(node.AsBool() if hasattr(node, "AsBool") else node.AsInt())
        if kind == "SignedInteger":
            return int(node.AsInt())
        if kind in ("UnsignedInteger", "Enum", "GPUAddress", "Buffer"):
            number = node.data.basic.u if hasattr(node, "data") else node.AsInt()
            return int(number) & 0xFFFFFFFFFFFFFFFF
        return str(node)[:max_str_len]

    return visit(obj, 0)


def flatten_annotations(tree):
    out = {}

    def walk(value, path):
        if isinstance(value, dict):
            for key, child in value.items():
                walk(child, path + [str(key)])
        elif path:
            out[".".join(path)] = value

    walk(tree, [])
    return out


def _annotations(obj):
    data = getattr(obj, "annotations", None)
    return sd_to_json(data) or {}


def _command(action):
    events = getattr(action, "events", ())
    if not events:
        return {}
    event = next((ev for ev in events if ev.eventId == action.eventId), events[-1])
    return _annotations(event)


def _matches(tree, expression):
    if not expression:
        return True
    key, equals, value = expression.partition("=")
    flat = flatten_annotations(tree)
    if key not in flat:
        return False
    return not equals or value in (str(flat[key]), json.dumps(flat[key], separators=(",", ":")))


def _number(rid):
    return str(rid).split("::")[-1]


class ReplayContext:
    def __init__(self, rd, controller, cap, session, idle_timeout_s=900):
        self.rd = rd
        self.controller = controller
        self.cap = cap
        self.session = {k: v for k, v in session.items() if k != "token"}
        self.idle_timeout_s = idle_timeout_s
        self.started = self.last_active = time.monotonic()
        self.structured_file = controller.GetStructuredFile()
        self._resources = None
        self._actions = None

    @property
    def resources(self):
        if self._resources is None:
            self._resources = {_number(r.resourceId): r for r in self.controller.GetResources()}
        return self._resources

    def res_name(self, rid):
        return str(getattr(self.resources.get(_number(rid)), "name", ""))

    def resolve(self, query, descriptions):
        if not isinstance(query, (int, str)) or isinstance(query, bool) or not str(query).strip():
            invalid("Missing resource ID or name")
        text = str(query).strip()
        if re.fullmatch(r"(?:ResourceId::)?[0-9]+", text):
            matches = [d for d in descriptions if _number(d.resourceId) == _number(text)]
        else:
            matches = [d for d in descriptions if text == self.res_name(d.resourceId)]
            if not matches:
                matches = [d for d in descriptions
                           if text.casefold() in self.res_name(d.resourceId).casefold()]
        if not matches:
            raise RpcError("not_found", "Resource not found: " + text)
        if len(matches) > 1:
            choices = ["{} ({})".format(self.res_name(d.resourceId), d.resourceId) for d in matches]
            invalid("Ambiguous resource {}: {}".format(text, ", ".join(choices)))
        return matches[0]

    def is_draw(self, action):
        return any(action.flags & getattr(self.rd.ActionFlags, key, 0)
                   for key in ("Drawcall", "Dispatch", "MeshDispatch", "DispatchRay"))

    @property
    def actions(self):
        if self._actions is None:
            rows = []
            stack = [(a, []) for a in reversed(self.controller.GetRootActions())]
            while stack:
                action, markers = stack.pop()
                name = action.customName or action.GetName(self.structured_file)
                rows.append((action, name, markers))
                if action.children:
                    parents = markers + [name]
                    stack.extend((child, parents) for child in reversed(action.children))
            self._actions = rows
        return self._actions

    def select(self, p):
        if p.get("event_id") is None:
            eid = max((a.eventId for a, _, _ in self.actions if self.is_draw(a)), default=None)
            if eid is None:
                eid = max((a.eventId for a, _, _ in self.actions), default=0)
        else:
            eid = uint(p, "event_id")
        self.controller.SetFrameEvent(eid, True)
        return eid


def ping(ctx, p):
    now = time.monotonic()
    return dict(ctx.session, uptime_s=now - ctx.started,
                idle_remaining_s=max(0, ctx.idle_timeout_s - (now - ctx.last_active)))


def shutdown(ctx, p):
    return {"stopping": True, "instance_id": ctx.session["instance_id"]}


def info(ctx, p):
    flags = ctx.rd.ActionFlags
    dispatch_mask = flags.Dispatch | getattr(flags, "DispatchRay", 0)
    draw_mask = flags.Drawcall | getattr(flags, "MeshDispatch", 0)
    return dict(ctx.session, action_count=len(ctx.actions),
                draw_count=sum(bool(a.flags & draw_mask) for a, _, _ in ctx.actions),
                dispatch_count=sum(bool(a.flags & dispatch_mask) for a, _, _ in ctx.actions),
                resource_count=len(ctx.resources), texture_count=len(ctx.controller.GetTextures()),
                buffer_count=len(ctx.controller.GetBuffers()))


def passes(ctx, p):
    """Group consecutive draws by marker path and attachments, honoring pass boundaries."""
    groups = []
    boundary = True
    for a, name, markers in ctx.actions:
        if a.flags & getattr(ctx.rd.ActionFlags, "PassBoundary", 0):
            boundary = True
        if not ctx.is_draw(a):
            continue
        outputs = [str(r) for r in getattr(a, "outputs", ()) if r != ctx.rd.ResourceId.Null()]
        depth = str(getattr(a, "depthOut", ctx.rd.ResourceId.Null()))
        path = "/".join(markers)
        if (boundary or path != groups[-1]["name"] or outputs != groups[-1]["outputs"]
                or depth != groups[-1]["depth_target"]):
            groups.append(dict(name=path, first_event_id=a.eventId, outputs=outputs,
                               depth_target=depth, draw_count=0))
            boundary = False
        groups[-1].update(last_event_id=a.eventId, draw_count=groups[-1]["draw_count"] + 1)
    return {"passes": groups}


def _contains(text, pattern):
    return not pattern or pattern.casefold() in text.casefold()


def actions(ctx, p):
    rows = []
    limit = uint(p, "limit", 0xFFFFFFFF)
    for a, name, markers in ctx.actions:
        if len(rows) >= limit:
            break
        if p.get("only_draws") and not ctx.is_draw(a):
            continue
        if not _contains(name, p.get("name")) or not _contains("/".join(markers), p.get("marker")):
            continue
        tree = _command(a)
        if _matches(tree, p.get("annotation")):
            rows.append(dict(event_id=a.eventId, name=name, flags=str(a.flags), markers=markers,
                             is_draw=ctx.is_draw(a), annotations=tree,
                             num_indices=getattr(a, "numIndices", 0),
                             num_instances=getattr(a, "numInstances", 0)))
    return {"actions": rows, "count": len(rows)}


def annotations(ctx, p):
    rows = []
    key = p.get("key") or p.get("annotation")
    for a, name, _ in ctx.actions:
        tree = _command(a)
        if tree and _matches(tree, key):
            rows.append(dict(event_id=a.eventId, name=name, annotations=tree))
    for res in ctx.resources.values():
        tree = _annotations(res)
        if tree and _matches(tree, key):
            rows.append(dict(resource_id=str(res.resourceId), name=res.name, annotations=tree))
    return {"annotations": rows}


def resources(ctx, p):
    rows = []
    for r in ctx.resources.values():
        kind = enum_name(r.type)
        if _contains(r.name, p.get("name")) and _contains(kind, p.get("kind")):
            tree = _annotations(r)
            if _matches(tree, p.get("annotation")):
                rows.append(dict(resource_id=str(r.resourceId), name=r.name, kind=kind, annotations=tree))
    return {"resources": rows}


def _texture_info(ctx, tex):
    return dict(resource_id=str(tex.resourceId), name=ctx.res_name(tex.resourceId),
                format=tex.format.Name(), width=tex.width, height=tex.height, depth=tex.depth,
                mips=tex.mips, array_size=tex.arraysize, samples=tex.msSamp)


def textures(ctx, p):
    return {"textures": [_texture_info(ctx, t) for t in ctx.controller.GetTextures()
                         if _contains(ctx.res_name(t.resourceId), p.get("name"))]}


_VALUE_FIELDS = {
    "Float": "f32v", "Double": "f64v", "Half": "f16v", "Bool": "u32v",
    "SInt": "s32v", "SShort": "s16v", "SByte": "s8v", "SLong": "s64v",
    "UInt": "u32v", "UShort": "u16v", "UByte": "u8v", "ULong": "u64v",
}


def _variable(var):
    kind = enum_name(var.type)
    rows, cols = var.rows, var.columns
    out = dict(name=var.name, type=kind, rows=rows, columns=cols)
    if var.members:
        out["members"] = [_variable(m) for m in var.members]
    elif kind in _VALUE_FIELDS:
        values = list(getattr(var.value, _VALUE_FIELDS[kind])[:rows * cols])
        if kind == "Half":
            # v1.47 returns floats even though the generated stubs describe raw bits.
            values = [v if isinstance(v, float) else struct.unpack("<e", struct.pack("<H", v))[0]
                      for v in values]
        elif kind == "Bool":
            values = [bool(v) for v in values]
        if rows > 1 and cols > 1:
            values = [values[i:i + cols] for i in range(0, len(values), cols)]
        out["value"] = values[0] if len(values) == 1 else values
    return out


def _fields(obj, names):
    result = {}
    for key in names.split():
        if hasattr(obj, key):
            value = getattr(obj, key)
            name = re.sub(r"(?<=[a-z])(?=[A-Z])", "_", key).lower()
            result[name] = value if type(value) in (bool, int, float, str) else str(value)
    return result


def _pipeline(pipe, name):
    if name == "Compute":
        return pipe.GetComputePipelineObject()
    return pipe.GetGraphicsPipelineObject()


def _stages(ctx, pipe, p):
    requested = (p.get("stage") or "").casefold()
    requested = STAGE_ALIASES.get(requested, requested).casefold()
    if requested and requested not in [s.casefold() for s in STAGES]:
        invalid("Unknown shader stage: " + requested)
    for name in STAGES:
        stage = getattr(ctx.rd.ShaderStage, name, None)
        if stage is None or (requested and name.casefold() != requested):
            continue
        shader = pipe.GetShader(stage)
        if shader != ctx.rd.ResourceId.Null():
            yield name, stage, shader, pipe.GetShaderEntryPoint(stage), pipe.GetShaderReflection(stage)


def _binding(ctx, used, sampler=False):
    item = used.sampler if sampler else used.descriptor
    rid = item.object if sampler else item.resource
    row = _fields(item, "type byteOffset byteSize firstMip firstSlice addressU addressV addressW")
    row.update(resource_id=str(rid), resource_name=ctx.res_name(rid), slot=used.access.index,
               array_element=getattr(used.access, "arrayElement", 0))
    return row


def _blocks(ctx, pipe, shader_info, only_used, decode):
    name, stage, shader, entry, reflection = shader_info
    bound = {}
    for used in pipe.GetConstantBlocks(stage, only_used):
        bound.setdefault(used.access.index, []).append(used)
    blocks = []
    for i, cb in enumerate(getattr(reflection, "constantBlocks", ())):
        if only_used and i not in bound and cb.bufferBacked:
            continue
        for used in bound.get(i, [None]):
            rid, offset, size = ctx.rd.ResourceId.Null(), 0, 0
            if cb.bufferBacked and used is not None:
                desc = used.descriptor
                rid, offset, size = desc.resource, desc.byteOffset, desc.byteSize
            row = dict(slot=i, name=cb.name, buffer_backed=cb.bufferBacked, size=cb.byteSize,
                       resource_id=str(rid), resource_name=ctx.res_name(rid), byte_offset=offset,
                       byte_size=size, array_element=getattr(getattr(used, "access", None), "arrayElement", 0))
            if decode and (not cb.bufferBacked or rid != ctx.rd.ResourceId.Null()):
                variables = ctx.controller.GetCBufferVariableContents(
                    _pipeline(pipe, name), shader, stage, entry, i, rid, offset, size)
                row["variables"] = [_variable(v) for v in variables]
            blocks.append(row)
    return blocks


def _outputs(ctx, pipe):
    def target(desc):
        if desc.resource == ctx.rd.ResourceId.Null():
            return None
        return dict(resource_id=str(desc.resource), name=ctx.res_name(desc.resource),
                    **_fields(desc, "firstMip firstSlice numMips numSlices"))

    return dict(render_targets=[target(t) for t in pipe.GetOutputTargets()],
                depth_target=target(pipe.GetDepthTarget()))


def _blend(blend):
    row = _fields(blend, "enabled writeMask logicOperationEnabled logicOperation")
    for key, eq in (("color", blend.colorBlend), ("alpha", blend.alphaBlend)):
        row[key] = _fields(eq, "source destination operation")
    return row


def state(ctx, p):
    eid = ctx.select(p)
    pipe = ctx.controller.GetPipelineState()
    index = uint(p, "viewport_index", 0)
    stencil = "function failOperation passOperation depthFailOperation compareMask writeMask reference"
    buf = "resourceId byteOffset byteSize byteStride"
    stages = {}
    for shader in _stages(ctx, pipe, p):
        stages[shader[0]] = dict(resource_id=str(shader[2]), entry_point=shader[3],
                                 cbuffers=_blocks(ctx, pipe, shader, False, True))
    return dict(event_id=eid, stages=stages, topology=str(pipe.GetPrimitiveTopology()),
                graphics_pipeline=str(pipe.GetGraphicsPipelineObject()),
                compute_pipeline=str(pipe.GetComputePipelineObject()),
                viewport=_fields(pipe.GetViewport(index), "enabled x y width height minDepth maxDepth"),
                scissor=_fields(pipe.GetScissor(index), "enabled x y width height"),
                raster=_fields(pipe.GetRasterState(), "fillMode cullMode frontCCW"),
                depth=_fields(pipe.GetDepthTestState(), "depthFunction depthBounds minDepthBounds "
                                                       "maxDepthBounds depthEnable depthWrites"),
                stencil=[_fields(face, stencil) for face in pipe.GetStencilFaces()],
                blends=[_blend(b) for b in pipe.GetColorBlends()],
                vertex_buffers=[_fields(v, buf) for v in pipe.GetVBuffers()],
                index_buffer=_fields(pipe.GetIBuffer(), buf), **_outputs(ctx, pipe))


def _used_descriptor(ctx, used):
    access = getattr(used, "access", None)
    desc = getattr(used, "descriptor", None)
    rid = getattr(desc, "resource", ctx.rd.ResourceId.Null()) if desc is not None else ctx.rd.ResourceId.Null()
    row = _fields(desc, "type byteOffset byteSize firstMip firstSlice elementByteSize bufferStructCount") if desc is not None else {}
    row.update(
        stage=enum_name(getattr(access, "stage", "")) if access is not None else "",
        access_type=enum_name(getattr(access, "type", "")) if access is not None else "",
        descriptor_store=str(getattr(access, "descriptorStore", ctx.rd.ResourceId.Null())) if access is not None else str(ctx.rd.ResourceId.Null()),
        index=getattr(access, "index", 0) if access is not None else 0,
        array_element=getattr(access, "arrayElement", 0) if access is not None else 0,
        statically_unused=bool(getattr(access, "staticallyUnused", False)) if access is not None else False,
        resource_id=str(rid),
        resource_name=ctx.res_name(rid),
    )
    return row


def bindings(ctx, p):
    eid = ctx.select(p)
    pipe = ctx.controller.GetPipelineState()
    only_used = p.get("only_used", True)
    stages = {}
    for shader in _stages(ctx, pipe, p):
        name, stage, _, _, reflection = shader
        row = dict(cbuffers=_blocks(ctx, pipe, shader, only_used, False))
        for key, attr, getter in (("srvs", "readOnlyResources", pipe.GetReadOnlyResources),
                                  ("uavs", "readWriteResources", pipe.GetReadWriteResources),
                                  ("samplers", "samplers", pipe.GetSamplers)):
            names = getattr(reflection, attr, ())
            entries = []
            for used in getter(stage, only_used):
                binding = _binding(ctx, used, key == "samplers")
                i = binding["slot"]
                if 0 <= i < len(names):
                    binding["name"] = names[i].name
                entries.append(binding)
            row[key] = entries
        stages[name] = row
    used_descriptors = None
    if hasattr(pipe, "GetAllUsedDescriptors"):
        requested = (p.get("stage") or "").casefold()
        requested = STAGE_ALIASES.get(requested, requested).casefold()
        entries = [_used_descriptor(ctx, u) for u in pipe.GetAllUsedDescriptors(only_used)]
        if requested:
            entries = [e for e in entries if e["stage"].casefold() == requested]
        used_descriptors = entries
    return dict(event_id=eid, stages=stages, used_descriptors=used_descriptors, **_outputs(ctx, pipe))


def shaders(ctx, p):
    eid = ctx.select(p)
    pipe = ctx.controller.GetPipelineState()
    stages = {}
    for name, stage, shader, entry, refl in _stages(ctx, pipe, p):
        row = dict(resource_id=str(shader), name=ctx.res_name(shader), entry_point=entry)
        if refl is not None:
            row.update(_fields(refl, "encoding debugInfoSource"))
            if p.get("disassemble"):
                row["disassembly"] = ctx.controller.DisassembleShader(
                    _pipeline(pipe, name), refl, p.get("target", ""))
        stages[name] = row
    messages = [_fields(m, "stage message disassemblyLine") for m in pipe.GetShaderMessages()]
    return dict(event_id=eid, stages=stages, messages=messages)


def _texture(ctx, p, require_resource=False):
    query = p.get("texture", p.get("resource"))
    if query is None and not require_resource:
        index = uint(p, "rt_index", 0)
        targets = ctx.controller.GetPipelineState().GetOutputTargets()
        if index >= len(targets) or targets[index].resource == ctx.rd.ResourceId.Null():
            invalid("No render target at index {}".format(index))
        query = str(targets[index].resource)
    return ctx.resolve(query, ctx.controller.GetTextures())


def _subresource(tex, p):
    mip = uint(p, "mip", 0, tex.mips - 1)
    slices = max(tex.arraysize, tex.depth >> mip, 1)
    return mip, uint(p, "slice", 0, slices - 1), uint(p, "sample", 0, max(tex.msSamp, 1) - 1)


def _pixel(ctx, p, function):
    eid = ctx.select(p)
    tex = _texture(ctx, p)
    mip, layer, sample = _subresource(tex, p)
    x = uint(p, "x", maximum=max(1, tex.width >> mip) - 1)
    y = uint(p, "y", maximum=max(1, tex.height >> mip) - 1)
    sub = ctx.rd.Subresource(mip, layer, sample)
    data = function(tex.resourceId, x, y, sub, ctx.rd.CompType.Typeless)
    return dict(event_id=eid, x=x, y=y, **_texture_info(ctx, tex)), data


def pick(ctx, p):
    result, value = _pixel(ctx, p, ctx.controller.PickPixel)
    result.update(rgba_f32=list(value.floatValue), rgba_i32=list(value.intValue),
                  rgba_u32=list(value.uintValue))
    return result


_FAILURES = {
    "depth_test_failed": "depthTestFailed", "stencil_test_failed": "stencilTestFailed",
    "scissor_clipped": "scissorClipped", "backface_culled": "backfaceCulled",
    "shader_discarded": "shaderDiscarded", "view_clipped": "viewClipped",
    "depth_clipped": "depthClipped", "depth_bounds_failed": "depthBoundsFailed",
    "sample_masked": "sampleMasked", "predication_skipped": "predicationSkipped",
    "unbound_ps": "unboundPS",
}


def _mod(value):
    if not value.IsValid():
        return None
    return dict(color=list(value.col.floatValue), depth=value.depth, stencil=value.stencil)


def pixel_history(ctx, p):
    result, mods = _pixel(ctx, p, ctx.controller.PixelHistory)
    rows = []
    for m in mods:
        flags = {key: bool(getattr(m, attr, False)) for key, attr in _FAILURES.items()}
        rows.append(dict(event_id=m.eventId, primitive_id=m.primitiveID, frag_index=m.fragIndex,
                         passed=m.Passed(), direct_shader_write=m.directShaderWrite, failures=flags,
                         pre_mod=_mod(m.preMod), shader_out=_mod(m.shaderOut), post_mod=_mod(m.postMod)))
    result["history"] = rows
    return result


_FORMATS = {
    "u32": ("<I", None), "i32": ("<i", None), "f32": ("<f", None), "f16": ("<e", None),
    "draw-indirect": ("<IIII", ("vertexCount", "instanceCount", "firstVertex", "firstInstance")),
    "draw-indexed-indirect": ("<IIIiI", ("indexCount", "instanceCount", "firstIndex",
                                        "vertexOffset", "firstInstance")),
    "dispatch-indirect": ("<III", ("groupCountX", "groupCountY", "groupCountZ")),
}


def buffer(ctx, p):
    fmt = p.get("format", "hex")
    if fmt != "hex" and fmt not in _FORMATS:
        invalid("Unknown buffer format: " + str(fmt))
    desc = ctx.resolve(p.get("resource", p.get("buffer")), ctx.controller.GetBuffers())
    offset = uint(p, "offset", 0, desc.length)
    maximum = min(uint(p, "max_bytes", 65536, 2**64 - 1), 1048576)
    requested = uint(p, "length", 0, 2**64 - 1) or maximum
    length = min(requested, desc.length - offset, maximum)
    eid = ctx.select(p)
    # Zero length means "to the end" in RenderDoc, even for a capped request.
    raw = bytes(ctx.controller.GetBufferData(desc.resourceId, offset, length)) if length else b""
    if fmt == "hex":
        data = raw.hex()
    else:
        layout, fields = _FORMATS[fmt]
        stride = struct.calcsize(layout)
        records = struct.iter_unpack(layout, raw[:len(raw) // stride * stride])
        data = [dict(zip(fields, values)) if fields else values[0] for values in records]
    return dict(event_id=eid, resource_id=str(desc.resourceId), name=ctx.res_name(desc.resourceId),
                offset=offset, length=len(raw), buffer_length=desc.length, format=fmt, data=data)


def _save(ctx, p, explicit):
    path = p.get("path", p.get("output"))
    if not isinstance(path, str) or not path:
        invalid("Expected output path")
    fmt = (p.get("format") or os.path.splitext(path)[1].lstrip(".") or "png").upper()
    if fmt not in ("PNG", "EXR", "DDS", "HDR"):
        invalid("Expected png, exr, dds or hdr")
    eid = ctx.select(p)
    tex = _texture(ctx, p, explicit)
    mip, layer, sample = _subresource(tex, p)
    parent = os.path.dirname(os.path.abspath(path))
    if parent:
        os.makedirs(parent, exist_ok=True)
    save = ctx.rd.TextureSave()
    save.resourceId = tex.resourceId
    save.destType = getattr(ctx.rd.FileType, fmt)
    save.mip = mip
    save.slice.sliceIndex = layer
    save.sample.sampleIndex = sample
    status = ctx.controller.SaveTexture(save, path)
    if status != ctx.rd.ResultCode.Succeeded:
        raise RpcError("replay_error", "SaveTexture failed: " + str(status))
    return dict(event_id=eid, path=path, resource_id=str(tex.resourceId), format=fmt.lower())


def save_rt(ctx, p):
    return _save(ctx, p, False)


def save_tex(ctx, p):
    return _save(ctx, p, True)


def counters(ctx, p):
    requested = p.get("counters", [])
    if not isinstance(requested, list):
        invalid("Expected a list of counters")
    wanted = {str(key).casefold() for key in requested}
    selected = {}
    found = set()
    for counter in ctx.controller.EnumerateCounters():
        desc = ctx.controller.DescribeCounter(counter)
        aliases = {str(counter), enum_name(counter), desc.name}
        if hasattr(counter, "__int__"):
            aliases.add(str(int(counter)))
        matches = wanted.intersection(name.casefold() for name in aliases)
        if matches or not wanted:
            selected[counter] = desc
            found.update(matches)
    if wanted - found:
        invalid("Unknown counters: " + ", ".join(sorted(wanted - found)))
    if not selected:
        raise RpcError("unsupported", "No GPU counters available")
    rows = []
    for r in ctx.controller.FetchCounters(list(selected)):
        desc = selected[r.counter]
        floating = enum_name(desc.resultType) in ("Float", "Double")
        wide = desc.resultByteWidth == 8
        field = ("d" if wide else "f") if floating else ("u64" if wide else "u32")
        rows.append(dict(event_id=r.eventId, counter=desc.name, unit=str(desc.unit),
                         value=getattr(r.value, field)))
    return {"counters": rows}


def evaluate(ctx, p):
    if not ctx.session["allow_eval"]:
        raise RpcError("eval_disabled", "Evaluation is disabled for this session")
    code = p.get("code")
    if not isinstance(code, str):
        invalid("Expected Python source in code")
    if p.get("event_id") is not None:
        ctx.select(p)
    ns = dict(rd=ctx.rd, controller=ctx.controller, cap=ctx.cap, structured_file=ctx.structured_file,
              pipe=ctx.controller.GetPipelineState(), sd_to_json=sd_to_json,
              flatten_annotations=flatten_annotations, res_name=ctx.res_name)
    output = io.StringIO()
    with contextlib.redirect_stdout(output):
        try:
            exec(compile(code, "<renderdog-eval>", "exec"), ns)
        except (Exception, SystemExit) as exc:
            raise RpcError("replay_error", "{}: {}".format(type(exc).__name__, exc)) from exc
    return dict(stdout=output.getvalue(), result=ns.get("result"))


HANDLERS = {
    "ping": ping, "shutdown": shutdown, "info": info, "passes": passes, "actions": actions,
    "state": state, "bindings": bindings, "shaders": shaders, "pixel_history": pixel_history,
    "pick": pick, "buffer": buffer, "textures": textures, "resources": resources,
    "annotations": annotations, "save_rt": save_rt, "save_tex": save_tex, "counters": counters,
    "eval": evaluate,
}


def dispatch(ctx, method, params):
    if method not in HANDLERS:
        raise RpcError("unsupported", "Unknown method: " + method)
    if params is not None and not isinstance(params, dict):
        invalid("Expected params object")
    p = dict(params or {})
    for short, long in (("eid", "event_id"), ("rt", "rt_index"), ("tex", "texture")):
        if short in p:
            p.setdefault(long, p[short])
    for field in ("stage", "name", "kind", "marker", "annotation", "key", "format", "target"):
        if field in p and not isinstance(p[field], str):
            invalid("Expected string for " + field)
    for field in ("only_used", "only_draws", "disassemble"):
        if field in p and not isinstance(p[field], bool):
            invalid("Expected boolean for " + field)
    try:
        return safe_json(HANDLERS[method](ctx, p))
    except RuntimeError as exc:
        raise RpcError("replay_error", str(exc)) from exc
