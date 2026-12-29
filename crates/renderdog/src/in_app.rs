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

#[derive(Debug, Error)]
pub enum InAppError {
    #[error("renderdoc library is not available in the current process")]
    NotAvailable,

    #[error("failed to load renderdoc library (Win32 error {0})")]
    LoadLibraryFailed(u32),

    #[error("failed to load renderdoc library: {0}")]
    DynamicLoadFailed(String),

    #[error("RENDERDOC_GetAPI not found in renderdoc module")]
    MissingGetApi,

    #[error("RENDERDOC_GetAPI symbol load failed: {0}")]
    GetApiSymbolLoadFailed(String),

    #[error("RENDERDOC_GetAPI failed for all requested versions")]
    GetApiFailedAllVersions,

    #[error("required API function pointer is null: {0}")]
    MissingFunction(&'static str),

    #[error(
        "renderdoc API version {got:?} does not support `{feature}` (requires at least {min:?})"
    )]
    UnsupportedApiVersion {
        feature: &'static str,
        min: sys::RENDERDOC_Version,
        got: sys::RENDERDOC_Version,
    },

    #[error("a frame capture is already in progress")]
    CaptureAlreadyInProgress,

    #[error("string contains an interior NUL")]
    InteriorNul,

    #[cfg(feature = "raw-window-handle")]
    #[error(transparent)]
    WindowHandle(#[from] crate::WindowHandleError),

    #[error("capture index out of range")]
    InvalidCaptureIndex,

    #[error("too many keys (max i32)")]
    TooManyKeys,

    #[error("invalid UTF-8 from RenderDoc")]
    InvalidUtf8,

    #[error("RenderDoc rejected the annotation because the device is invalid or unknown")]
    InvalidAnnotationDevice,

    #[error("RenderDoc rejected the annotation because the target is unsupported or invalid")]
    UnsupportedAnnotationTarget,

    #[error("RenderDoc rejected the annotation because the call was ill-formed")]
    InvalidAnnotationCall,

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
    /// The negotiated table version, which bounds all function pointer reads.
    pub fn requested_version(&self) -> sys::RENDERDOC_Version {
        self.requested_version
    }

    pub fn supports_api_version(&self, version: sys::RENDERDOC_Version) -> bool {
        self.requested_version.0 >= version.0
    }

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

    /// The runtime version, which can be higher than [Self::requested_version].
    pub fn get_api_version(&self) -> Result<(i32, i32, i32), InAppError> {
        let f = api_fn!(self, V1_0, GetAPIVersion);
        let mut major = 0;
        let mut minor = 0;
        let mut patch = 0;
        unsafe { f(&mut major, &mut minor, &mut patch) };
        Ok((major, minor, patch))
    }

    pub fn set_capture_file_path_template(&self, template: &str) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureFilePathTemplate in __bindgen_anon_2);
        let s = CString::new(template).map_err(|_| InAppError::InteriorNul)?;
        unsafe { f(s.as_ptr()) };
        Ok(())
    }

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

    pub fn get_capture_file_path_template_path(&self) -> Result<PathBuf, InAppError> {
        Ok(PathBuf::from(self.get_capture_file_path_template()?))
    }

    pub fn set_capture_file_path_template_path<P: AsRef<Path>>(
        &self,
        template: P,
    ) -> Result<(), InAppError> {
        let s = template.as_ref().to_str().ok_or(InAppError::InvalidUtf8)?;
        self.set_capture_file_path_template(s)
    }

    pub fn set_capture_option_u32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
        val: u32,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureOptionU32);
        Ok(unsafe { f(opt.into(), val) } == 1)
    }

    pub fn set_capture_option_f32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
        val: f32,
    ) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, SetCaptureOptionF32);
        Ok(unsafe { f(opt.into(), val) } == 1)
    }

    pub fn get_capture_option_u32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
    ) -> Result<u32, InAppError> {
        let f = api_fn!(self, V1_0, GetCaptureOptionU32);
        Ok(unsafe { f(opt.into()) })
    }

    pub fn get_capture_option_f32(
        &self,
        opt: impl Into<sys::RENDERDOC_CaptureOption>,
    ) -> Result<f32, InAppError> {
        let f = api_fn!(self, V1_0, GetCaptureOptionF32);
        Ok(unsafe { f(opt.into()) })
    }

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

    pub fn get_overlay_bits(&self) -> Result<OverlayBits, InAppError> {
        let f = api_fn!(self, V1_0, GetOverlayBits);
        Ok(OverlayBits::from_bits_truncate(unsafe { f() }))
    }

    pub fn mask_overlay_bits(&self, and_mask: u32, or_mask: u32) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, MaskOverlayBits);
        unsafe { f(and_mask, or_mask) };
        Ok(())
    }

    pub fn mask_overlay_bits_flags(
        &self,
        and_mask: OverlayBits,
        or_mask: OverlayBits,
    ) -> Result<(), InAppError> {
        self.mask_overlay_bits(and_mask.bits(), or_mask.bits())
    }

    pub fn is_target_control_connected(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, IsTargetControlConnected in __bindgen_anon_4);
        Ok(unsafe { f() } == 1)
    }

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

    pub fn show_replay_ui(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_5, ShowReplayUI);
        Ok(unsafe { f() } == 1)
    }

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

    pub fn set_capture_title(&self, title: &str) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_6, SetCaptureTitle);
        let title_c = CString::new(title).map_err(|_| InAppError::InteriorNul)?;
        unsafe { f(title_c.as_ptr()) };
        Ok(())
    }

    /// Annotates a live graphics object (API 1.7). Use a GL resource reference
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

    /// Annotates commands on a queue or command buffer (API 1.7).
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

    pub fn unload_crash_handler(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, UnloadCrashHandler);
        unsafe { f() };
        Ok(())
    }

    pub fn remove_hooks(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, RemoveHooks in __bindgen_anon_1);
        unsafe { f() };
        Ok(())
    }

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

    pub fn trigger_capture(&self) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_0, TriggerCapture);
        unsafe { f() };
        Ok(())
    }

    pub fn trigger_multi_frame_capture(&self, frames: u32) -> Result<(), InAppError> {
        let f = api_fn!(self, V1_1, TriggerMultiFrameCapture);
        unsafe { f(frames) };
        Ok(())
    }

    /// Starts a capture and ends it on drop, using the same device and window.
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

    /// Starts a manual capture unless RenderDoc reports one already in progress.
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

    pub fn is_frame_capturing(&self) -> Result<bool, InAppError> {
        let f = api_fn!(self, V1_0, IsFrameCapturing);
        Ok(unsafe { f() } == 1)
    }

    pub fn get_num_captures(&self) -> Result<u32, InAppError> {
        let f = api_fn!(self, V1_0, GetNumCaptures);
        Ok(unsafe { f() })
    }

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

    pub fn get_capture_info(&self, idx: u32) -> Result<(PathBuf, SystemTime), InAppError> {
        let (path, timestamp_s) = self.get_capture(idx)?;
        Ok((
            PathBuf::from(path),
            UNIX_EPOCH + Duration::from_secs(timestamp_s),
        ))
    }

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

/// Ends the capture on drop. Call [Self::finish] to observe the result.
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
    /// A native false result consumes the guard just like a successful discard.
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
