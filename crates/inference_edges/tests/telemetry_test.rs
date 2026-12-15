#![allow(clippy::expect_used)]

use inference_core::SystemMonitor;
use inference_edges::OsSystemMonitor;

#[test]
fn os_system_monitor_live_snapshot_smoke() {
    let monitor = OsSystemMonitor::new();
    let timestamp = 1_750_000_000;
    let snapshot = monitor
        .snapshot(timestamp)
        .expect("OsSystemMonitor::snapshot should succeed on local machine");

    assert_eq!(snapshot.collected_at_unix_secs, timestamp);
    assert!(
        snapshot.memory.total_bytes > 0,
        "expected non-zero host memory total on local machine, got {:?}",
        snapshot.memory
    );
    assert!(
        snapshot.memory.used_bytes <= snapshot.memory.total_bytes,
        "used_bytes ({}) must not exceed total_bytes ({})",
        snapshot.memory.used_bytes,
        snapshot.memory.total_bytes
    );

    for gpu in &snapshot.gpus {
        assert!(!gpu.name.is_empty(), "GPU name must not be empty");
        if gpu.unified_memory {
            assert_eq!(
                gpu.memory_total_bytes,
                Some(snapshot.memory.total_bytes),
                "unified-memory GPU should link host memory total"
            );
        }
        if let Some(util) = gpu.gpu_utilization_percent {
            assert!(
                (0.0..=100.0).contains(&util),
                "GPU utilization must be in 0..=100, got {util}"
            );
        }
        if let Some(temp) = gpu.temperature_celsius {
            assert!(
                (0.0..=130.0).contains(&temp),
                "GPU temperature must be in 0..=130 C, got {temp}"
            );
        }
    }
}
