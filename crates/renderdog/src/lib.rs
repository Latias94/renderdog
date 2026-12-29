#![doc = include_str!("../README.md")]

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

pub type SysCaptureOption = RENDERDOC_CaptureOption;
pub type SysInputButton = RENDERDOC_InputButton;
pub type SysDevicePointer = RENDERDOC_DevicePointer;
pub type SysWindowHandle = RENDERDOC_WindowHandle;
