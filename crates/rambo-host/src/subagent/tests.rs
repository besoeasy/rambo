use super::*;
use serde_json::json;
use std::sync::Mutex;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn filters_tools_by_mode() {
    for name in ["read", "grep", "git_diff", "lsp_references"] {
        assert!(tool_allowed(name, SubagentMode::Explore), "{name}");
        assert!(tool_allowed(name, SubagentMode::Plan), "{name}");
    }
    for name in ["write", "edit", "bash", "terminal", "execute", "install_tool"] {
        assert!(!tool_allowed(name, SubagentMode::Explore), "{name}");
        assert!(!tool_allowed(name, SubagentMode::Plan), "{name}");
        assert!(tool_allowed(name, SubagentMode::Build), "{name}");
    }
    for mode in [SubagentMode::Explore, SubagentMode::Plan, SubagentMode::Build] {
        assert!(!tool_allowed("task", mode));
        assert!(!tool_allowed("question", mode));
    }
}

#[test]
fn collects_paths_from_file_tools_and_patches() {
    let messages = vec![
        Message::user("go"),
        Message::Assistant {
            content: String::new(),
            tool_calls: vec![
                rambo_ai::ToolCall {
                    id: "1".into(),
                    name: "read".into(),
                    arguments: json!({"path": "src/lib.rs"}),
                },
                rambo_ai::ToolCall {
                    id: "2".into(),
                    name: "patch".into(),
                    arguments: json!({"patch": "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n--- /dev/null\n+++ b/new.txt\n"}),
                },
            ],
        },
    ];
    let files = collect_key_files(&messages);
    assert_eq!(files, vec!["a.txt", "new.txt", "src/lib.rs"]);
}

async fn read_http_request(sock: &mut tokio::net::TcpStream) -> String {
    let mut bytes = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match tokio::time::timeout(std::time::Duration::from_millis(500), sock.read(&mut buf)).await {
            Ok(Ok(0)) | Ok(Err(_)) | Err(_) => break,
            Ok(Ok(n)) => {
                bytes.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&bytes).into_owned();
                if let Some(pos) = text.find("\r\n\r\n") {
                    let headers = &text[..pos];
                    if let Some(want) = headers.lines().find_map(|line| {
                        let lower = line.to_ascii_lowercase();
                        lower
                            .strip_prefix("content-length:")
                            .and_then(|v| v.trim().parse::<usize>().ok())
                    }) {
                        if bytes.len() >= pos + 4 + want {
                            break;
                        }
                    } else if text.ends_with("0\r\n\r\n") {
                        break;
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn explore_runner_calls_provider_with_readonly_tools() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let captured: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let captured_srv = captured.clone();
    let server = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await.unwrap();
        let req = read_http_request(&mut sock).await;
        *captured_srv.lock().unwrap() = Some(req);
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Found the answer.\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":4}}\n\n",
            "data: [DONE]\n\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = sock.write_all(resp.as_bytes()).await;
    });

    let mut settings = Settings::default();
    settings.providers = vec![rambo_host::config::ProviderConfig {
        name: "mock".into(),
        base_url: format!("http://{addr}/v1"),
        api_key: None,
        model: "mock-model".into(),
        priority: 100,
        enabled: true,
    }];
    let paths = Paths::with_root(std::env::temp_dir().join(format!(
        "rambo-subagent-{}",
        std::process::id()
    )));
    let project = std::env::temp_dir();
    let mut tools = rambo_tools::default_tools();
    tools.push(Arc::new(rambo_tools::task::TaskTool));
    let ctx = ToolContext::new(&project);
    let (ptx, mut prx) = tokio::sync::mpsc::unbounded_channel();
    let runner = HostSubagentRunner::new(
        paths,
        settings,
        tools,
        "BASE PROMPT".into(),
        ctx,
        false,
        Some(ptx),
    );
    let outcome = runner
        .run(SubagentRequest {
            call_id: Some("call-42".into()),
            description: "inspect".into(),
            prompt: "Find the answer.".into(),
            mode: SubagentMode::Explore,
            role: None,
        })
        .await
        .unwrap();
    assert_eq!(outcome.summary, "Found the answer.");
    assert_eq!(outcome.tool_calls, 0);
    let mut seen = Vec::new();
    while let Ok(ev) = prx.try_recv() {
        if let AgentEvent::Subagent { call_id, progress } = ev {
            assert_eq!(call_id.as_deref(), Some("call-42"));
            seen.push(progress);
        }
    }
    assert!(matches!(
        seen.first(),
        Some(SubagentProgress::Started { description, mode, .. })
            if description == "inspect" && *mode == SubagentMode::Explore
    ));
    assert!(matches!(
        seen.last(),
        Some(SubagentProgress::Completed { ok: true, detail: Some(d) })
            if d == "Found the answer."
    ));
    server.await.unwrap();

    let req = captured.lock().unwrap().clone().unwrap();
    assert!(req.contains("\"model\":\"mock-model\""), "{req}");
    assert!(req.contains("\"name\":\"read\""), "{req}");
    assert!(!req.contains("\"name\":\"write\""), "{req}");
    assert!(!req.contains("\"name\":\"bash\""), "{req}");
    assert!(!req.contains("\"name\":\"execute\""), "{req}");
    assert!(!req.contains("\"name\":\"task\""), "{req}");
    assert!(req.contains("Read-only research mode"), "{req}");
    assert!(req.contains("do not end with a numbered next-actions list"), "{req}");
}
