#![allow(clippy::unwrap_used, clippy::expect_used, clippy::disallowed_methods)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use inference_core::OpenAiChatClient;
use inference_edges::HttpOpenAiChatClient;
use inference_types::{ChatMessage, DomainError};
use serde_json::Value;

fn read_http_request(stream: &mut TcpStream) -> (String, String, String) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let mut header_end = None;
    let mut content_length = 0usize;

    loop {
        let n = stream.read(&mut chunk).expect("read request bytes");
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);

        if header_end.is_none() {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                header_end = Some(pos + 4);
                let headers_str = String::from_utf8_lossy(&buf[..pos]);
                for line in headers_str.lines() {
                    let lower = line.to_ascii_lowercase();
                    if let Some(val) = lower.strip_prefix("content-length:") {
                        content_length = val.trim().parse().unwrap_or(0);
                    }
                }
            }
        }

        if let Some(end) = header_end {
            if buf.len() >= end + content_length {
                break;
            }
        }
    }

    let end = header_end.unwrap_or(buf.len());
    let headers_str = String::from_utf8_lossy(&buf[..end]).to_string();
    let body = String::from_utf8_lossy(&buf[end..]).to_string();

    let mut request_line = headers_str
        .lines()
        .next()
        .unwrap_or_default()
        .split_whitespace();
    let method = request_line.next().unwrap_or_default().to_string();
    let path = request_line.next().unwrap_or_default().to_string();

    (method, path, body)
}

fn write_http_response(stream: &mut TcpStream, status_line: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(response.as_bytes())
        .expect("write response");
    let _ = stream.flush();
}

fn spawn_one_shot_server<F>(handler: F) -> (u16, thread::JoinHandle<()>)
where
    F: FnOnce(String, String, String) -> (&'static str, String) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock server");
    listener
        .set_nonblocking(true)
        .expect("set listener nonblocking");
    let port = listener.local_addr().expect("local addr").port();
    let handle = thread::spawn(move || {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                    if std::time::Instant::now() >= deadline {
                        return;
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => return,
            }
        };
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let (method, path, body) = read_http_request(&mut stream);
        let (status, resp_body) = handler(method, path, body);
        write_http_response(&mut stream, status, &resp_body);
    });
    (port, handle)
}

#[test]
fn check_available_returns_first_model_id_on_200() {
    let (port, handle) = spawn_one_shot_server(|method, path, _| {
        assert_eq!(method, "GET");
        assert_eq!(path, "/v1/models");
        (
            "200 OK",
            r#"{"object":"list","data":[{"id":"qwen2.5-7b-instruct"},{"id":"second-model"}]}"#
                .to_string(),
        )
    });

    let client =
        HttpOpenAiChatClient::with_timeouts(Duration::from_secs(2), Duration::from_secs(5));
    let model_id = client.check_available(port);
    handle.join().expect("server thread");

    assert_eq!(model_id.as_deref(), Some("qwen2.5-7b-instruct"));
}

#[test]
fn check_available_returns_empty_some_on_200_without_models() {
    let (port, handle) = spawn_one_shot_server(|_, _, _| ("200 OK", r#"{"data":[]}"#.to_string()));

    let client =
        HttpOpenAiChatClient::with_timeouts(Duration::from_secs(2), Duration::from_secs(5));
    let model_id = client.check_available(port);
    handle.join().expect("server thread");

    assert_eq!(model_id.as_deref(), Some(""));
}

#[test]
fn check_available_returns_none_on_500_or_closed_port() {
    let (port_500, handle) = spawn_one_shot_server(|_, _, _| {
        (
            "500 Internal Server Error",
            r#"{"error":"loading"}"#.to_string(),
        )
    });

    let client =
        HttpOpenAiChatClient::with_timeouts(Duration::from_millis(500), Duration::from_secs(5));
    assert_eq!(client.check_available(port_500), None);
    handle.join().expect("server thread");

    // Bind and immediately drop a listener to obtain a closed loopback port.
    let closed_port = {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
        listener.local_addr().expect("local addr").port()
    };
    assert_eq!(client.check_available(closed_port), None);
}

#[test]
fn chat_sends_non_streaming_request_and_parses_reply_and_latency() {
    let (port, handle) = spawn_one_shot_server(|method, path, body| {
        assert_eq!(method, "POST");
        assert_eq!(path, "/v1/chat/completions");

        let parsed: Value = serde_json::from_str(&body).expect("valid JSON request");
        assert_eq!(parsed["model"], "qwen2.5-7b-instruct");
        assert_eq!(parsed["stream"], false);
        assert_eq!(parsed["messages"][0]["role"], "user");
        assert_eq!(parsed["messages"][0]["content"], "Say hi");

        (
            "200 OK",
            r#"{"id":"chatcmpl-1","model":"qwen2.5-7b-instruct","choices":[{"index":0,"message":{"role":"assistant","content":"Hi there!"}}]}"#.to_string(),
        )
    });

    let client =
        HttpOpenAiChatClient::with_timeouts(Duration::from_secs(2), Duration::from_secs(5));
    let resp = client
        .chat(
            port,
            "qwen2.5-7b-instruct",
            &[ChatMessage {
                role: "user".to_string(),
                content: "Say hi".to_string(),
            }],
        )
        .expect("chat succeeds");
    handle.join().expect("server thread");

    assert_eq!(resp.reply, "Hi there!");
    assert_eq!(resp.model, "qwen2.5-7b-instruct");
    assert!(resp.latency_ms < 5_000);
}

#[test]
fn chat_returns_domain_error_on_http_500_and_malformed_json() {
    let (port_500, handle_500) = spawn_one_shot_server(|_, _, _| {
        (
            "500 Internal Server Error",
            r#"{"error":{"message":"context overflow"}}"#.to_string(),
        )
    });

    let client =
        HttpOpenAiChatClient::with_timeouts(Duration::from_secs(2), Duration::from_secs(5));
    let messages = vec![ChatMessage {
        role: "user".to_string(),
        content: "hello".to_string(),
    }];

    let err_500 = client
        .chat(port_500, "test-model", &messages)
        .expect_err("500 should fail");
    handle_500.join().expect("server thread 500");
    match err_500 {
        DomainError::Chat(msg) => {
            assert!(msg.contains("500"), "unexpected error message: {msg}");
            assert!(msg.contains("context overflow"));
        }
        other => panic!("expected DomainError::Chat, got {other:?}"),
    }

    let (port_bad, handle_bad) =
        spawn_one_shot_server(|_, _, _| ("200 OK", r#"{"choices":[]}"#.to_string()));
    let err_bad = client
        .chat(port_bad, "test-model", &messages)
        .expect_err("missing choice should fail");
    handle_bad.join().expect("server thread bad");
    assert!(matches!(err_bad, DomainError::Chat(_)));
}
