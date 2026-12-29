use renderdog::{CaptureOption, InAppError, InputButton, OverlayBits, RenderDocInApp};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let rd = match RenderDocInApp::connect_injected() {
        Ok(rd) => rd,
        Err(InAppError::NotAvailable) => return Ok(()),
        Err(error) => return Err(Box::new(error)),
    };

    let (major, minor, patch) = rd.get_api_version()?;
    println!("RenderDoc API: {major}.{minor}.{patch}");
    println!("Requested version: {:?}", rd.requested_version());

    rd.set_capture_file_path_template("captures/main")?;

    // Capture options: set a few safe defaults.
    rd.set_capture_option_u32(CaptureOption::ApiValidation, 1)?;
    rd.set_capture_option_u32(CaptureOption::CaptureCallstacks, 1)?;
    rd.set_capture_option_u32(CaptureOption::DelayForDebugger, 0)?;

    // Overlay: keep it minimal (enabled + capture list).
    rd.mask_overlay_bits_flags(
        OverlayBits::empty(),
        OverlayBits::ENABLED | OverlayBits::CAPTURE_LIST,
    )?;

    // Optional: configure hotkeys for capture/focus toggle.
    rd.set_capture_keys(&[InputButton::F12])?;
    rd.set_focus_toggle_keys(&[InputButton::F11])?;

    println!("Configured capture template/options/overlay.");
    println!("Press F12 in your application (if supported) or call TriggerCapture in code.");

    Ok(())
}
