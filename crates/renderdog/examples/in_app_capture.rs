use renderdog::{InAppError, RenderDocInApp};

fn main() -> Result<(), InAppError> {
    // An explicit argument opts into loading a trusted RenderDoc library.
    let rd = match std::env::args_os().nth(1) {
        Some(path) => RenderDocInApp::load(path)?,
        None => match RenderDocInApp::connect_injected() {
            Ok(rd) => rd,
            Err(InAppError::NotAvailable) => {
                eprintln!("Launch under RenderDoc or supply a trusted library path.");
                return Ok(());
            }
            Err(error) => return Err(error),
        },
    };

    // In an application, initialize the graphics device before this block.
    let capture = rd.start_frame_capture_guard(None, None)?;
    if rd.is_frame_capturing()? {
        match rd.set_capture_title("Main pass") {
            Ok(()) | Err(InAppError::UnsupportedApiVersion { .. }) => {}
            Err(error) => return Err(error),
        }
        // Record and submit the frame here.
    }
    if !capture.finish()? {
        eprintln!("No frame saved. This standalone example has no graphics device.");
    }
    Ok(())
}
