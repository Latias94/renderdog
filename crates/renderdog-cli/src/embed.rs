//! Private state files and content-addressed Python workers.
use crate::Result;
use sha2::{Digest, Sha256};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

const WORKERS: [(&str, &str); 3] = [
    (
        "renderdog_daemon.py",
        include_str!("../python/renderdog_daemon.py"),
    ),
    (
        "renderdog_handlers.py",
        include_str!("../python/renderdog_handlers.py"),
    ),
    (
        "trigger_capture.py",
        include_str!("../python/trigger_capture.py"),
    ),
];

pub fn random_hex<const N: usize>() -> Result<String> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|e| io::Error::other(e.to_string()))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn verify(path: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    if (directory && !m.is_dir()) || (!directory && !m.is_file()) {
        return Err(format!("unexpected file type at {}", path.display()).into());
    }
    #[cfg(unix)]
    {
        let mode = if directory { 0o700 } else { 0o600 };
        // SAFETY: geteuid takes no arguments and has no preconditions.
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7777 != mode {
            return Err(format!(
                "{} must be owned by this user with mode {mode:o}",
                path.display()
            )
            .into());
        }
    }
    Ok(())
}

pub fn private_dir(path: &Path) -> Result<()> {
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    builder.mode(0o700);
    builder.recursive(true).create(path)?;
    verify(path, true)
}

pub fn private_file(path: &Path, exclusive: bool) -> Result<File> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .create(true)
        .create_new(exclusive);
    #[cfg(unix)]
    options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    let file = options.open(path)?;
    verify(path, false)?;
    Ok(file)
}

pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = private_file(path, true)?;
    if let Err(e) = f.write_all(bytes).and_then(|_| f.sync_all()) {
        drop(f);
        let _ = fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", random_hex::<16>()?));
    write_new(&tmp, bytes)?;
    for retry in 0.. {
        match fs::rename(&tmp, path) {
            Ok(()) => break,
            Err(e)
                if cfg!(windows) && retry < 8 && matches!(e.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(10 << retry.min(4)))
            }
            Err(e) => {
                let _ = fs::remove_file(tmp);
                return Err(e.into());
            }
        }
    }
    Ok(())
}

pub fn materialize(root: &Path) -> Result<PathBuf> {
    let mut hash = Sha256::new();
    for (name, src) in WORKERS {
        hash.update(name);
        hash.update([0]);
        hash.update(src);
        hash.update([0]);
    }
    let parent = root.join("worker");
    private_dir(&parent)?;
    let dir = parent.join(&format!("{:x}", hash.finalize())[..16]);
    private_dir(&dir)?;
    for (name, src) in WORKERS {
        let path = dir.join(name);
        if path.try_exists()? {
            verify(&path, false)?;
            if fs::read(&path)? == src.as_bytes() {
                continue;
            }
        }
        atomic_write(&path, src.as_bytes())?;
    }
    Ok(dir)
}

pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(root: &Path) -> Result<Self> {
        let path = root.join(format!("tmp-{}", random_hex::<16>()?));
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path)?;
        Ok(Self(path))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_worker_cache_repairs_changed_contents() {
        let tmp = Scratch::new(&std::env::temp_dir()).unwrap();
        let dir = materialize(&tmp.0).unwrap();
        let file = dir.join(WORKERS[0].0);
        assert!(write_new(&file, b"duplicate").is_err());
        fs::write(&file, b"changed").unwrap();
        assert_eq!(dir, materialize(&tmp.0).unwrap());
        for (name, src) in WORKERS {
            assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), src);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(file, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(materialize(&tmp.0).is_err());
        }
    }
}
