//! Code Mode `execute`: run sandboxed JavaScript that can call tools without
//! pushing every intermediate result into the conversation context.

use crate::util::{arg_str, truncate, MAX_OUTPUT_BYTES};
use rambo_agent::{Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use rquickjs::{Context, Function, Runtime, Value as JsValue};
use serde_json::{json, Value as JsonValue};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct ExecuteTool {
    tools: Vec<Arc<dyn Tool>>,
}

impl ExecuteTool {
    pub fn new(tools: Vec<Arc<dyn Tool>>) -> Self {
        Self { tools }
    }
}

#[async_trait::async_trait]
impl Tool for ExecuteTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "execute".into(),
            description: "Code Mode: run JavaScript with tools available as `tools.call(name, args)` and `tools.<name>(args)` (returns {content, is_error}); use `return` for the final result. Only logs and the final result enter context. console.log is supported.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "code": {"type": "string", "description": "JavaScript function body"},
                    "timeout": {"type": "integer", "description": "Seconds (default 30, max 120)"}
                },
                "required": ["code"]
            }),
        }
    }

    fn sequential(&self) -> bool {
        true
    }

    async fn execute(&self, args: &JsonValue, ctx: &ToolContext) -> ToolResult {
        let Some(code) = arg_str(args, "code") else {
            return ToolResult::err("missing code");
        };
        let timeout = args
            .get("timeout")
            .and_then(JsonValue::as_u64)
            .unwrap_or(30)
            .clamp(1, 120);
        let tools = self.tools.clone();
        let tool_ctx = ctx.clone();
        let join = tokio::task::spawn_blocking(move || run_js(&tools, &tool_ctx, &code, timeout));
        match tokio::time::timeout(Duration::from_secs(timeout + 5), join).await {
            Ok(Ok(Ok(out))) => ToolResult::ok(truncate(&out, MAX_OUTPUT_BYTES)),
            Ok(Ok(Err(e))) => ToolResult::err(e),
            Ok(Err(e)) => ToolResult::err(format!("execute join error: {e}")),
            Err(_) => ToolResult::err(format!("execute timed out after {timeout}s")),
        }
    }
}

fn run_js(
    tools: &[Arc<dyn Tool>],
    tool_ctx: &ToolContext,
    code: &str,
    timeout_secs: u64,
) -> Result<String, String> {
    let io_rt = Rc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("runtime: {e}"))?,
    );
    let qjs = Runtime::new().map_err(|e| format!("quickjs runtime: {e}"))?;
    let deadline = Instant::now() + Duration::from_secs(timeout_secs);
    qjs.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let context = Context::full(&qjs).map_err(|e| format!("quickjs context: {e}"))?;
    let logs: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

    context.with(|ctx| -> Result<String, String> {
        let tools_call = tools.to_vec();
        let tool_ctx_call = tool_ctx.clone();
        let io_rt_call = io_rt.clone();
        let call = Function::new(
            ctx.clone(),
            move |name: String, args_json: String| -> rquickjs::Result<String> {
                let args_val: JsonValue =
                    serde_json::from_str(&args_json).unwrap_or_else(|_| json!({}));
                let Some(tool) = tools_call
                    .iter()
                    .find(|t| t.def().name == name)
                    .cloned()
                else {
                    return Ok(serde_json::to_string(&json!({
                        "content": format!("unknown tool: {name}"),
                        "is_error": true
                    }))
                    .unwrap_or_default());
                };
                let res = io_rt_call.block_on(tool.execute(&args_val, &tool_ctx_call));
                Ok(serde_json::to_string(&json!({
                    "content": res.content,
                    "is_error": res.is_error
                }))
                .unwrap_or_default())
            },
        )
        .map_err(|e| format!("bind tools.call: {e}"))?;
        ctx.globals()
            .set("__call", call)
            .map_err(|e| format!("set __call: {e}"))?;

        let logs_fn = logs.clone();
        let log = Function::new(ctx.clone(), move |line: String| {
            logs_fn.borrow_mut().push(line);
        })
        .map_err(|e| format!("bind __log: {e}"))?;
        ctx.globals()
            .set("__log", log)
            .map_err(|e| format!("set __log: {e}"))?;

        let names: Vec<String> = tools.iter().map(|t| t.def().name).collect();
        let names_json = serde_json::to_string(&names).unwrap_or_else(|_| "[]".into());
        ctx.globals()
            .set("__tool_names", names_json)
            .map_err(|e| format!("set __tool_names: {e}"))?;

        let prelude = r#"
globalThis.console = {
  log: (...args) => __log(args.map(a => typeof a === 'string' ? a : JSON.stringify(a)).join(' ')),
  error: (...args) => __log(args.map(a => typeof a === 'string' ? a : JSON.stringify(a)).join(' '))
};
globalThis.tools = {
  call(name, args) {
    return JSON.parse(__call(String(name), JSON.stringify(args ?? {})));
  }
};
for (const name of JSON.parse(__tool_names)) {
  tools[name] = (args) => tools.call(name, args || {});
}
"#;
        ctx.eval::<(), _>(prelude)
            .map_err(|e| format!("prelude: {e}"))?;
        let wrapped = format!("(function() {{\n{code}\n}})()");
        let value: JsValue = ctx
            .eval(wrapped)
            .map_err(|e| format!("js error: {e}"))?;
        let result = if value.is_undefined() {
            "undefined".to_string()
        } else if let Some(s) = value.as_string() {
            s.to_string().map_err(|e| format!("string result: {e}"))?
        } else {
            ctx.json_stringify(value)
                .map_err(|e| format!("json result: {e}"))?
                .map(|s| s.to_string().map(|v| v).unwrap_or_default())
                .unwrap_or_else(|| "undefined".into())
        };
        let log_text = logs.borrow().join("\n");
        if log_text.is_empty() {
            Ok(result)
        } else if result == "undefined" {
            Ok(log_text)
        } else {
            Ok(format!("{log_text}\n\n{result}"))
        }
    })
}
