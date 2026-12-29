# Playbook: Verify Clip-Mask Mapping with `renderdog`

Practical checklist for validating clip-mask coordinate mapping, viewport/scissor bounds, uniforms, and clip-stack SSBOs using a RenderDoc capture (`*.rdc`).

## Prerequisites

- A RenderDoc capture file (e.g. `fret_capture.rdc`)
- `renderdog` CLI installed (`cargo install renderdog-cli`)

## Automated Inspection Flow

```bash
# 1) Open capture into a persistent session
renderdog open fret_capture.rdc

# 2) Locate key passes and draw calls
renderdog passes
renderdog actions --only-draws --marker "fret clip mask pass"
renderdog actions --only-draws --marker "fret composite premul masked pass"

# 3) Verify RT dimensions, viewport/scissor, and ViewportUniform CBuffer values
renderdog state --eid <clip_mask_eid> --json

# 4) Verify bound textures / SSBO descriptors and inspect ClipRRectUniform SSBO bytes
renderdog bindings --eid <composite_eid> --include-unused
renderdog buffer <clip_stack_ssbo_id> --eid <composite_eid> --format f32 --offset 0 --length 128

# 5) Inspect fragment shader disassembly and pixel history on suspicious pixels
renderdog shaders --eid <composite_eid> --stage pixel --disassemble
renderdog pixel-history <x> <y> --eid <composite_eid>

# 6) Export render target PNGs for visual inspection or regression diffing
renderdog save-rt --eid <composite_eid> -o artifacts/composite.png
renderdog diff baseline.rdc fret_capture.rdc --save-diff artifacts/diff.png

# 7) Clean up background daemon
renderdog close --all
```
