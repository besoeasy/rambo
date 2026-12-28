use rambo_agent::{InstallRequest, Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use rambo_host::permissions::{Decision, PermissionRule, decide_tool};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot};

#[derive(Debug)]
pub struct PermissionPrompt {
    pub tool: String,
    pub args: Value,
    pub respond: oneshot::Sender<Decision>,
}

/// Wraps a tool: evaluates ordered permission rules; Ask sends a prompt to the
/// GUI and awaits the user's decision.
pub struct PermissionTool {
    pub inner: Arc<dyn Tool>,
    /// Shared with RamboApp so "Allow always" rules take effect live
    /// for every wrapped tool without rebuilding them.
    pub rules: Arc<Mutex<Vec<PermissionRule>>>,
    /// Live composer toggle: when on, Ask decisions run without a dialog.
    pub auto_approve: Arc<AtomicBool>,
    pub tx: mpsc::UnboundedSender<PermissionPrompt>,
}

#[async_trait::async_trait]
impl Tool for PermissionTool {
    fn def(&self) -> ToolDef {
        self.inner.def()
    }
    fn sequential(&self) -> bool {
        self.inner.sequential()
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let name = self.inner.def().name;
        let rules = self.rules.lock().map(|r| r.clone()).unwrap_or_default();
        match decide_tool(&rules, &name, args) {
            Decision::Allow => self.inner.execute(args, ctx).await,
            Decision::Deny => ToolResult::err(format!("Permission denied by rule for {name}")),
            Decision::Ask => {
                if self.auto_approve.load(Ordering::Relaxed) {
                    return self.inner.execute(args, ctx).await;
                }
                let (tx, rx) = oneshot::channel();
                if self
                    .tx
                    .send(PermissionPrompt {
                        tool: name.clone(),
                        args: args.clone(),
                        respond: tx,
                    })
                    .is_err()
                {
                    return ToolResult::err("permission prompt unavailable");
                }
                match tokio::time::timeout(std::time::Duration::from_secs(600), rx).await {
                    Ok(Ok(Decision::Allow)) => self.inner.execute(args, ctx).await,
                    Ok(Ok(Decision::Deny)) => ToolResult::err(format!("User denied {name}")),
                    _ => ToolResult::err(format!("User did not answer permission prompt for {name}")),
                }
            }
        }
    }
}

#[derive(Debug)]
pub struct InstallPrompt {
    pub request: InstallRequest,
    pub respond: oneshot::Sender<bool>,
}

#[derive(Debug)]
pub struct QuestionPrompt {
    pub question: String,
    pub options: Vec<String>,
    pub respond: oneshot::Sender<Option<String>>,
}

/// `question` agent tool: pauses the run until the GUI dialog is answered.
pub struct QuestionTool {
    pub tx: mpsc::UnboundedSender<QuestionPrompt>,
}

#[async_trait::async_trait]
impl Tool for QuestionTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "question".into(),
            description: "Ask the user a question and wait for their answer. Use options for choices when appropriate.".into(),
            parameters: serde_json::json!({
                "type": "object",
                "properties": {
                    "question": {"type": "string", "description": "The question to ask the user"},
                    "options": {"type": "array", "items": {"type": "string"}, "description": "Optional choices"}
                },
                "required": ["question"]
            }),
        }
    }
    async fn execute(&self, args: &Value, _ctx: &ToolContext) -> ToolResult {
        let question = args.get("question").and_then(Value::as_str).unwrap_or("").trim().to_string();
        if question.is_empty() {
            return ToolResult::err("missing question");
        }
        let options: Vec<String> = args
            .get("options")
            .and_then(Value::as_array)
            .map(|arr| arr.iter().filter_map(Value::as_str).map(|s| s.to_string()).collect())
            .unwrap_or_default();
        let (tx, rx) = oneshot::channel();
        if self.tx.send(QuestionPrompt { question, options, respond: tx }).is_err() {
            return ToolResult::err("question dialog unavailable");
        }
        match tokio::time::timeout(std::time::Duration::from_secs(1800), rx).await {
            Ok(Ok(Some(answer))) => ToolResult::ok(format!("User answered: {answer}")),
            Ok(Ok(None)) => ToolResult::ok("User dismissed the question."),
            _ => ToolResult::ok("User did not answer the question."),
        }
    }
}

/// Wraps `install_tool`: when a tool is missing and a command was produced,
/// pauses the agent until the GUI tells us the user ran the command (or cancelled).
pub struct InstallGateTool {
    pub inner: Arc<dyn Tool>,
    pub tx: mpsc::UnboundedSender<InstallPrompt>,
}

#[async_trait::async_trait]
impl Tool for InstallGateTool {
    fn def(&self) -> ToolDef {
        self.inner.def()
    }
    fn sequential(&self) -> bool {
        self.inner.sequential()
    }
    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let res = self.inner.execute(args, ctx).await;
        let Some(request) = res.install.clone() else {
            return res;
        };
        let (tx, rx) = oneshot::channel();
        if self.tx.send(InstallPrompt { request, respond: tx }).is_err() {
            return res;
        }
        match tokio::time::timeout(std::time::Duration::from_secs(1800), rx).await {
            Ok(Ok(true)) => ToolResult::ok(format!(
                "User ran the install command and asked Rambo to rescan. Verify the tool is available now and continue."
            )),
            Ok(Ok(false)) => ToolResult::ok(format!(
                "User cancelled the install of {}. Continue without it or choose another approach.",
                res.install.map(|i| i.tool).unwrap_or_default()
            )),
            _ => ToolResult::ok("User did not respond to the install prompt."),
        }
    }
}
