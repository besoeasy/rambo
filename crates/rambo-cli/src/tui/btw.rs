//! `/btw` side questions: answer from session context without adding the
//! exchange to the conversation.

use rambo_agent::Agent;
use rambo_ai::{AiEvent, CompletionRequest, Message};
use rambo_host::Host;
use rambo_host::config::ModelRole;
use rambo_session::Session;
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Debug)]
pub enum SideEvent {
    Delta { id: u64, text: String },
    Error { id: u64, message: String },
    Done { id: u64 },
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_side_question(
    host: &Host,
    session: &Session,
    agent: Option<&Agent>,
    question: String,
    id: u64,
    tx: UnboundedSender<SideEvent>,
) -> Result<(), String> {
    let (provider, model) = if let Some(a) = agent {
        (a.provider.clone(), a.model.clone())
    } else {
        let resolved = host
            .settings
            .resolved_for_role(ModelRole::Balanced, &host.paths)
            .ok_or_else(|| "No model selected. Run /model to choose one.".to_string())?;
        (
            crate::provider_for_resolved(host, &resolved),
            resolved.model.clone(),
        )
    };
    let mut messages = session.context_messages();
    messages.push(Message::User {
        content: format!(
            "[Side question — answer from the conversation context. Do not use tools or edit files; this answer is not added to the main conversation.]\n{question}"
        ),
    });
    let system = format!(
        "{}\n\n## Side question\nAnswer the user's side question concisely using the conversation context. Do not call tools. Do not modify files.",
        host.system_prompt()
    );
    tokio::spawn(async move {
        let req = CompletionRequest {
            model,
            system: Some(system),
            messages,
            tools: Vec::new(),
            temperature: None,
            max_tokens: None,
        };
        match provider.stream(req).await {
            Ok(mut rx) => {
                while let Some(ev) = rx.recv().await {
                    match ev {
                        AiEvent::TextDelta(t) => {
                            let _ = tx.send(SideEvent::Delta { id, text: t });
                        }
                        AiEvent::Done { .. } => {
                            let _ = tx.send(SideEvent::Done { id });
                            return;
                        }
                        AiEvent::Error(e) => {
                            let _ = tx.send(SideEvent::Error { id, message: e });
                            return;
                        }
                        _ => {}
                    }
                }
                let _ = tx.send(SideEvent::Done { id });
            }
            Err(e) => {
                let _ = tx.send(SideEvent::Error {
                    id,
                    message: e.to_string(),
                });
            }
        }
    });
    Ok(())
}
