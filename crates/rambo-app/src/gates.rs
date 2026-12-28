use rambo_agent::{InstallRequest, Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use rambo_host::permissions::{Decision, PermissionRule, decide_tool};
use serde_json::Value;
use std::sync::Arc;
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
    pub rules: Vec<PermissionRule>,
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
        match decide_tool(&self.rules, &name, args) {
            Decision::Allow => self.inner.execute(args, ctx).await,
            Decision::Deny => ToolResult::err(format!("Permission denied by rule for {name}")),
            Decision::Ask => {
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
