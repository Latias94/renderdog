use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle};
use thiserror::Error;

use crate::{
    FrameCaptureGuard, InAppError, RENDERDOC_DevicePointer, RENDERDOC_WindowHandle, RenderDocInApp,
};

/// Failure to obtain a concrete native window handle for RenderDoc.
#[derive(Debug, Error)]
pub enum WindowHandleError {
    /// Failed to retrieve the raw window handle from the windowing backend.
    #[error(transparent)]
    Handle(#[from] HandleError),
    /// The windowing backend is not supported by RenderDoc's in-app window handle API.
    #[error("unsupported RenderDoc window system: {0}")]
    Unsupported(&'static str),
    /// The underlying native window ID was null and would have acted as a RenderDoc wildcard.
    #[error("a null window handle would select a wildcard")]
    Null,
}

/// Converts a Win32 HWND or an Xlib/Xcb window ID. The result is borrowed
/// from the window. Keep it alive while using the handle with RenderDoc.
pub fn window_handle_from_raw(
    window: &impl HasWindowHandle,
) -> Result<RENDERDOC_WindowHandle, WindowHandleError> {
    use RawWindowHandle::*;
    let id = match window.window_handle()?.as_raw() {
        Win32(w) => w.hwnd.get() as usize,
        Xlib(w) => w.window as usize,
        Xcb(w) => w.window.get() as usize,
        other => {
            return Err(WindowHandleError::Unsupported(match other {
                Wayland(_) => "Wayland",
                AppKit(_) => "AppKit",
                UiKit(_) => "UIKit",
                Web(_) | WebCanvas(_) | WebOffscreenCanvas(_) => "Web",
                _ => "unknown",
            }));
        }
    };
    if id == 0 {
        return Err(WindowHandleError::Null);
    }
    Ok(id as RENDERDOC_WindowHandle)
}

impl RenderDocInApp {
    /// Starts a manual capture of the specified window.
    pub fn start_frame_capture_window(
        &self,
        device: Option<RENDERDOC_DevicePointer>,
        window: &impl HasWindowHandle,
    ) -> Result<(), InAppError> {
        self.start_frame_capture(device, Some(window_handle_from_raw(window)?))
    }

    /// Captures the specified window, borrowing it until capture ends.
    pub fn start_frame_capture_window_guard<'a>(
        &'a self,
        device: Option<RENDERDOC_DevicePointer>,
        window: &'a impl HasWindowHandle,
    ) -> Result<FrameCaptureGuard<'a>, InAppError> {
        self.start_frame_capture_guard(device, Some(window_handle_from_raw(window)?))
    }

    /// Ends a manual capture of the specified window.
    pub fn end_frame_capture_window(
        &self,
        device: Option<RENDERDOC_DevicePointer>,
        window: &impl HasWindowHandle,
    ) -> Result<bool, InAppError> {
        self.end_frame_capture(device, Some(window_handle_from_raw(window)?))
    }

    /// Discards a manual capture of the specified window (API 1.4+).
    pub fn discard_frame_capture_window(
        &self,
        device: Option<RENDERDOC_DevicePointer>,
        window: &impl HasWindowHandle,
    ) -> Result<bool, InAppError> {
        self.discard_frame_capture(device, Some(window_handle_from_raw(window)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use raw_window_handle::{
        WaylandWindowHandle, Win32WindowHandle, WindowHandle, XcbWindowHandle, XlibWindowHandle,
    };
    use std::{
        num::{NonZeroIsize, NonZeroU32},
        ptr::NonNull,
    };

    struct Mock(RawWindowHandle);

    impl HasWindowHandle for Mock {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            // SAFETY: IDs are opaque. The Wayland mock borrows live storage
            // throughout the conversion and is never passed to a native API.
            Ok(unsafe { WindowHandle::borrow_raw(self.0) })
        }
    }

    #[test]
    fn native_window_ids_round_trip() {
        for (raw, id) in [
            (
                Win32WindowHandle::new(NonZeroIsize::new(42).unwrap()).into(),
                42,
            ),
            (XlibWindowHandle::new(54).into(), 54),
            (
                XcbWindowHandle::new(NonZeroU32::new(67).unwrap()).into(),
                67,
            ),
        ] {
            assert_eq!(window_handle_from_raw(&Mock(raw)).unwrap().addr(), id);
        }
    }

    #[test]
    fn unsupported_or_null_handles_never_become_wildcards() {
        let mut surface = 0u8;
        let wayland = WaylandWindowHandle::new(NonNull::from(&mut surface).cast());
        assert!(matches!(
            window_handle_from_raw(&Mock(wayland.into())),
            Err(WindowHandleError::Unsupported("Wayland"))
        ));
        assert!(matches!(
            window_handle_from_raw(&Mock(XlibWindowHandle::new(0).into())),
            Err(WindowHandleError::Null)
        ));
    }
}
