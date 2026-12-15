#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::TcpListener;
use std::time::Duration;

use inference_core::PortProbe;
use inference_edges::TcpPortProbe;

#[test]
fn tcp_port_probe_detects_bound_and_unbound_ports() {
    let probe = TcpPortProbe::with_timeout(Duration::from_millis(150));
    assert!(!probe.is_ready(0), "port 0 should never be reported ready");

    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral listener");
    let port = listener.local_addr().expect("local addr").port();

    assert!(
        probe.is_ready(port),
        "probe should return true for a bound loopback listener"
    );

    drop(listener);

    assert!(
        !probe.is_ready(port),
        "probe should return false once the listener is closed"
    );
}
