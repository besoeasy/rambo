use crate::util::{MAX_OUTPUT_BYTES, truncate};
use rambo_agent::ToolContext;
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

#[tokio::test]
async fn execute_code_mode_calls_tools() {
    let dir = std::env::temp_dir().join(format!("rambo-exec-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.txt"), "hello-exec\n").unwrap();
    let ctx = ToolContext::new(&dir);
    let tools = crate::default_tools();
    let exec = tools.iter().find(|t| t.def().name == "execute").unwrap();
    let r = exec
        .execute(
            &json!({"code": "console.log('reading'); const r = tools.read({path: 'a.txt'}); return r.content;"}),
            &ctx,
        )
        .await;
    assert!(!r.is_error, "{}", r.content);
    assert!(r.content.contains("reading"));
    assert!(r.content.contains("hello-exec"));
    fs::remove_dir_all(&dir).unwrap();
}

#[tokio::test]
async fn git_commit_branch_and_worktree_tools() {
    let base = std::env::temp_dir().join(format!("rambo-git-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let repo = base.join("repo");
    fs::create_dir_all(&repo).unwrap();
    let run = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .status()
            .unwrap();
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "t@example.com"]);
    run(&["config", "user.name", "Test"]);
    fs::write(repo.join("a.txt"), "hello\n").unwrap();
    let ctx = ToolContext::new(&repo);
    let tools = crate::default_tools();
    let find = |n: &str| tools.iter().find(|t| t.def().name == n).unwrap().clone();
    let r = find("git_commit")
        .execute(&json!({"message": "init"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let log = find("git_log").execute(&json!({}), &ctx).await;
    assert!(log.content.contains("init"));
    let r = find("git_branch")
        .execute(&json!({"action": "create", "name": "feature"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let wt = base.join("wt");
    let r = find("git_worktree_create")
        .execute(&json!({"path": wt.to_string_lossy(), "branch": "wt-branch"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let list = find("git_worktree_list").execute(&json!({}), &ctx).await;
    assert!(list.content.contains("wt-branch"));
    let r = find("git_worktree_remove")
        .execute(&json!({"path": wt.to_string_lossy()}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    fs::remove_dir_all(&base).unwrap();
}

#[tokio::test]
async fn terminal_sessions_are_persistent_and_interactive() {
    let dir = std::env::temp_dir().join(format!("rambo-term-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ctx = ToolContext::new(&dir);
    let tools = crate::default_tools();
    let term = tools.iter().find(|t| t.def().name == "terminal").unwrap();

    // Interactive stdin/stdout in one session.
    let start = term
        .execute(&json!({"action": "start", "command": "read line; echo GOT:$line; sleep 0.1; echo BYE"}), &ctx)
        .await;
    assert!(!start.is_error, "{}", start.content);
    let sid = start
        .content
        .lines()
        .find_map(|l| l.strip_prefix("session_id: "))
        .unwrap()
        .to_string();
    let r = term
        .execute(&json!({"action": "send", "session_id": sid, "input": "hello"}), &ctx)
        .await;
    assert!(!r.is_error, "{}", r.content);
    let wait = term
        .execute(&json!({"action": "wait", "session_id": sid, "timeout": 5}), &ctx)
        .await;
    assert!(!wait.is_error, "{}", wait.content);
    assert!(wait.content.contains("GOT:hello"), "{}", wait.content);
    assert!(wait.content.contains("BYE"), "{}", wait.content);
    assert!(wait.content.contains("exit_code: 0"), "{}", wait.content);

    // Cursor polling returns only new output.
    let p = term
        .execute(&json!({"action": "start", "command": "echo first; sleep 0.8; echo second"}), &ctx)
        .await;
    let sid2 = p.content.lines().find_map(|l| l.strip_prefix("session_id: ")).unwrap().to_string();
    let mut cursor: u64 = 0;
    let mut first_chunk = String::new();
    for _ in 0..20 {
        let poll = term
            .execute(&json!({"action": "poll", "session_id": sid2, "cursor": cursor, "wait_ms": 200}), &ctx)
            .await;
        first_chunk = poll.content.clone();
        if let Some(c) = poll.content.lines().find_map(|l| l.strip_prefix("cursor: ")) {
            cursor = c.parse().unwrap_or(0);
        }
        if first_chunk.contains("first") {
            break;
        }
    }
    assert!(first_chunk.contains("first"), "{}", first_chunk);
    let wait2 = term
        .execute(&json!({"action": "wait", "session_id": sid2, "timeout": 5, "cursor": cursor}), &ctx)
        .await;
    let out2 = wait2.content.split_once("output:\n").map(|(_, o)| o).unwrap_or("");
    assert!(out2.contains("second"), "{}", wait2.content);
    assert!(!out2.contains("first"), "{}", wait2.content);

    // list + kill
    let list = term.execute(&json!({"action": "list"}), &ctx).await;
    assert!(list.content.contains(&sid));
    let kill = term
        .execute(&json!({"action": "start", "command": "sleep 10"}), &ctx)
        .await;
    let sid3 = kill.content.lines().find_map(|l| l.strip_prefix("session_id: ")).unwrap().to_string();
    let k = term
        .execute(&json!({"action": "kill", "session_id": sid3}), &ctx)
        .await;
    assert!(!k.is_error);
    fs::remove_dir_all(&dir).unwrap();
}
