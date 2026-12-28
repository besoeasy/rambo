use crate::util::{MAX_OUTPUT_BYTES, truncate};
use rambo_agent::{Tool, ToolContext};
use crate::coding_tools;
use serde_json::json;
use std::fs;

#[tokio::test]
async fn file_tools_roundtrip() {
    let dir = std::env::temp_dir().join(format!("rambo-tools-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ctx = ToolContext::new(&dir);
    let tools = coding_tools();
    let find = |n: &str| tools.iter().find(|t| t.def().name == n).unwrap().clone();

    let r = find("write")
        .execute(&json!({"path": "src/a.txt", "content": "hello\nworld\n"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let r = find("edit")
        .execute(&json!({"path": "src/a.txt", "old_string": "world", "new_string": "rambo"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let r = find("read").execute(&json!({"path": "src/a.txt"}), &ctx).await;
    assert!(r.content.contains("rambo"));
    let r = find("grep").execute(&json!({"pattern": "ram+bo"}), &ctx).await;
    assert!(r.content.contains("a.txt"));
    let r = find("glob").execute(&json!({"pattern": "**/*.txt"}), &ctx).await;
    assert!(r.content.contains("a.txt"));
    let r = find("ls").execute(&json!({"path": "src"}), &ctx).await;
    assert!(r.content.contains("a.txt"));
    fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn bash_and_install_tool() {
    let ctx = ToolContext::new("/tmp");
    let tools = crate::default_tools();
    let bash = tools.iter().find(|t| t.def().name == "bash").unwrap();
    let r = bash
        .execute(&json!({"command": "echo hi && pwd"}), &ctx)
        .await;
    assert!(r.content.contains("exit_code: 0"));
    assert!(r.content.contains("hi"));
    let ls = tools.iter().find(|t| t.def().name == "list_tools").unwrap();
    let r = ls.execute(&json!({}), &ctx).await;
    assert!(!r.is_error);
    let _ = truncate("", MAX_OUTPUT_BYTES);
}
