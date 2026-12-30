//! Structured interactive `question` tool for decisions with choices.

use rambo_agent::{QuestionAnswer, QuestionOption, QuestionRequest, Tool, ToolContext, ToolResult};
use rambo_ai::ToolDef;
use serde_json::{json, Value};

pub struct QuestionTool;

#[async_trait::async_trait]
impl Tool for QuestionTool {
    fn def(&self) -> ToolDef {
        ToolDef {
            name: "question".into(),
            description: "Ask the user a structured question with choices. Provide options (label + optional description), optional multiple selection, and allow_custom for a free-form answer. Use when a decision is ambiguous instead of guessing.".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "question": {"type": "string", "description": "Question to show the user"},
                    "header": {"type": "string", "description": "Short dialog title (default: Question)"},
                    "options": {
                        "type": "array",
                        "items": {
                            "anyOf": [
                                {"type": "string"},
                                {
                                    "type": "object",
                                    "properties": {
                                        "label": {"type": "string"},
                                        "description": {"type": "string"}
                                    },
                                    "required": ["label"]
                                }
                            ]
                        }
                    },
                    "multiple": {"type": "boolean", "description": "Allow selecting multiple options"},
                    "allow_custom": {"type": "boolean", "description": "Allow a custom free-form answer (default true)"}
                },
                "required": ["question", "options"]
            }),
        }
    }

    fn sequential(&self) -> bool {
        true
    }

    async fn execute(&self, args: &Value, ctx: &ToolContext) -> ToolResult {
        let Some(question) = args.get("question").and_then(Value::as_str) else {
            return ToolResult::err("missing question");
        };
        let header = args
            .get("header")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Question")
            .to_string();
        let options = match parse_options(args.get("options")) {
            Ok(v) => v,
            Err(e) => return ToolResult::err(e),
        };
        if options.is_empty() {
            return ToolResult::err("options must contain at least one choice");
        }
        let multiple = args
            .get("multiple")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_custom = args
            .get("allow_custom")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let request = QuestionRequest {
            header,
            question: question.to_string(),
            options,
            multiple,
            allow_custom,
        };
        let Some(provider) = &ctx.question else {
            return ToolResult::err("no interactive question UI available; ask the user in plain text");
        };
        match provider.ask(request).await {
            Some(answer) => ToolResult::ok(format_answer(&answer)),
            None => ToolResult::ok("User cancelled the question."),
        }
    }
}

fn parse_options(v: Option<&Value>) -> Result<Vec<QuestionOption>, String> {
    let Some(arr) = v.and_then(Value::as_array) else {
        return Err("options must be an array".into());
    };
    let mut out = Vec::new();
    for item in arr.iter().take(12) {
        match item {
            Value::String(s) => out.push(QuestionOption {
                label: s.clone(),
                description: String::new(),
            }),
            Value::Object(o) => {
                let label = o
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if label.is_empty() {
                    continue;
                }
                let description = o
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                out.push(QuestionOption { label, description });
            }
            _ => {}
        }
    }
    Ok(out)
}

fn format_answer(answer: &QuestionAnswer) -> String {
    let mut lines = vec!["User answered:".to_string()];
    for item in &answer.selected {
        lines.push(format!("- {item}"));
    }
    if let Some(custom) = &answer.custom {
        lines.push(format!("- Custom: {custom}"));
    }
    if lines.len() == 1 {
        lines.push("- (no selection)".into());
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rambo_agent::{QuestionAnswer, QuestionProvider};
    use std::sync::Arc;

    struct MockProvider;

    #[async_trait::async_trait]
    impl QuestionProvider for MockProvider {
        async fn ask(&self, request: QuestionRequest) -> Option<QuestionAnswer> {
            assert_eq!(request.question, "Which color?");
            assert_eq!(request.options.len(), 2);
            Some(QuestionAnswer {
                selected: vec![request.options[1].label.clone()],
                custom: None,
            })
        }
    }

    #[tokio::test]
    async fn asks_provider_and_formats_answer() {
        let ctx = {
            let mut c = ToolContext::new("/tmp");
            c.question = Some(Arc::new(MockProvider));
            c
        };
        let r = QuestionTool
            .execute(
                &json!({
                    "question": "Which color?",
                    "options": [{"label": "Red"}, {"label": "Blue", "description": "Cool"}]
                }),
                &ctx,
            )
            .await;
        assert!(!r.is_error, "{}", r.content);
        assert!(r.content.contains("Blue"));
    }
}
