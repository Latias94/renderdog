# Guide: GPU Pass Markers & RenderDoc 1.7 Annotations

RenderDoc inspection — both manually and via AI agents — is dramatically faster when your renderer emits **stable GPU markers** and **RenderDoc 1.7 annotations**.

## 1. GPU Pass Markers (from your graphics API)

- Prefer stable, searchable prefixes (e.g. `nara/gbuffer`, `fret/clip-mask`) without per-frame counters.
- **Vulkan**: `vkCmdBeginDebugUtilsLabelEXT` / `vkCmdEndDebugUtilsLabelEXT` (`VK_EXT_debug_utils`).
- **D3D12**: `ID3D12GraphicsCommandList::BeginEvent` / `EndEvent`.
- **D3D11**: `ID3DUserDefinedAnnotation::BeginEvent` / `EndEvent`.
- **OpenGL**: `glPushDebugGroup` / `glPopDebugGroup` (`KHR_debug`).

## 2. Structured 1.7 Annotations (from the `renderdog` Rust SDK)

When connected to RenderDoc API 1.7+, attach structured dot-path key-value annotations directly to GPU objects and command streams:

- `rd.set_object_annotation(device, resource, "engine.resource.role", "bindless_slots")`
- `rd.set_command_annotation(device, cmd_buf, "engine.entity_id", 42u32)`

## 3. Querying with `renderdog` CLI

```bash
renderdog open capture.rdc
renderdog passes
renderdog actions --only-draws --marker gbuffer
renderdog actions --only-draws --annotation engine.entity_id=42
renderdog resources --annotation engine.resource.role=bindless_slots
renderdog annotations
```

If Vulkan capture fails, run `renderdog doctor` and follow the suggested `renderdoccmd vulkanlayer` fix commands.
