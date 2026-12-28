//! Priority-ordered provider chain: try the highest-priority endpoint,
//! transparently fail over on connection/stream errors before any output.

use crate::{AiError, AiEvent, CompletionRequest, ModelInfo, Provider, Usage};
use std::sync::Arc;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

#[derive(Clone)]
pub struct ChainEntry {
    /// Human-readable provider label for notices.
    pub name: String,
    pub model: String,
    pub provider: Arc<dyn Provider>,
}

#[derive(Clone)]
pub struct FallbackProvider {
    entries: Vec<ChainEntry>,
}

impl FallbackProvider {
    pub fn new(entries: Vec<ChainEntry>) -> Self {
        Self { entries }
    }

    async fn pump(entries: Vec<ChainEntry>, req: CompletionRequest, tx: UnboundedSender<AiEvent>) {
        if entries.is_empty() {
            let _ = tx.send(AiEvent::Error("no providers configured".into()));
            return;
        }
        let mut idx = 0;
        while idx < entries.len() {
            let entry = &entries[idx];
            let mut req_for_entry = req.clone();
            req_for_entry.model = entry.model.clone();
            let mut last_err: Option<String> = None;

            match entry.provider.stream(req_for_entry).await {
                Err(e) => last_err = Some(e.to_string()),
                Ok(mut rx) => {
                    let mut emitted = false;
                    loop {
                        match rx.recv().await {
                            Some(AiEvent::Error(e)) => {
                                if !emitted {
                                    last_err = Some(e);
                                    break;
                                }
                                let _ = tx.send(AiEvent::Error(e));
                                return;
                            }
                            Some(AiEvent::Done { usage, stop_reason }) => {
                                // An empty completion can happen on flaky gateways;
                                // try the next provider when one exists.
                                if !emitted && idx + 1 < entries.len() {
                                    last_err = Some("empty response".into());
                                    break;
                                }
                                let _ = tx.send(AiEvent::Done { usage, stop_reason });
                                return;
                            }
                            Some(ev) => {
                                if matches!(
                                    &ev,
                                    AiEvent::TextDelta(_) | AiEvent::ThinkingDelta(_) | AiEvent::ToolCall(_)
                                ) {
                                    emitted = true;
                                }
                                let _ = tx.send(ev);
                            }
                            None => {
                                if emitted {
                                    let _ = tx.send(AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() });
                                    return;
                                }
                                last_err = Some("stream ended without response".into());
                                break;
                            }
                        }
                    }
                }
            }

            if idx + 1 < entries.len() {
                let next = &entries[idx + 1];
                let _ = tx.send(AiEvent::Fallback {
                    from: format!("{} / {}", entry.name, entry.model),
                    to: format!("{} / {}", next.name, next.model),
                    error: last_err.unwrap_or_else(|| "provider failed".into()),
                });
                idx += 1;
            } else {
                let _ = tx.send(AiEvent::Error(last_err.unwrap_or_else(|| "provider failed".into())));
                return;
            }
        }
    }
}

#[async_trait::async_trait]
impl Provider for FallbackProvider {
    async fn stream(&self, req: CompletionRequest) -> Result<UnboundedReceiver<AiEvent>, AiError> {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let entries = self.entries.clone();
        tokio::spawn(async move { Self::pump(entries, req, tx).await });
        Ok(rx)
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, AiError> {
        for entry in &self.entries {
            if let Ok(models) = entry.provider.list_models().await {
                if !models.is_empty() {
                    return Ok(models);
                }
            }
        }
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    struct ScriptProvider {
        script: Mutex<VecDeque<Result<Vec<AiEvent>, String>>>,
        seen_models: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl Provider for ScriptProvider {
        async fn stream(&self, req: CompletionRequest) -> Result<UnboundedReceiver<AiEvent>, AiError> {
            self.seen_models.lock().unwrap().push(req.model);
            let next = self.script.lock().unwrap().pop_front().unwrap_or(Ok(vec![]));
            match next {
                Err(e) => Err(AiError::Provider(e)),
                Ok(events) => {
                    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
                    for ev in events {
                        let _ = tx.send(ev);
                    }
                    Ok(rx)
                }
            }
        }
    }

    fn entry(name: &str, model: &str, script: Vec<Result<Vec<AiEvent>, String>>) -> ChainEntry {
        ChainEntry {
            name: name.into(),
            model: model.into(),
            provider: Arc::new(ScriptProvider {
                script: Mutex::new(VecDeque::from(script)),
                seen_models: Mutex::new(Vec::new()),
            }),
        }
    }

    fn req() -> CompletionRequest {
        CompletionRequest {
            model: "ignored".into(),
            system: None,
            messages: vec![],
            tools: vec![],
            temperature: None,
            max_tokens: None,
        }
    }

    #[tokio::test]
    async fn falls_back_on_connect_error_then_uses_next_model() {
        let chain = FallbackProvider::new(vec![
            entry("primary", "model-a", vec![Err("503 overloaded".into())]),
            entry("backup", "model-b", vec![Ok(vec![
                AiEvent::TextDelta("ok".into()),
                AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
            ])]),
        ]);
        let mut rx = chain.stream(req()).await.unwrap();
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            events.push(ev);
        }
        assert!(matches!(&events[0], AiEvent::Fallback { from, to, .. } if from.contains("model-a") && to.contains("model-b")));
        assert!(events.iter().any(|e| matches!(e, AiEvent::TextDelta(t) if t == "ok")));
        assert!(events.iter().any(|e| matches!(e, AiEvent::Done { .. })));
    }

    #[tokio::test]
    async fn falls_back_on_stream_error_before_output() {
        let chain = FallbackProvider::new(vec![
            entry("primary", "model-a", vec![Ok(vec![AiEvent::Error("429 rate limit".into())])]),
            entry("backup", "model-b", vec![Ok(vec![
                AiEvent::TextDelta("second".into()),
                AiEvent::Done { usage: Usage::default(), stop_reason: "stop".into() },
            ])]),
        ]);
        let mut rx = chain.stream(req()).await.unwrap();
        let mut got = String::new();
        while let Some(ev) = rx.recv().await {
            if let AiEvent::TextDelta(t) = ev { got.push_str(&t); }
        }
        assert_eq!(got, "second");
    }

    #[tokio::test]
    async fn final_error_after_all_providers_fail() {
        let chain = FallbackProvider::new(vec![
            entry("a", "ma", vec![Err("boom a".into())]),
            entry("b", "mb", vec![Err("boom b".into())]),
        ]);
        let mut rx = chain.stream(req()).await.unwrap();
        let mut last = None;
        while let Some(ev) = rx.recv().await {
            if let AiEvent::Error(e) = ev { last = Some(e); }
        }
        assert!(last.as_deref().unwrap_or("").ends_with("boom b"));
    }
}
