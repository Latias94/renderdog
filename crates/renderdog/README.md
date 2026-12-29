# renderdog

In-process frame capture and annotations for RenderDoc API 1.0–1.7. Add
`renderdog = "0.4"` to your dependencies. No link-time RenderDoc installation
is required.

## Connect once at startup

Use [RenderDocInApp::connect_injected] before graphics initialization and keep
the connection alive while rendering. The connection is `Send` and `!Sync`.
Move it to the rendering thread or synchronize access externally.

```rust
use renderdog::{InAppError, RenderDocInApp};

fn connect() -> Result<Option<RenderDocInApp>, InAppError> {
    match RenderDocInApp::connect_injected() {
        Ok(rd) => Ok(Some(rd)),
        Err(InAppError::NotAvailable) => Ok(None),
        Err(error) => Err(error),
    }
}
```

On Windows this acquires a reference to an existing `renderdoc.dll`. Linux
uses `RTLD_NOLOAD` for `librenderdoc.so` and `librenderdoc.so.1`. Neither path
loads an absent module. A module already in the process could also have been
loaded by the application, so success cannot establish launcher injection.
All connection and loading methods return [InAppError::NotAvailable] on
other platforms.

In 0.4, replace `RenderDocInApp::new()` with `connect_injected()` for optional
capture. To load native code explicitly, prefer [RenderDocInApp::load] with
a trusted absolute path. Windows accepts UTF-16 paths. [RenderDocInApp::load_default]
uses the system library search path. [RenderDocInApp::connect_or_load_default]
falls back to that search only when the module is absent.

## Capture one frame

```rust
use renderdog::{InAppError, RenderDocInApp};

fn capture(rd: &RenderDocInApp, draw: impl FnOnce()) -> Result<bool, InAppError> {
    let guard = rd.start_frame_capture_guard(None, None)?;
    draw();
    guard.finish()
}
```

Each `None` matches any device or window. Provide concrete handles if several
renderers are active. For Vulkan, the device pointer is the instance dispatch
table pointer described by `RENDERDOC_DEVICEPOINTER_FROM_VKINSTANCE`.
Keep the device and window alive through capture. RenderDoc can ignore a start
if no renderer matches. `finish()` reports whether a capture was saved.

A [FrameCaptureGuard] ends the capture on drop, including during early return.
Overlapping starts return [InAppError::CaptureAlreadyInProgress] when detected.
Coordinate external triggers and avoid mixing manual and guarded capture.
[FrameCaptureGuard::discard] requires API 1.4. A lookup error returns the
still-armed guard so the caller can choose how to proceed.

```rust
use renderdog::{FrameCaptureGuard, InAppError};

fn discard_or_save(guard: FrameCaptureGuard<'_>) -> Result<bool, InAppError> {
    match guard.discard() {
        Ok(discarded) => Ok(discarded),
        Err((guard, InAppError::UnsupportedApiVersion { .. })) => guard.finish(),
        Err((_guard, error)) => Err(error), // Drop still attempts to end the capture.
    }
}
```

## Window handles

Enable `features = ["raw-window-handle"]` for `raw-window-handle` 0.6.
Use `rd.start_frame_capture_window_guard(None, &window)` for a scoped capture.
The manual helpers are `start_frame_capture_window`, `end_frame_capture_window`
and `discard_frame_capture_window`. `window_handle_from_raw` accepts Win32,
Xlib and Xcb. Wayland, AppKit, UIKit and web handles return
`WindowHandleError::Unsupported`. A null Xlib ID also returns an error.

## Versioned calls and annotations

The wrapper negotiates the newest common API. [RenderDocInApp::requested_version]
controls access to the function table even if [RenderDocInApp::get_api_version]
reports a newer runtime. Unsupported calls return [InAppError::UnsupportedApiVersion].
Capture titles require API 1.6 and must be set within an active capture.

```rust
use renderdog::{GlResourceReference, InAppError, RenderDocInApp};

fn label_buffer(rd: &RenderDocInApp, buffer_name: u32) -> Result<(), InAppError> {
    if rd.supports_annotations() {
        let buffer = GlResourceReference::new(0x82E0, buffer_name); // GL_BUFFER
        rd.set_object_annotation(None, buffer, "pass.name", "lighting")?;
    }
    Ok(())
}
```

API 1.7 accepts [AnnotationValue] scalars, [AnnotationVector] values of one to
four components, strings and API objects. Use [AnnotationValue::Empty] to
delete a key. Supply live objects for the active graphics API. Command
annotations require a valid queue or command buffer as described in
[RenderDocInApp::set_command_annotation].
