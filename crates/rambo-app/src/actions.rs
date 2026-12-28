use crate::{Item, RamboApp};
use gpui::{ClipboardItem, Context, KeyDownEvent, Window};
use rambo_host::permissions::Decision;
use rambo_ai::Usage;
use rambo_session::{EntryKind, Session};

impl RamboApp {
    pub fn answer_permission(&mut self, decision: Decision, cx: &mut Context<Self>) {
        if let Some(p) = self.pending_permissions.pop_front() {
            let line = format!(
                "{{\"tool\":\"{}\",\"args\":{},\"decision\":\"{:?}\"}}",
                p.tool, p.args, decision
            );
            self.host.audit(&line);
            let _ = p.respond.send(decision);
            self.status = format!("{} {:?}", p.tool, decision);
        }
        cx.notify();
    }

    pub fn finish_install(&mut self, ran: bool, cx: &mut Context<Self>) {
        if let Some(p) = self.install_queue.pop_front() {
            let _ = p.respond.send(ran);
            self.host.rescan_inventory();
            self.status = if ran { "Tools rescanned".into() } else { "Install cancelled".into() };
        }
        cx.notify();
    }

    pub fn copy_install(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.install_queue.front() {
            cx.write_to_clipboard(ClipboardItem::new_string(p.request.command.clone()));
            self.status = "Install command copied".into();
        }
        cx.notify();
    }

    pub fn undo_last_snapshot(&mut self, cx: &mut Context<Self>) {
        match self.snapshots.undo_last() {
            Ok(id) => {
                self.snapshot_count = self.snapshots.list().len();
                self.refresh_files();
                self.refresh_changes();
                self.editor_content.clear();
                self.editor_path = None;
                self.editor_dirty = false;
                self.status = format!("Undone snapshot {id}");
            }
            Err(e) => self.status = format!("Undo failed: {e}"),
        }
        cx.notify();
    }

    pub fn terminal_write(&mut self, bytes: &[u8]) {
        if let Some(t) = &mut self.terminal {
            t.write_line(bytes);
        }
    }

    // ----- key handlers -----

    pub fn on_model_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                self.model_input.push_str(text.trim_end_matches('\n'));
            }
        } else {
            key_edit(&mut self.model_input, ev);
        }
        cx.notify();
    }
    pub fn on_base_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                self.base_input.push_str(text.trim_end_matches('\n'));
            }
        } else {
            key_edit(&mut self.base_input, ev);
        }
        cx.notify();
    }
    pub fn on_key_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                self.key_input.push_str(text.trim_end_matches('\n'));
            }
        } else {
            key_edit(&mut self.key_input, ev);
        }
        cx.notify();
    }

    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.host.settings.model = self.model_input.trim().to_string();
        self.host.settings.base_url = self.base_input.trim().to_string();
        self.host.settings.api_key = if self.key_input.trim().is_empty() { None } else { Some(self.key_input.trim().to_string()) };
        match self.host.settings.save(&self.host.paths) {
            Ok(_) => self.status = "Settings saved to ~/.rambo/settings.json".into(),
            Err(e) => self.status = format!("Settings save failed: {e}"),
        }
        cx.notify();
    }

    pub fn on_project_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                self.project_input.push_str(&text.trim().replace('\n', ""));
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            self.open_project(cx);
            return;
        } else if ks.key == "backspace" {
            self.project_input.pop();
        } else if !ks.modifiers.control && !ks.modifiers.alt {
            push_key_char(&mut self.project_input, ks);
        }
        cx.notify();
    }

    pub fn on_chat_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                self.chat_input.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            if ks.modifiers.shift {
                self.chat_input.push('\n');
            } else {
                self.send_prompt(cx);
                return;
            }
        } else if ks.key == "backspace" {
            self.chat_input.pop();
        } else if !ks.modifiers.control && !ks.modifiers.alt {
            push_key_char(&mut self.chat_input, ks);
        }
        cx.notify();
    }

    pub fn on_editor_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                self.editor_content.push_str(&text.replace("\r\n", "\n").replace('\r', "\n"));
                self.editor_dirty = true;
            }
            cx.notify();
            return;
        }
        if ks.modifiers.control && ks.key == "s" {
            self.save_editor(cx);
            return;
        }
        if ks.key == "enter" {
            self.editor_content.push('\n');
        } else if ks.key == "backspace" {
            self.editor_content.pop();
        } else if !ks.modifiers.control && !ks.modifiers.alt {
            push_key_char(&mut self.editor_content, ks);
        } else {
            return;
        }
        self.editor_dirty = true;
        cx.notify();
    }

    pub fn on_terminal_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key == "enter" {
            let mut line = std::mem::take(&mut self.terminal_input);
            line.push('\n');
            self.terminal_write(line.as_bytes());
        } else if ks.key == "backspace" {
            if self.terminal_input.pop().is_some() {
                self.terminal_write(b"\x7f");
            }
        } else if !ks.modifiers.control && !ks.modifiers.alt {
            let mut s = String::new();
            push_key_char(&mut s, ks);
            if !s.is_empty() {
                self.terminal_input.push_str(&s);
                self.terminal_write(s.as_bytes());
            }
        }
        cx.notify();
    }
}

fn key_edit(input: &mut String, ev: &KeyDownEvent) {
    let ks = &ev.keystroke;
    if ks.key == "backspace" {
        input.pop();
    } else if !ks.modifiers.control && !ks.modifiers.alt {
        push_key_char(input, ks);
    }
}

fn paste_from_clipboard(cx: &mut Context<RamboApp>) -> Option<String> {
    cx.read_from_clipboard().and_then(|item| item.text())
}

fn is_paste(ks: &gpui::Keystroke) -> bool {
    (ks.modifiers.control && ks.key.eq_ignore_ascii_case("v"))
        || (ks.modifiers.shift && ks.key.eq_ignore_ascii_case("insert"))
        || (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v"))
}

fn push_key_char(input: &mut String, ks: &gpui::Keystroke) {
    if ks.key == "space" {
        input.push(' ');
        return;
    }
    if ks.key.chars().count() == 1 && !ks.modifiers.control && !ks.modifiers.alt {
        if let Some(c) = &ks.key_char {
            if !c.chars().any(|ch| ch.is_control()) {
                input.push_str(c);
                return;
            }
        }
        input.push_str(&ks.key);
    }
}

pub fn list_project_files(project: &std::path::Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(dir: &std::path::Path, root: &std::path::Path, out: &mut Vec<String>) {
        if out.len() >= 500 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = rd.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().to_string();
            if matches!(name.as_str(), ".git" | "target" | "node_modules") {
                continue;
            }
            let p = e.path();
            if p.is_dir() {
                walk(&p, root, out);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().to_string());
                if out.len() >= 500 {
                    return;
                }
            }
        }
    }
    walk(project, project, &mut out);
    out
}

/// (Billed totals, last request's input/context size) replayed from the
/// persisted per-turn Usage entries in a session file.
pub fn usage_totals(session: &Session) -> (Usage, u64) {
    let mut total = Usage::default();
    let mut last_input = 0u64;
    for e in &session.entries {
        if let EntryKind::Usage { input_tokens, output_tokens, .. } = &e.kind {
            total.input_tokens += *input_tokens;
            total.output_tokens += *output_tokens;
            last_input = *input_tokens;
        }
    }
    (total, last_input)
}

pub fn transcript_from_session(session: &Session) -> Vec<Item> {
    let mut items = Vec::new();
    for m in session.context_messages() {
        match m {
            rambo_ai::Message::User { content } => items.push(Item::User(content)),
            rambo_ai::Message::Assistant { content, .. } => {
                if !content.is_empty() {
                    items.push(Item::Assistant { text: content, streaming: false });
                }
            }
            rambo_ai::Message::Tool { content, name, .. } => items.push(Item::Tool {
                id: String::new(),
                name,
                args: String::new(),
                output: content,
                running: false,
                error: false,
            }),
        }
    }
    items
}

