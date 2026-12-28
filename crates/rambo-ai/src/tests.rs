use crate::{AiEvent, CompletionRequest, Message, OpenAiProvider, Provider};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Mock that mimics real OpenAI-compatible servers: the usage chunk is
/// only sent when the request sets stream_options.include_usage.
async fn mock_server_gated_usage() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        // Read until the full request body (Content-Length) has arrived:
        // headers and body may arrive in separate packets.
        let mut req_bytes: Vec<u8> = Vec::new();
        let mut buf = [0u8; 8192];
        loop {
            match tokio::time::timeout(std::time::Duration::from_millis(300), sock.read(&mut buf)).await {
                Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
                Ok(Ok(n)) => {
                    req_bytes.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req_bytes).into_owned();
                    let cl_done = text.find("\r\n\r\n").map(|pos| {
                        let want: Option<usize> = text[..pos]
                            .lines()
                            .find_map(|l| {
                                let l = l.to_ascii_lowercase();
                                l.strip_prefix("content-length:").and_then(|v| v.trim().parse().ok())
                            });
                        want.map(|w| text.len() - (pos + 4) >= w).unwrap_or(false)
                    }).unwrap_or(false);
                    // Chunked requests (reqwest default) end with a 0 chunk.
                    let done = cl_done || text.ends_with("0\r\n\r\n");
                    if done || req_bytes.len() > 65536 {
                        break;
                    }
                }
            }
        }
        let req = String::from_utf8_lossy(&req_bytes).into_owned();
        let usage = if req.contains("include_usage") {
            ",\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}"
        } else {
            ""
        };
        let mut body = String::from(
            "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]",
        );
        body.push_str(usage);
        body.push_str("}\n\ndata: [DONE]\n\n");
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn requests_and_parses_stream_usage() {
    let base = mock_server_gated_usage().await;
    let p = OpenAiProvider::new(base, Some("k".into()));
    let req = CompletionRequest {
        model: "mock".into(),
        system: None,
        messages: vec![Message::User { content: "hi".into() }],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };
    let mut rx = p.stream(req).await.unwrap();
    let mut usage = Default::default();
    while let Some(ev) = rx.recv().await {
        if let AiEvent::Done { usage: u, .. } = ev {
            usage = u;
        }
    }
    assert_eq!(usage.input_tokens, 10);
    assert_eq!(usage.output_tokens, 5);
}

async fn mock_server(body: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 4096];
        let _ = sock.read(&mut buf).await;
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });
    format!("http://{addr}/v1")
}

#[tokio::test]
async fn streams_text_and_tool_call() {
    let sse = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_1\",\"function\":{\"name\":\"read\",\"arguments\":\"{\\\"path\\\":\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"\\\"a.txt\\\"}\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}],\"usage\":{\"prompt_tokens\":10,\"completion_tokens\":5}}\n\n",
        "data: [DONE]\n\n"
    );
    let base = mock_server(sse).await;
    let p = OpenAiProvider::new(base, Some("k".into()));
    let req = CompletionRequest {
        model: "mock".into(),
        system: Some("sys".into()),
        messages: vec![Message::User { content: "hi".into() }],
        tools: vec![],
        temperature: None,
        max_tokens: None,
    };
    let mut rx = p.stream(req).await.unwrap();
    let mut text = String::new();
    let mut calls = vec![];
    let mut usage = Default::default();
    while let Some(ev) = rx.recv().await {
        match ev {
            AiEvent::TextDelta(t) => text.push_str(&t),
            AiEvent::ToolCall(c) => calls.push(c),
            AiEvent::Done { usage: u, .. } => usage = u,
            _ => {}
        }
    }
    assert_eq!(text, "Hello");
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].name, "read");
    assert_eq!(calls[0].arguments, json!({"path": "a.txt"}));
    assert_eq!(usage.input_tokens, 10);
    assert_eq!(usage.output_tokens, 5);
}
