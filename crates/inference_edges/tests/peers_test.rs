#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

use std::io::{Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use inference_core::PeerClient;
use inference_edges::HttpPeerClient;

fn spawn_one_shot_http_server(status_line: &'static str, body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock peer server");
    let addr = listener.local_addr().expect("local addr");

    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });

    format!("http://{addr}")
}

#[test]
fn http_peer_client_fetches_valid_node_info() {
    let base_url = spawn_one_shot_http_server(
        "200 OK",
        r#"{"name":"GPU Host A","icon":"nvidia","iconUrl":"/api/v1/icon"}"#,
    );
    let client = HttpPeerClient::with_timeout(Duration::from_secs(2));
    let node = client
        .fetch_node(&base_url)
        .expect("expected valid NodeInfo");

    assert_eq!(node.name, "GPU Host A");
    assert_eq!(node.icon, "nvidia");
    assert_eq!(node.icon_url, "/api/v1/icon");
}

#[test]
fn http_peer_client_returns_none_on_http_error_or_bad_json() {
    let err_url = spawn_one_shot_http_server("500 Internal Server Error", r#"{"error":"boom"}"#);
    let client = HttpPeerClient::with_timeout(Duration::from_secs(2));
    assert!(client.fetch_node(&err_url).is_none());

    let bad_json_url = spawn_one_shot_http_server("200 OK", "not-json");
    assert!(client.fetch_node(&bad_json_url).is_none());
}

#[test]
fn http_peer_client_returns_none_when_unreachable() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
    let addr = listener.local_addr().expect("local addr");
    drop(listener);

    let client = HttpPeerClient::with_timeout(Duration::from_millis(300));
    assert!(client.fetch_node(&format!("http://{addr}")).is_none());
}
