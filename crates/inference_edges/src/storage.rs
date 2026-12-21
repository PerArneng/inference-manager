use std::path::{Path, PathBuf};

use inference_core::StorageMonitor;
use inference_types::DiskUsage;

/// Filesystem-backed [`StorageMonitor`] querying volume capacity via Unix `statvfs`.
#[derive(Debug, Clone)]
pub struct FsStorageMonitor {
    path: PathBuf,
}

impl FsStorageMonitor {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl StorageMonitor for FsStorageMonitor {
    fn disk_usage(&self) -> Option<DiskUsage> {
        let existing = nearest_existing_path(&self.path)?;
        query_statvfs(&existing)
    }
}

fn nearest_existing_path(path: &Path) -> Option<PathBuf> {
    for ancestor in path.ancestors() {
        if !ancestor.as_os_str().is_empty() && ancestor.exists() {
            return Some(ancestor.to_path_buf());
        }
    }
    None
}

#[cfg(unix)]
#[allow(unsafe_code, clippy::unnecessary_cast)]
fn query_statvfs(path: &Path) -> Option<DiskUsage> {
    use std::ffi::CString;
    use std::mem::MaybeUninit;
    use std::os::unix::ffi::OsStrExt;

    let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut stat = MaybeUninit::<libc::statvfs>::zeroed();
    let rc = unsafe { libc::statvfs(c_path.as_ptr(), stat.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }

    let stat = unsafe { stat.assume_init() };
    let frsize = stat.f_frsize as u64;
    let bsize = stat.f_bsize as u64;
    let block_size = if frsize > 0 { frsize } else { bsize };
    if block_size == 0 {
        return None;
    }

    let blocks = stat.f_blocks as u64;
    let bfree = stat.f_bfree as u64;
    let bavail = stat.f_bavail as u64;

    let total_bytes = block_size.saturating_mul(blocks);
    let free_bytes = block_size.saturating_mul(bfree);
    let available_bytes = block_size.saturating_mul(bavail);
    let used_bytes = total_bytes.saturating_sub(free_bytes);

    Some(DiskUsage {
        path: path.to_string_lossy().into_owned(),
        total_bytes,
        used_bytes,
        available_bytes,
    })
}

#[cfg(not(unix))]
fn query_statvfs(_path: &Path) -> Option<DiskUsage> {
    None
}
