use super::*;

#[cfg(windows)]
use windows_sys::Win32::{
    Foundation::{FARPROC, FreeLibrary, GetLastError, HMODULE},
    System::LibraryLoader::{GetModuleHandleExW, GetProcAddress, LoadLibraryW},
};

#[cfg(target_os = "linux")]
const CANDIDATES: [&str; 2] = ["librenderdoc.so", "librenderdoc.so.1"];

/// Owns one loader reference, including on the already-loaded path.
#[derive(Debug)]
pub(super) struct LibraryGuard {
    #[cfg(windows)]
    module: HMODULE,
    #[cfg(target_os = "linux")]
    library: libloading::Library,
}

#[cfg(windows)]
impl Drop for LibraryGuard {
    fn drop(&mut self) {
        // SAFETY: Both acquisition paths return one owned reference on success.
        unsafe { FreeLibrary(self.module) };
    }
}

impl RenderDocInApp {
    /// Connects only to a RenderDoc module already present in this process.
    ///
    /// Never loads an unloaded module. A successful connection cannot prove that an
    /// external launcher injected it. Application code may have loaded it earlier.
    /// A module reference is held for the lifetime of this connection. Returns
    /// [InAppError::NotAvailable] outside Windows and Linux or if no module is present.
    pub fn connect_injected() -> Result<Self, InAppError> {
        #[cfg(windows)]
        {
            let mut module = 0;
            // Flags = 0 acquires a reference atomically with the lookup.
            let found =
                unsafe { GetModuleHandleExW(0, windows_sys::w!("renderdoc.dll"), &mut module) };
            if found == 0 {
                return Err(InAppError::NotAvailable);
            }
            Self::connect(LibraryGuard { module })
        }
        #[cfg(target_os = "linux")]
        {
            use libloading::os::unix;
            let flags = unix::RTLD_LAZY | unix::RTLD_LOCAL | libc::RTLD_NOLOAD;
            for name in CANDIDATES {
                if let Ok(lib) = unsafe { unix::Library::open(Some(name), flags) } {
                    return Self::connect(LibraryGuard {
                        library: lib.into(),
                    });
                }
            }
            Err(InAppError::NotAvailable)
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        Err(InAppError::NotAvailable)
    }

    /// Explicitly loads RenderDoc on Windows or Linux. Loading executes native code.
    /// Use an absolute path to a trusted, ABI-compatible RenderDoc build.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, InAppError> {
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            let mut wide: Vec<_> = path.as_ref().as_os_str().encode_wide().collect();
            if wide.contains(&0) {
                return Err(InAppError::InteriorNul);
            }
            wide.push(0);
            let module = unsafe { LoadLibraryW(wide.as_ptr()) };
            if module == 0 {
                return Err(InAppError::LoadLibraryFailed(unsafe { GetLastError() }));
            }
            Self::connect(LibraryGuard { module })
        }
        #[cfg(target_os = "linux")]
        {
            let library = unsafe { libloading::Library::new(path.as_ref()) }
                .map_err(|e| InAppError::DynamicLoadFailed(e.to_string()))?;
            Self::connect(LibraryGuard { library })
        }
        #[cfg(not(any(windows, target_os = "linux")))]
        {
            let _ = path;
            Err(InAppError::NotAvailable)
        }
    }

    /// Loads RenderDoc by name. Only use with a trusted library search path.
    pub fn load_default() -> Result<Self, InAppError> {
        #[cfg(windows)]
        return Self::load("renderdoc.dll");
        #[cfg(target_os = "linux")]
        return match Self::load(CANDIDATES[0]) {
            Err(InAppError::DynamicLoadFailed(_)) => Self::load(CANDIDATES[1]),
            result => result,
        };
        #[cfg(not(any(windows, target_os = "linux")))]
        Err(InAppError::NotAvailable)
    }

    /// Tries [Self::connect_injected] first and opts into [Self::load_default]
    /// only when no module was found. Preserves errors from an existing module.
    pub fn connect_or_load_default() -> Result<Self, InAppError> {
        match Self::connect_injected() {
            Err(InAppError::NotAvailable) => Self::load_default(),
            result => result,
        }
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn connect(guard: LibraryGuard) -> Result<Self, InAppError> {
        // SAFETY: RenderDoc exports this C signature. The guard outlives all API calls.
        #[cfg(windows)]
        let get_api = unsafe {
            let proc = GetProcAddress(guard.module, c"RENDERDOC_GetAPI".as_ptr().cast());
            std::mem::transmute::<FARPROC, sys::pRENDERDOC_GetAPI>(proc)
        };
        #[cfg(target_os = "linux")]
        let get_api = unsafe {
            *guard
                .library
                .get::<sys::pRENDERDOC_GetAPI>(c"RENDERDOC_GetAPI".to_bytes_with_nul())
                .map_err(|e| InAppError::GetApiSymbolLoadFailed(e.to_string()))?
        };
        let get_api = get_api.ok_or(InAppError::MissingGetApi)?;
        // renderdoc_app.h explicitly forbids concurrent GetAPI calls.
        static NEGOTIATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _lock = NEGOTIATE.lock().unwrap_or_else(|e| e.into_inner());
        let preferred = [
            Version::eRENDERDOC_API_Version_1_7_0,
            Version::eRENDERDOC_API_Version_1_6_0,
            Version::eRENDERDOC_API_Version_1_5_0,
            Version::eRENDERDOC_API_Version_1_4_2,
            Version::eRENDERDOC_API_Version_1_4_1,
            Version::eRENDERDOC_API_Version_1_4_0,
            Version::eRENDERDOC_API_Version_1_3_0,
            Version::eRENDERDOC_API_Version_1_2_0,
            Version::eRENDERDOC_API_Version_1_1_2,
            Version::eRENDERDOC_API_Version_1_1_1,
            Version::eRENDERDOC_API_Version_1_1_0,
            Version::eRENDERDOC_API_Version_1_0_2,
            Version::eRENDERDOC_API_Version_1_0_1,
            Version::eRENDERDOC_API_Version_1_0_0,
        ];
        for version in preferred {
            let mut out = std::ptr::null_mut();
            if unsafe { get_api(version, &mut out) } == 1
                && let Some(api) = NonNull::new(out)
            {
                return Ok(Self {
                    api,
                    _guard: Some(guard),
                    requested_version: version,
                    _not_sync: Cell::new(()),
                });
            }
        }
        Err(InAppError::GetApiFailedAllVersions)
    }
}
