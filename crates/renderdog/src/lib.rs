#![doc(
    html_logo_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg",
    html_favicon_url = "https://raw.githubusercontent.com/Latias94/renderdog/main/assets/icon.svg"
)]
#![doc = include_str!("../README.md")]
#![warn(missing_docs)]

#[cfg(feature = "raw-window-handle")]
mod window;
#[cfg(feature = "raw-window-handle")]
pub use window::*;

mod annotations;
mod in_app;
mod settings;

pub use annotations::*;
pub use in_app::*;
pub use settings::*;

/// Raw FFI capture option enum re-exported from [`renderdog_sys`].
pub type SysCaptureOption = RENDERDOC_CaptureOption;
/// Raw FFI keyboard button enum re-exported from [`renderdog_sys`].
pub type SysInputButton = RENDERDOC_InputButton;
/// Raw FFI graphics device pointer alias re-exported from [`renderdog_sys`].
pub type SysDevicePointer = RENDERDOC_DevicePointer;
/// Raw FFI native window handle alias re-exported from [`renderdog_sys`].
pub type SysWindowHandle = RENDERDOC_WindowHandle;
