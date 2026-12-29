use renderdog::{InAppError, RenderDocInApp};

fn main() -> Result<(), InAppError> {
    match RenderDocInApp::connect_injected() {
        Ok(rd) => {
            let (major, minor, patch) = rd.get_api_version()?;
            println!("RenderDoc is already loaded. API: {major}.{minor}.{patch}");
        }
        Err(InAppError::NotAvailable) => eprintln!("No loaded RenderDoc module found."),
        Err(error) => return Err(error),
    }
    Ok(())
}
