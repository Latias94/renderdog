use std::{
    cell::Cell,
    ffi::{CStr, CString, c_void},
    path::{Path, PathBuf},
    ptr::NonNull,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use thiserror::Error;

use renderdog_sys as sys;

use crate::{AnnotationTarget, AnnotationValue, OverlayBits};

mod loader;
#[cfg(test)]
mod tests;

use sys::RENDERDOC_Version as Version;

pub use renderdog_sys::{
    RENDERDOC_CaptureOption, RENDERDOC_DevicePointer, RENDERDOC_InputButton, RENDERDOC_Version,
    RENDERDOC_WindowHandle,
};

/// Errors returned by RenderDoc in-application API discovery, negotiation, and calls.
#[derive(Debug, Error)]
pub enum InAppError {
    /// RenderDoc is not loaded in the current process (or this target OS is unsupported).
    #[error("renderdoc library is not available in the current process")]
    NotAvailable,

    /// Explicit `LoadLibraryW` failed on Windows with the returned Win32 error code.
    #[error("failed to load renderdoc library (Win32 error {0})")]
    LoadLibraryFailed(u32),

    /// Explicit `dlopen` failed on Linux.
    #[error("failed to load renderdoc library: {0}")]
    DynamicLoadFailed(String),

    /// The loaded library does not export `RENDERDOC_GetAPI`.
    #[error("RENDERDOC_GetAPI not found in renderdoc module")]
    MissingGetApi,

    /// Looking up `RENDERDOC_GetAPI` via `libloading` failed on Linux.
    #[error("RENDERDOC_GetAPI symbol load failed: {0}")]
    GetApiSymbolLoadFailed(String),

    /// `RENDERDOC_GetAPI` returned failure.
    #[error("RENDERDOC_GetAPI returned failure")]
    GetApiFailed,

    /// Every supported API version (`1.7.0` down to `1.0.0`) was rejected by `RENDERDOC_GetAPI`.
    #[error("RENDERDOC_GetAPI failed for all requested versions")]
    GetApiFailedAllVersions,

    /// The negotiated API table contained a null function pointer for the named entrypoint.
    #[error("required API function pointer is null: {0}")]
    MissingFunction(&'static str),

    /// The negotiated RenderDoc API version is older than the minimum required by this method.
    #[error(
        "renderdoc API version {got:?} does not support `{feature}` (requires at least {min:?})"
    )]
    UnsupportedApiVersion {
        /// RenderDoc C API function name that requires a newer version.
        feature: &'static str,
        /// Minimum API version required for `feature`.
        min: sys::RENDERDOC_Version,
        /// API version negotiated during connection.
        got: sys::RENDERDOC_Version,
    },

    /// A frame capture is already active when starting a new manual or guarded capture.
    #[error("a frame capture is already in progress")]
    CaptureAlreadyInProgress,

    /// A string or path passed across FFI contained an interior NUL byte.
    #[error("string contains an interior NUL")]
    InteriorNul,

    /// Converting a [`raw_window_handle::HasWindowHandle`] into a RenderDoc window handle failed.
    #[cfg(feature = "raw-window-handle")]
    #[error(transparent)]
    WindowHandle(#[from] crate::WindowHandleError),

    /// The requested capture index does not refer to a recorded capture.
    #[error("capture index out of range")]
    InvalidCaptureIndex,

    /// Too many key bindings were supplied to fit in a C `int` count.
    #[error("too many keys (max i32)")]
    TooManyKeys,

    /// RenderDoc returned non-UTF-8 bytes, or a path could not be represented as UTF-8.
    #[error("invalid UTF-8 from RenderDoc")]
    InvalidUtf8,

    /// `SetObjectAnnotation` / `SetCommandAnnotation` returned status `1` (unknown/invalid device).
    #[error("RenderDoc rejected the annotation because the device is invalid or unknown")]
    InvalidAnnotationDevice,

    /// `SetObjectAnnotation` / `SetCommandAnnotation` returned status `2` (unsupported target).
    #[error("RenderDoc rejected the annotation because the target is unsupported or invalid")]
    UnsupportedAnnotationTarget,

    /// `SetObjectAnnotation` / `SetCommandAnnotation` returned status `3` (ill-formed arguments).
    #[error("RenderDoc rejected the annotation because the call was ill-formed")]
    InvalidAnnotationCall,

    /// `SetObjectAnnotation` / `SetCommandAnnotation` returned an undocumented status code.
    #[error("RenderDoc returned an unknown annotation status code: {0}")]
    UnknownAnnotationStatus(u32),
}

/// A negotiated RenderDoc connection. Move it between threads or synchronize
/// access externally. Keep a single connection for the lifetime of the renderer.
///
/// ```compile_fail
/// fn require_sync<T: Sync>() {}
/// require_sync::<renderdog::RenderDocInApp>();
/// ```
#[derive(Debug)]
pub struct RenderDocInApp {
    api: NonNull<c_void>,
    // Only mock tables are independent of a loaded library.
    _guard: Option<loader::LibraryGuard>,
    requested_version: Version,
    _not_sync: Cell<()>,
}

// SAFETY: The table is process-wide and immutable, and its owning module reference
// moves with it. Cell prevents sharing this connection concurrently across threads.
unsafe impl Send for RenderDocInApp {}

const V1_0: Version = Version::eRENDERDOC_API_Version_1_0_0;
const V1_1: Version = Version::eRENDERDOC_API_Version_1_1_0;
const V1_2: Version = Version::eRENDERDOC_API_Version_1_2_0;
const V1_4: Version = Version::eRENDERDOC_API_Version_1_4_0;
const V1_5: Version = Version::eRENDERDOC_API_Version_1_5_0;
const V1_6: Version = Version::eRENDERDOC_API_Version_1_6_0;
const V1_7: Version = Version::eRENDERDOC_API_Version_1_7_0;

// Only project the individual slot. The actual allocation may end immediately
// after that slot, even though bindgen aliases every API type to the latest one.
macro_rules! api_fn {
    ($this:ident, $min:ident, $field:ident $(in $union:ident)?) => {{
        $this.require_api_version(stringify!($field), $min)?;
        let ptr = $this.api.as_ptr().cast::<sys::RENDERDOC_API_1_7_0>();
        // SAFETY: The negotiated version guarantees this aligned slot exists.
        // No reference to the full table is formed, including for renamed slots.
        unsafe { std::ptr::addr_of!((*ptr).$($union.)?$field).read() }
            .ok_or(InAppError::MissingFunction(stringify!($field)))?
    }};
}

impl RenderDocInApp {
    /// Returns the negotiated API table version, which bounds all function pointer reads.
    pub fn requested_version(&self) -> sys::RENDERDOC_Version {
        self.requested_version
    }

    /// Returns `true` if the negotiated API table is at least `version`.
    pub fn supports_api_version(&self, version: sys::RENDERDOC_Version) -> bool {
        self.requested_version.0 >= version.0
    }

    /// Returns `true` if RenderDoc API 1.7 annotations (`set_object_annotation` /
    /// `set_command_annotation`) are available.
    pub fn supports_annotations(&self) -> bool {
        self.supports_api_version(V1_7)
    }

    fn require_api_version(
        &self,
        feature: &'static str,
        min: sys::RENDERDOC_Version,
    ) -> Result<(), InAppError> {
        if self.supports_api_version(min) {
            Ok(())
        } else {
            Err(InAppError::UnsupportedApiVersion {
                feature,
                min,
                got: self.requested_version,
            })
        }
    }

    fn map_annotation_status(status: u32) -> Result<(), InAppError> {
        match status {
            0 => Ok(()),
            1 => Err(InAppError::InvalidAnnotationDevice),
            2 => Err(InAppError::UnsupportedAnnotationTarget),
            3 => Err(InAppError::InvalidAnnotationCall),
            other => Err(InAppError::UnknownAnnotationStatus(other)),
        }
    }

    /// Queries the runtime's `(major, minor, patch)` API version (API 1.0+).
    ///
    /// The returned runtime version may be newer than [`Self::requested_version`].
    pub fn get_api_version(&self) -> Result<(i32, i32, i32), InAppError> {
        let f = api_fn!(self, V1_0, GetAPIVersion);
        let mut major = 0;
        let mut minor = 0;
        let mut patch = 0;
        unsafe { f(&mut major, &mut minor, &mut patch) };
        Ok((major, minor, patch))
    }

    /// Sets the file path template used when writing `.rdc` captures (API 1.0+).
    pub fn set_capture_file_path_template(&self, template: &str) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureFilePathTemplate in __bindgen_anon_2);
        let s = CString::new(template).map_err(|_| InAppError::InteriorNul)?;
        unsafe { f(s.as_ptr()) };
        Ok(())
    }

    /// Returns the current capture file path template string (API 1.0+).
    pub fn get_capture_file_path_template(&self) -> Result<String, InAppError> {
        let f = api_fn!(self, V1_0, GetCaptureFilePathTemplate in __bindgen_anon_3);
        let ptr = unsafe { f() };
        if ptr.is_null() {
            return Ok(String::new());
        }
        let s = unsafe { CStr::from_ptr(ptr) }
            .to_str()
            .map_err(|_| InAppError::InvalidUtf8)?;
        Ok(s.to_string())
    }

    /// Returns the current capture file path template as a [`PathBuf`] (API 1.0+).
    pub fn get_capture_file_path_template_path(&self) -> Result<PathBuf, InAppError> {
        Ok(PathBuf::from(self.get_capture_file_path_template()?))
    }

    /// Sets the capture file path template from a UTF-8 [`Path`] (API 1.0+).
    pub fn set_capture_file_path_template_path<P: AsRef<Path>>(
        &self,
        template: P,
    ) -> Result<(), InAppError> {
        let s = template.as_ref().to_str().ok_or(InAppError::InvalidUtf8)?;
        self.set_capture_file_path_template(s)
    }

    /// Sets a `u32` capture option, returning `true` if RenderDoc accepted the value (API 1.0+).
    pub fn set_capture_option_u32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
        val: u32,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureOptionU32);
        Ok(unsafe { f(opt.into(), val) } == 1)
    }

    /// Sets an `f32` capture option, returning `true` if RenderDoc accepted the value (API 1.0+).
    pub fn set_capture_option_f32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
        val: f32,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureOptionF32);
        Ok(unsafe { f(opt.into(), val) } == 1)
    }

    /// Queries the current `u32` value of a capture option (API 1.0+).
    pub fn get_capture_option_u32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
    ) -> Result<u32, InAppError> {
        let f = api_fn!(self, V1_0, GetCaptureOptionU32);
        Ok(unsafe { f(opt.into()) })
    }

    /// Queries the current `f32` value of a capture option (API 1.0+).
    pub fn get_capture_option_f32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
    ) -> Result<f32, InAppError> {
        let f = api_fn!(self, V1_0, GetCaptureOptionF32);
        Ok(unsafe { f(opt.into()) })
    }

    /// Configures the hotkeys that cycle focus between multiple active windows (API 1.0+).
    ///
    /// Pass an empty slice to disable focus-toggle keys.
    pub fn set_focus_toggle_keys<I>(&self, keys: &[I]) -> Result<(), InAppError>
    where
        I: Clone + Into<sys::RENDERDOC_InputButton>,
    {
        let f = api_fn!(self, V1_0, SetFocusToggleKeys);

        if keys.is_empty() {
            unsafe { f(std::ptr::null_mut(), 0) };
            return Ok(());
        }

        let mut owned: Vec<sys::RENDERDOC_InputButton> =
            keys.iter().cloned().map(Into::into).collect();
        let num = i32::try_from(owned.len()).map_err(|_| InAppError::TooManyKeys)?;
        unsafe { f(owned.as_mut_ptr(), num) };
        Ok(())
    }

    /// Configures the hotkeys that trigger a frame capture (API 1.0+).
    ///
    /// Pass an empty slice to disable keyboard capture triggers.
    pub fn set_capture_keys<I>(&self, keys: &[I]) -> Result<(), InAppError>
    where
        I: Clone + Into<sys::RENDERDOC_InputButton>,
    {
        let f = api_fn!(self, V1_0, SetCaptureKeys);

        if keys.is_empty() {
            unsafe { f(std::ptr::null_mut(), 0) };
            return Ok(());
        }

        let mut owned: Vec<sys::RENDERDOC_InputButton> =
            keys.iter().cloned().map(Into::into).collect();
        let num = i32::try_from(owned.len()).map_err(|_| InAppError::TooManyKeys)?;
        unsafe { f(owned.as_mut_ptr(), num) };
        Ok(())
    }

    /// Returns the currently enabled in-application overlay bitflags (API 1.0+).
    pub fn get_overlay_bits(&self) -> Result<OverlayBits, InAppError> {
        let f = api_fn!(self, V1_0, GetOverlayBits);
        Ok(OverlayBits::from_bits_truncate(unsafe { f() }))
    }

    /// Updates the in-application overlay mask as `(current & and_mask) | or_mask` (API 1.0+).
    pub fn mask_overlay_bits(&self, and_mask: u32, or_mask: u32) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, MaskOverlayBits);
        unsafe { f(and_mask, or_mask) };
        Ok(())
    }

    /// Typed convenience wrapper around [`Self::mask_overlay_bits`] accepting [`OverlayBits`].
    pub fn mask_overlay_bits_flags(
        &self,
        and_mask: OverlayBits,
        or_mask: OverlayBits,
    ) -> Result<(), InAppError> {
        self.mask_overlay_bits(and_mask.bits(), or_mask.bits())
    }

    /// Returns `true` if a RenderDoc Replay UI or Target Control client is connected (API 1.0+).
    pub fn is_target_control_connected(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, IsTargetControlConnected in __bindgen_anon_4);
        Ok(unsafe { f() } == 1)
    }

    /// Launches the RenderDoc Replay UI (`qrenderdoc`), returning its PID or `0` on failure (API 1.0+).
    pub fn launch_replay_ui(
        &self,
        connect_target_control: bool,
        cmdline: Option<&str>,
    ) -> Result<u32, InAppError> {
        let f = api_fn!(self, V1_0, LaunchReplayUI);
        let cmdline_cstr;
        let cmd_ptr = if let Some(s) = cmdline {
            cmdline_cstr = CString::new(s).map_err(|_| InAppError::InteriorNul)?;
            cmdline_cstr.as_ptr()
        } else {
            std::ptr::null()
        };
        let ok = unsafe { f(if connect_target_control { 1 } else { 0 }, cmd_ptr) };
        Ok(ok)
    }

    /// Requests the connected RenderDoc Replay UI window to come to the foreground (API 1.5+).
    pub fn show_replay_ui(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_5, ShowReplayUI);
        Ok(unsafe { f() } == 1)
    }

    /// Ends an active capture without saving it to disk, returning `true` if discarded (API 1.4+).
    pub fn discard_frame_capture(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        window: Option<sys::RENDERDOC_WindowHandle>,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_4, DiscardFrameCapture);
        let ok = unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                window.unwrap_or(std::ptr::null_mut()),
            )
        };
        Ok(ok == 1)
    }

    /// Attaches free-form text comments to an existing or most recent `.rdc` capture (API 1.2+).
    pub fn set_capture_file_comments(
        &self,
        capture_file_path: Option<&str>,
        comments: &str,
    ) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_2, SetCaptureFileComments);
        let comments_c = CString::new(comments).map_err(|_| InAppError::InteriorNul)?;
        let path_c;
        let path_ptr = if let Some(p) = capture_file_path {
            path_c = CString::new(p).map_err(|_| InAppError::InteriorNul)?;
            path_c.as_ptr()
        } else {
            std::ptr::null()
        };
        unsafe { f(path_ptr, comments_c.as_ptr()) };
        Ok(())
    }

    /// Sets the display title of the currently active frame capture (API 1.6+).
    pub fn set_capture_title(&self, title: &str) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_6, SetCaptureTitle);
        let title_c = CString::new(title).map_err(|_| InAppError::InteriorNul)?;
        unsafe { f(title_c.as_ptr()) };
        Ok(())
    }

    /// Annotates a live graphics object (API 1.7+). Use a [`crate::GlResourceReference`]
    /// for OpenGL, or the native object handle for the active graphics API.
    pub fn set_object_annotation<'a>(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        object: impl Into<AnnotationTarget>,
        key: &str,
        value: impl Into<AnnotationValue<'a>>,
    ) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_7, SetObjectAnnotation);
        let key = CString::new(key).map_err(|_| InAppError::InteriorNul)?;
        let mut object = object.into().prepare();
        let mut value = value
            .into()
            .prepare()
            .map_err(|_| InAppError::InteriorNul)?;
        let status = unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                object.as_ptr(),
                key.as_ptr(),
                value.value_type,
                value.vector_width,
                value.as_ptr(),
            )
        };
        Self::map_annotation_status(status)
    }

    /// Annotates commands on a queue or command buffer (API 1.7+).
    ///
    /// # Safety
    ///
    /// `queue_or_command_buffer` must point to a live queue/command-buffer object that is valid
    /// for the active graphics API and accepted by RenderDoc's `SetCommandAnnotation` entrypoint.
    /// Passing an invalid, stale, or mismatched pointer is undefined behavior in the underlying
    /// RenderDoc API.
    pub unsafe fn set_command_annotation<'a>(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        queue_or_command_buffer: *mut c_void,
        key: &str,
        value: impl Into<AnnotationValue<'a>>,
    ) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_7, SetCommandAnnotation);
        let key = CString::new(key).map_err(|_| InAppError::InteriorNul)?;
        let mut value = value
            .into()
            .prepare()
            .map_err(|_| InAppError::InteriorNul)?;
        let status = unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                queue_or_command_buffer,
                key.as_ptr(),
                value.value_type,
                value.vector_width,
                value.as_ptr(),
            )
        };
        Self::map_annotation_status(status)
    }

    /// Removes RenderDoc's crash handler from the current process (API 1.0+).
    pub fn unload_crash_handler(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, UnloadCrashHandler);
        unsafe { f() };
        Ok(())
    }

    /// Attempts to remove RenderDoc's graphics API hooks from the process (API 1.0+).
    ///
    /// Only safe before graphics devices are created; consult RenderDoc documentation before use.
    pub fn remove_hooks(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, RemoveHooks in __bindgen_anon_1);
        unsafe { f() };
        Ok(())
    }

    /// Selects the active `(device, window)` pair used by hotkey and [`Self::trigger_capture`] calls (API 1.0+).
    pub fn set_active_window(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        window: Option<sys::RENDERDOC_WindowHandle>,
    ) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, SetActiveWindow);
        unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                window.unwrap_or(std::ptr::null_mut()),
            )
        };
        Ok(())
    }

    /// Schedules a capture of the next presented frame on the active window (API 1.0+).
    pub fn trigger_capture(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, TriggerCapture);
        unsafe { f() };
        Ok(())
    }

    /// Schedules a capture of the next `frames` consecutive presented frames (API 1.1+).
    pub fn trigger_multi_frame_capture(&self, frames: u32) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_1, TriggerMultiFrameCapture);
        unsafe { f(frames) };
        Ok(())
    }

    /// Starts a capture and ends it on drop, using the same device and window (API 1.0+).
    ///
    /// Each absent handle is a wildcard. Keep selected resources alive until the
    /// guard ends. Avoid manual end/discard calls while holding a guard.
    pub fn start_frame_capture_guard(
        &self,
        device: Option<RENDERDOC_DevicePointer>,
        window: Option<RENDERDOC_WindowHandle>,
    ) -> Result<FrameCaptureGuard<'_>, InAppError> {
        self.start_frame_capture(device, window)?;
        Ok(FrameCaptureGuard {
            app: self,
            device,
            window,
            armed: true,
        })
    }

    /// Starts a manual capture unless RenderDoc reports one already in progress (API 1.0+).
    ///
    /// RenderDoc may do nothing if there is no matching renderer. Coordinate with
    /// any external capture triggers, which can race the check.
    pub fn start_frame_capture(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        window: Option<sys::RENDERDOC_WindowHandle>,
    ) -> Result<(), InAppError> {
        // Overlapping starts are undefined even on separate devices. Serialize
        // the check and start across connections created by this crate.
        static START: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = START.lock().unwrap_or_else(|e| e.into_inner());
        if self.is_frame_capturing()? {
            return Err(InAppError::CaptureAlreadyInProgress);
        }
        let f = api_fn!(self, V1_0, StartFrameCapture);
        unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                window.unwrap_or(std::ptr::null_mut()),
            )
        };
        Ok(())
    }

    /// Ends an active manual frame capture, returning `true` if saved cleanly (API 1.0+).
    pub fn end_frame_capture(
        &self,
        device: Option<sys::RENDERDOC_DevicePointer>,
        window: Option<sys::RENDERDOC_WindowHandle>,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, EndFrameCapture);
        let ok = unsafe {
            f(
                device.unwrap_or(std::ptr::null_mut()),
                window.unwrap_or(std::ptr::null_mut()),
            )
        };
        Ok(ok == 1)
    }

    /// Returns `true` if RenderDoc is currently capturing a frame anywhere in this process (API 1.0+).
    pub fn is_frame_capturing(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, IsFrameCapturing);
        Ok(unsafe { f() } == 1)
    }

    /// Returns the number of frame captures recorded during this process lifetime (API 1.0+).
    pub fn get_num_captures(&self) -> Result<u32, InAppError> {
        let f = api_fn!(self, V1_0, GetNumCaptures);
        Ok(unsafe { f() })
    }

    /// Returns the `(path, unix_timestamp_secs)` of the `idx`-th recorded capture (API 1.0+).
    pub fn get_capture(&self, idx: u32) -> Result<(String, u64), InAppError> {
        let f = api_fn!(self, V1_0, GetCapture);

        let mut path_len: u32 = 0;
        let mut timestamp: u64 = 0;
        let ok = unsafe { f(idx, std::ptr::null_mut(), &mut path_len, &mut timestamp) };
        if ok == 0 {
            return Err(InAppError::InvalidCaptureIndex);
        }

        let mut buf = vec![0u8; path_len as usize + 1];
        let ok = unsafe { f(idx, buf.as_mut_ptr().cast(), &mut path_len, &mut timestamp) };
        if ok == 0 {
            return Err(InAppError::InvalidCaptureIndex);
        }

        let bytes = match CStr::from_bytes_until_nul(&buf) {
            Ok(cstr) => cstr.to_bytes(),
            Err(_) => &buf,
        };
        let s = std::str::from_utf8(bytes).map_err(|_| InAppError::InvalidUtf8)?;

        Ok((s.to_string(), timestamp))
    }

    /// Returns the `(PathBuf, SystemTime)` of the `idx`-th recorded capture (API 1.0+).
    pub fn get_capture_info(&self, idx: u32) -> Result<(PathBuf, SystemTime), InAppError> {
        let (path, timestamp_s) = self.get_capture(idx)?;
        Ok((
            PathBuf::from(path),
            UNIX_EPOCH + Duration::from_secs(timestamp_s),
        ))
    }

    /// Convenience wrapper around [`Self::get_capture_info`] that maps out-of-range indices to `Ok(None)`.
    pub fn get_capture_info_opt(
        &self,
        idx: u32,
    ) -> Result<Option<(PathBuf, SystemTime)>, InAppError> {
        match self.get_capture_info(idx) {
            Ok(v) => Ok(Some(v)),
            Err(InAppError::InvalidCaptureIndex) => Ok(None),
            Err(e) => Err(e),
        }
    }
}

/// RAII guard that ends a RenderDoc frame capture on drop.
///
/// Call [`Self::finish`] to observe whether RenderDoc saved the capture, or
/// [`Self::discard`] (API 1.4+) to abandon it without writing to disk.
#[derive(Debug)]
#[must_use = "dropping the guard immediately ends the capture"]
pub struct FrameCaptureGuard<'a> {
    app: &'a RenderDocInApp,
    device: Option<RENDERDOC_DevicePointer>,
    window: Option<RENDERDOC_WindowHandle>,
    armed: bool,
}

impl FrameCaptureGuard<'_> {
    /// Ends the capture once and returns whether RenderDoc saved it.
    pub fn finish(mut self) -> Result<bool, InAppError> {
        self.armed = false;
        self.app.end_frame_capture(self.device, self.window)
    }

    /// Discards the capture (API 1.4+). If version or function lookup fails,
    /// returns the armed guard. Dropping that guard still ends the capture.
    /// A native `false` result consumes the guard just like a successful discard.
    pub fn discard(mut self) -> Result<bool, (Self, InAppError)> {
        match self.app.discard_frame_capture(self.device, self.window) {
            Ok(discarded) => {
                self.armed = false;
                Ok(discarded)
            }
            Err(error) => Err((self, error)),
        }
    }
}

impl Drop for FrameCaptureGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.app.end_frame_capture(self.device, self.window);
        }
    }
}
