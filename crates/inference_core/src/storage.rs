use inference_types::{DiskUsage, StorageInfo};

/// Queries raw filesystem capacity for the volume hosting the inference directory.
pub trait StorageMonitor: Send + Sync {
    /// Return raw disk capacity metrics for the configured inference directory,
    /// or `None` if unavailable on this platform.
    fn disk_usage(&self) -> Option<DiskUsage>;
}

/// Combine raw filesystem usage with the summed size of discovered model directories.
pub fn build_storage_info(disk: DiskUsage, models_bytes: u64) -> StorageInfo {
    let other_used_bytes = disk.used_bytes.saturating_sub(models_bytes);
    StorageInfo {
        path: disk.path,
        total_bytes: disk.total_bytes,
        used_bytes: disk.used_bytes,
        models_bytes,
        other_used_bytes,
        available_bytes: disk.available_bytes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_other_used_bytes_from_disk_and_models() {
        let disk = DiskUsage {
            path: "/srv/inference".to_string(),
            total_bytes: 1_000,
            used_bytes: 600,
            available_bytes: 400,
        };
        let info = build_storage_info(disk, 250);
        assert_eq!(info.path, "/srv/inference");
        assert_eq!(info.total_bytes, 1_000);
        assert_eq!(info.used_bytes, 600);
        assert_eq!(info.models_bytes, 250);
        assert_eq!(info.other_used_bytes, 350);
        assert_eq!(info.available_bytes, 400);
    }

    #[test]
    fn saturates_other_used_bytes_when_models_exceed_reported_used() {
        let disk = DiskUsage {
            path: "/srv/inference".to_string(),
            total_bytes: 1_000,
            used_bytes: 200,
            available_bytes: 800,
        };
        let info = build_storage_info(disk, 500);
        assert_eq!(info.models_bytes, 500);
        assert_eq!(info.other_used_bytes, 0);
    }
}
