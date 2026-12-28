use crate::{AiEvent, CompletionRequest, Message, OpenAiProvider, Provider};
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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
