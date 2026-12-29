//! `/model` wizard: choose smart / balanced / small model roles from the
//! provider catalog or a custom model, then optionally set context size and
//! features.

use crate::tui::app::{App, AppAction};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rambo_host::config::ModelRole;

#[derive(Clone, Debug)]
pub struct ModelRoleExisting {
    pub model: String,
    pub context_size: Option<u32>,
    pub features: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ModelSaveInfo {
    pub role: ModelRole,
    pub provider: String,
    pub model: String,
    pub context_size: Option<u32>,
    pub features: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelStep {
    Role,
    PickModel,
    CustomModel,
    ContextSize,
    Features,
}

#[derive(Clone, Debug)]
pub struct ModelWizard {
    pub step: ModelStep,
    pub provider: String,
    pub models: Vec<String>,
    pub selected: usize,
    pub role: Option<ModelRole>,
    pub model: String,
    pub context_size: Option<u32>,
    pub features: Vec<String>,
    pub existing: [Option<ModelRoleExisting>; 3],
}

impl ModelWizard {
    pub fn options(&self) -> Vec<String> {
        match self.step {
            ModelStep::Role => ModelRole::all()
                .iter()
                .map(|r| format!("{} — {}", r.title(), r.description()))
                .collect(),
            ModelStep::PickModel => {
                let mut v = self.models.clone();
                v.push("Custom model name…".into());
                v
            }
            _ => Vec::new(),
        }
    }

    pub fn popup_height(&self) -> u16 {
        match self.step {
            ModelStep::Role => 3 + 2,
            ModelStep::PickModel => (self.models.len().saturating_add(1).min(10) as u16) + 2,
            _ => 0,
        }
    }

    pub fn popup_title(&self) -> String {
        match self.step {
            ModelStep::Role => " /model · Select role ".into(),
            ModelStep::PickModel => format!(
                " /model · {} model for {} (↑/↓ Enter) ",
                self.role.map(|r| r.title()).unwrap_or("Select"),
                self.provider
            ),
            _ => String::new(),
        }
    }
}

impl App {
    pub fn start_model_wizard(
        &mut self,
        provider: String,
        models: Vec<String>,
        existing: [Option<ModelRoleExisting>; 3],
    ) {
        if models.is_empty() {
            self.push_system(format!(
                "No models discovered from {provider}; you can enter a custom model name."
            ));
        }
        self.model_wizard = Some(ModelWizard {
            step: ModelStep::Role,
            provider: provider.clone(),
            models,
            selected: 0,
            role: None,
            model: String::new(),
            context_size: None,
            features: Vec::new(),
            existing,
        });
        self.set_input_text(String::new());
        self.suggestions.clear();
        self.show_suggestions = false;
        self.selected = 0;
        self.status = "Model: Select role".into();
        self.push_system(format!(
            "Configure models for {provider} — choose Smart, Balanced, or Small. ↑/↓ select, Enter confirm, Esc cancels."
        ));
    }

    pub(crate) fn handle_model_key(&mut self, key: KeyEvent) -> AppAction {
        let Some(step) = self.model_wizard.as_ref().map(|w| w.step) else {
            return AppAction::None;
        };
        match key.code {
            KeyCode::Esc => {
                self.model_wizard = None;
                self.set_input_text(String::new());
                self.status = "Ready".into();
                self.push_system("Model setup cancelled.".into());
                AppAction::None
            }
            KeyCode::Up if matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if let Some(w) = self.model_wizard.as_mut() {
                    let len = w.options().len();
                    if len > 0 {
                        w.selected = if w.selected == 0 { len - 1 } else { w.selected - 1 };
                    }
                }
                AppAction::None
            }
            KeyCode::Down if matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if let Some(w) = self.model_wizard.as_mut() {
                    let len = w.options().len();
                    if len > 0 {
                        w.selected = (w.selected + 1) % len;
                    }
                }
                AppAction::None
            }
            KeyCode::PageUp if matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if let Some(w) = self.model_wizard.as_mut() {
                    w.selected = w.selected.saturating_sub(10);
                }
                AppAction::None
            }
            KeyCode::PageDown if matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if let Some(w) = self.model_wizard.as_mut() {
                    let len = w.options().len();
                    if len > 0 {
                        w.selected = (w.selected + 10).min(len - 1);
                    }
                }
                AppAction::None
            }
            KeyCode::Enter => self.finish_model_step(step),
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                if !matches!(step, ModelStep::Role | ModelStep::PickModel) {
                    self.set_input_text(String::new());
                }
                AppAction::None
            }
            KeyCode::Char(c)
                if !matches!(step, ModelStep::Role | ModelStep::PickModel)
                    && !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                self.input.insert(self.cursor, c);
                self.cursor += 1;
                AppAction::None
            }
            KeyCode::Backspace if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.input.remove(self.cursor);
                }
                AppAction::None
            }
            KeyCode::Delete if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if self.cursor < self.input.len() {
                    self.input.remove(self.cursor);
                }
                AppAction::None
            }
            KeyCode::Left if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                self.cursor = self.cursor.saturating_sub(1);
                AppAction::None
            }
            KeyCode::Right if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                if self.cursor < self.input.len() {
                    self.cursor += 1;
                }
                AppAction::None
            }
            KeyCode::Home if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                self.cursor = 0;
                AppAction::None
            }
            KeyCode::End if !matches!(step, ModelStep::Role | ModelStep::PickModel) => {
                self.cursor = self.input.len();
                AppAction::None
            }
            _ => AppAction::None,
        }
    }

    fn finish_model_step(&mut self, step: ModelStep) -> AppAction {
        match step {
            ModelStep::Role => {
                let Some(role) = self
                    .model_wizard
                    .as_ref()
                    .and_then(|w| ModelRole::all().get(w.selected).copied())
                else {
                    return AppAction::None;
                };
                let existing = self
                    .model_wizard
                    .as_ref()
                    .and_then(|w| w.existing[role.index()].clone());
                if let Some(w) = self.model_wizard.as_mut() {
                    w.role = Some(role);
                    w.model = existing.as_ref().map(|e| e.model.clone()).unwrap_or_default();
                    w.context_size = existing.as_ref().and_then(|e| e.context_size);
                    w.features = existing
                        .as_ref()
                        .map(|e| e.features.clone())
                        .unwrap_or_default();
                    w.selected = if w.models.is_empty() {
                        0
                    } else {
                        w.models
                            .iter()
                            .position(|m| *m == w.model)
                            .unwrap_or(0)
                    };
                    w.step = ModelStep::PickModel;
                }
                self.set_input_text(String::new());
                self.status = "Model: Select model".into();
                AppAction::None
            }
            ModelStep::PickModel => {
                let (selected, models_len, custom_model) = self
                    .model_wizard
                    .as_ref()
                    .map(|w| (w.selected, w.models.len(), w.model.clone()))
                    .unwrap_or((0, 0, String::new()));
                if selected < models_len {
                    let model = self
                        .model_wizard
                        .as_ref()
                        .and_then(|w| w.models.get(selected).cloned())
                        .unwrap_or_default();
                    let ctx = self
                        .model_wizard
                        .as_ref()
                        .and_then(|w| w.context_size.map(|n| n.to_string()))
                        .unwrap_or_default();
                    if let Some(w) = self.model_wizard.as_mut() {
                        w.model = model;
                        w.step = ModelStep::ContextSize;
                    }
                    self.set_input_text(ctx);
                    self.status = "Model: Context size (optional)".into();
                } else {
                    if let Some(w) = self.model_wizard.as_mut() {
                        w.step = ModelStep::CustomModel;
                    }
                    self.set_input_text(custom_model);
                    self.status = "Model: Custom model name".into();
                }
                AppAction::None
            }
            ModelStep::CustomModel => {
                let val = self.input_string().trim().to_string();
                if val.is_empty() {
                    self.push_error("Model name is required.".into());
                    return AppAction::None;
                }
                let ctx = self
                    .model_wizard
                    .as_ref()
                    .and_then(|w| w.context_size.map(|n| n.to_string()))
                    .unwrap_or_default();
                if let Some(w) = self.model_wizard.as_mut() {
                    w.model = val;
                    w.step = ModelStep::ContextSize;
                }
                self.set_input_text(ctx);
                self.status = "Model: Context size (optional)".into();
                AppAction::None
            }
            ModelStep::ContextSize => {
                let val = self.input_string();
                let parsed = match parse_context_size(&val) {
                    Ok(v) => v,
                    Err(()) => {
                        self.push_error("Context size must be a number like 128000 or 128k.".into());
                        return AppAction::None;
                    }
                };
                let features = self
                    .model_wizard
                    .as_ref()
                    .map(|w| w.features.join(", "))
                    .unwrap_or_default();
                if let Some(w) = self.model_wizard.as_mut() {
                    w.context_size = parsed;
                    w.step = ModelStep::Features;
                }
                self.set_input_text(features);
                self.status = "Model: Features (optional)".into();
                AppAction::None
            }
            ModelStep::Features => {
                let parsed: Vec<String> = self
                    .input_string()
                    .split(|c: char| c == ',' || c.is_whitespace())
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
                let Some(mut w) = self.model_wizard.take() else {
                    return AppAction::None;
                };
                w.features = parsed;
                let Some(role) = w.role else {
                    return AppAction::None;
                };
                self.set_input_text(String::new());
                self.status = "Model: Saving".into();
                AppAction::ModelSaved(ModelSaveInfo {
                    role,
                    provider: w.provider,
                    model: w.model,
                    context_size: w.context_size,
                    features: w.features,
                })
            }
        }
    }
}

fn parse_context_size(input: &str) -> Result<Option<u32>, ()> {
    let s = input.trim().to_lowercase();
    if s.is_empty() {
        return Ok(None);
    }
    let (num, mult) = if let Some(n) = s.strip_suffix('k') {
        (n, 1_000u32)
    } else if let Some(n) = s.strip_suffix('m') {
        (n, 1_000_000u32)
    } else {
        (s.as_str(), 1u32)
    };
    let n: u32 = num.trim().parse().map_err(|_| ())?;
    if n == 0 {
        return Err(());
    }
    Ok(Some(n.checked_mul(mult).ok_or(())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_context_sizes() {
        assert_eq!(parse_context_size(""), Ok(None));
        assert_eq!(parse_context_size("128000"), Ok(Some(128000)));
        assert_eq!(parse_context_size("128k"), Ok(Some(128000)));
        assert_eq!(parse_context_size("1m"), Ok(Some(1_000_000)));
        assert!(parse_context_size("abc").is_err());
        assert!(parse_context_size("0").is_err());
    }
}
