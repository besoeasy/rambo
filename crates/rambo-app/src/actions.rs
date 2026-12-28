use crate::{Item, ProviderDraft, ProviderField, RamboApp};
use gpui::{ClipboardItem, Context, KeyDownEvent, Window};
use rambo_host::config::ProviderConfig;
use rambo_host::permissions::{Decision, PermissionRule};
use rambo_ai::Usage;
use rambo_session::{EntryKind, Session};
use std::sync::atomic::Ordering;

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

    /// Approve the pending tool call and append a persistent allow rule
    /// (shell: "<program> *", other actions: exact resource). Applied to
    /// the live shared rule set immediately and to settings.json.
    pub fn answer_permission_always(&mut self, cx: &mut Context<Self>) {
        if let Some(p) = self.pending_permissions.pop_front() {
            let (action, resource) = rambo_host::permissions::classify_tool(&p.tool, &p.args);
            let pattern = allow_pattern(&action, &resource);
            let rule = PermissionRule {
                action: action.clone(),
                resource: pattern.clone(),
                effect: "allow".into(),
            };
            self.host.settings.permissions.push(rule.clone());
            if let Ok(mut rules) = self.rules.lock() {
                rules.push(rule);
            }
            let _ = self.host.settings.save(&self.host.paths);
            let line = format!(
                "{{\"tool\":\"{}\",\"args\":{},\"decision\":\"AllowAlways\",\"rule\":\"{}\"}}",
                p.tool, p.args, pattern
            );
            self.host.audit(&line);
            let _ = p.respond.send(Decision::Allow);
            self.status = format!("{} allowed always ({pattern})", p.tool);
        }
        cx.notify();
    }

    pub fn toggle_auto_approve(&mut self, cx: &mut Context<Self>) {
        let next = !self.auto_approve.load(Ordering::Relaxed);
        self.auto_approve.store(next, Ordering::Relaxed);
        self.host.settings.auto_approve = next;
        if let Err(e) = self.host.settings.save(&self.host.paths) {
            self.status = format!("Auto-approve saved in memory; write failed: {e}");
        } else {
            self.status = if next { "Auto-approve on".into() } else { "Auto-approve off".into() };
        }
        if next {
            while let Some(p) = self.pending_permissions.pop_front() {
                let line = format!(
                    "{{\"tool\":\"{}\",\"args\":{},\"decision\":\"AutoApprove\"}}",
                    p.tool, p.args
                );
                self.host.audit(&line);
                let _ = p.respond.send(Decision::Allow);
            }
        }
        cx.notify();
    }

    pub fn answer_question(&mut self, answer: Option<String>, cx: &mut Context<Self>) {
        if let Some(p) = self.question_queue.pop_front() {
            let _ = p.respond.send(answer.clone());
            self.question_input.clear();
            self.question_cursor = 0;
            self.status = if answer.is_some() { "Answered question".into() } else { "Dismissed question".into() };
        }
        cx.notify();
    }

    pub fn on_question_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key == "enter" {
            let text = self.question_input.trim().to_string();
            if text.is_empty() {
                self.answer_question(None, cx);
            } else {
                self.answer_question(Some(text), cx);
            }
            return;
        }
        if ks.key == "escape" {
            self.answer_question(None, cx);
            return;
        }
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace(['\r', '\n'], " ");
                insert_at(&mut self.question_input, &mut self.question_cursor, &text);
            }
        } else {
            key_edit(&mut self.question_input, &mut self.question_cursor, ev, false);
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
                self.editor_cursor = 0;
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
                let text = text.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string();
                insert_at(&mut self.model_input, &mut self.model_cursor, &text);
            }
        } else {
            key_edit(&mut self.model_input, &mut self.model_cursor, ev, false);
        }
        cx.notify();
    }
    pub fn on_base_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string();
                insert_at(&mut self.base_input, &mut self.base_cursor, &text);
            }
        } else {
            key_edit(&mut self.base_input, &mut self.base_cursor, ev, false);
        }
        cx.notify();
    }
    pub fn on_key_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n").trim_end_matches('\n').to_string();
                insert_at(&mut self.key_input, &mut self.key_cursor, &text);
            }
        } else {
            key_edit(&mut self.key_input, &mut self.key_cursor, ev, false);
        }
        cx.notify();
    }

    pub fn save_settings(&mut self, cx: &mut Context<Self>) {
        let mut configs = Vec::with_capacity(self.provider_drafts.len());
        for (i, d) in self.provider_drafts.iter().enumerate() {
            let priority = d.priority.trim().parse::<u8>().unwrap_or(100).clamp(1, 100);
            let name = if d.name.trim().is_empty() {
                format!("Provider {}", i + 1)
            } else {
                d.name.trim().to_string()
            };
            configs.push(ProviderConfig {
                name,
                base_url: d.base_url.trim().to_string(),
                api_key: if d.api_key.trim().is_empty() { None } else { Some(d.api_key.trim().to_string()) },
                model: d.model.trim().to_string(),
                priority,
                enabled: d.enabled,
            });
        }
        self.host.settings.providers = configs;
        self.host.settings.sync_legacy_from_primary();
        self.model_input = self.host.settings.model.clone();
        self.model_cursor = self.model_input.len();
        self.base_input = self.host.settings.base_url.clone();
        self.base_cursor = self.base_input.len();
        self.key_input = self.host.settings.api_key.clone().unwrap_or_default();
        self.key_cursor = self.key_input.len();
        // Normalize draft priorities so the UI shows the clamped values.
        for d in &mut self.provider_drafts {
            let p = d.priority.trim().parse::<u8>().unwrap_or(100).clamp(1, 100);
            d.priority = p.to_string();
            d.priority_cursor = d.priority.len();
        }
        match self.host.settings.save(&self.host.paths) {
            Ok(_) => self.status = format!("Settings saved · {} provider(s)", self.host.settings.providers.len()),
            Err(e) => self.status = format!("Settings save failed: {e}"),
        }
        self.host.invalidate_system_prompt();
        if let Ok(mut rules) = self.rules.lock() {
            *rules = self.host.settings.permissions.clone();
        }
        // Provider/base URL may have changed: load cached catalog for the
        // new endpoint and refresh discovery in the background.
        self.load_cached_models();
        self.refresh_models(cx);
        cx.notify();
    }

    pub fn add_provider(&mut self, cx: &mut Context<Self>) {
        let min_priority = self
            .provider_drafts
            .iter()
            .filter_map(|d| d.priority.trim().parse::<u8>().ok())
            .min()
            .unwrap_or(100);
        let priority = min_priority.saturating_sub(10).max(1);
        self.provider_drafts.push(ProviderDraft::blank(priority, cx));
        self.status = format!("Added provider (priority {priority}) — fill details and Save settings");
        cx.notify();
    }

    pub fn remove_provider(&mut self, idx: usize, cx: &mut Context<Self>) {
        if idx < self.provider_drafts.len() {
            let removed = self.provider_drafts.remove(idx);
            let label = if removed.name.trim().is_empty() { format!("provider {}", idx + 1) } else { removed.name };
            self.status = format!("Removed {label} — Save settings to persist");
            cx.notify();
        }
    }

    pub fn toggle_provider_enabled(&mut self, idx: usize, cx: &mut Context<Self>) {
        if let Some(d) = self.provider_drafts.get_mut(idx) {
            d.enabled = !d.enabled;
            let state = if d.enabled { "enabled" } else { "disabled" };
            let label = if d.name.trim().is_empty() { format!("Provider {}", idx + 1) } else { d.name.clone() };
            self.status = format!("{label} {state} — Save settings to persist");
            cx.notify();
        }
    }

    pub fn on_provider_key(
        &mut self,
        idx: usize,
        field: ProviderField,
        ev: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.provider_drafts.get_mut(idx) else { return };
        if is_paste(&ev.keystroke) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = if field == ProviderField::Priority {
                    text.chars().filter(|c| c.is_ascii_digit()).take(3).collect()
                } else {
                    text.replace(['\r', '\n'], " ")
                };
                let (s, cursor) = d.text_cursor_mut(field);
                insert_at(s, cursor, &text);
            }
        } else if field == ProviderField::Priority {
            let mut tmp = d.priority.clone();
            let mut cur = d.priority_cursor;
            key_edit(&mut tmp, &mut cur, ev, false);
            tmp.retain(|c| c.is_ascii_digit());
            if tmp.len() > 3 {
                tmp.truncate(3);
            }
            d.priority = tmp;
            d.priority_cursor = d.priority.len();
        } else {
            let (s, cursor) = d.text_cursor_mut(field);
            key_edit(s, cursor, ev, false);
        }
        cx.notify();
    }

    pub fn on_project_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.trim().replace('\n', "");
                insert_at(&mut self.project_input, &mut self.project_cursor, &text);
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            self.open_project(cx);
            return;
        }
        key_edit(&mut self.project_input, &mut self.project_cursor, ev, false);
        cx.notify();
    }

    pub fn on_new_file_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n").replace('\n', "");
                insert_at(&mut self.new_file_input, &mut self.new_file_cursor, &text);
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            self.create_file(cx);
            return;
        }
        if ks.key == "escape" {
            self.show_new_file = false;
            self.new_file_input.clear();
            self.new_file_cursor = 0;
            cx.notify();
            return;
        }
        key_edit(&mut self.new_file_input, &mut self.new_file_cursor, ev, false);
        cx.notify();
    }

    pub fn on_editor_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                insert_at(&mut self.editor_content, &mut self.editor_cursor, &text);
                self.editor_dirty = true;
            }
            cx.notify();
            return;
        }
        if ks.modifiers.control && ks.key == "s" {
            self.save_editor(cx);
            return;
        }
        let changed = if ks.key == "enter" {
            insert_at(&mut self.editor_content, &mut self.editor_cursor, "\n");
            true
        } else {
            key_edit(&mut self.editor_content, &mut self.editor_cursor, ev, true)
        };
        if changed {
            self.editor_dirty = true;
        }
        cx.notify();
    }

    pub fn on_terminal_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Editing keys are forwarded to the shell (readline owns the
        // real cursor); the local string is only the "$ ..." preview.
        let ks = &ev.keystroke;
        let key: &str = &ks.key;
        let word = ks.modifiers.control || ks.modifiers.alt;
        // Ctrl+Shift+C copies the mouse selection.
        if ks.modifiers.control && ks.modifiers.shift && key.eq_ignore_ascii_case("c") {
            if let Some(sel) = self.term_sel {
                let text = crate::terminal::selected_text(&self.vt_rows, sel);
                if !text.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    self.status = "Copied terminal selection".into();
                }
            }
            cx.notify();
            return;
        }
        // Any other key means the user is at the prompt: snap to live
        // output and drop the selection.
        if self.term_sel.is_some() {
            self.term_sel = None;
        }
        self.terminal_scroll_bottom();
        match key {
            "enter" => {
                // Characters were already sent to the shell as typed (the
                // shell echoes them); only submit the line here. Re-sending
                // `terminal_input` here duplicated the command (lsls).
                self.terminal_input.clear();
                self.terminal_write(b"\n");
            }
            "backspace" => {
                if self.terminal_input.pop().is_some() {
                    self.terminal_write(b"\x7f");
                }
            }
            "delete" => self.terminal_write(b"\x1b[3~"),
            "left" => self.terminal_write(if word { b"\x1bb" } else { b"\x1b[D" }),
            "right" => self.terminal_write(if word { b"\x1bf" } else { b"\x1b[C" }),
            "home" => self.terminal_write(b"\x01"),
            "end" => self.terminal_write(b"\x05"),
            "up" => self.terminal_write(b"\x1b[A"),
            "down" => self.terminal_write(b"\x1b[B"),
            _ if ks.modifiers.control => match key.to_ascii_lowercase().as_str() {
                "a" => self.terminal_write(b"\x01"),
                "e" => self.terminal_write(b"\x05"),
                "u" => {
                    self.terminal_input.clear();
                    self.terminal_write(b"\x15");
                }
                "k" => self.terminal_write(b"\x0b"),
                "w" => {
                    self.terminal_write(b"\x17");
                    let trimmed_len = self.terminal_input.trim_end_matches(' ').len();
                    let cut = self.terminal_input[..trimmed_len]
                        .rfind(' ')
                        .map(|i| i + 1)
                        .unwrap_or(0);
                    self.terminal_input.truncate(cut);
                }
                "c" => self.terminal_write(b"\x03"),
                "d" => self.terminal_write(b"\x04"),
                "l" => self.terminal_write(b"\x0c"),
                "z" => self.terminal_write(b"\x1a"),
                _ => {}
            },
            _ if !ks.modifiers.alt => {
                let mut s = String::new();
                push_key_char(&mut s, ks);
                if !s.is_empty() {
                    self.terminal_input.push_str(&s);
                    self.terminal_write(s.as_bytes());
                }
            }
            _ => {}
        }
        cx.notify();
    }
}

// ----- cursor-based text editing (shared by chat/settings/project/editor) -----

fn clamp_cursor(text: &str, cursor: &mut usize) {
    if *cursor > text.len() {
        *cursor = text.len();
    }
    while *cursor > 0 && !text.is_char_boundary(*cursor) {
        *cursor -= 1;
    }
}

fn prev_boundary(text: &str, cursor: usize) -> usize {
    text[..cursor].char_indices().last().map(|(i, _)| i).unwrap_or(0)
}

fn next_boundary(text: &str, cursor: usize) -> usize {
    if cursor >= text.len() {
        return text.len();
    }
    text[cursor..]
        .char_indices()
        .nth(1)
        .map(|(i, _)| cursor + i)
        .unwrap_or(text.len())
}

fn line_start(text: &str, cursor: usize) -> usize {
    text[..cursor].rfind('\n').map(|i| i + 1).unwrap_or(0)
}

fn line_end(text: &str, cursor: usize) -> usize {
    text[cursor..].find('\n').map(|i| cursor + i).unwrap_or(text.len())
}

fn word_left_pos(text: &str, mut i: usize) -> usize {
    let start = line_start(text, i);
    while i > start && text[..i].ends_with(' ') {
        i = prev_boundary(text, i);
    }
    while i > start && !text[..i].ends_with(' ') {
        i = prev_boundary(text, i);
    }
    i
}

fn word_right_pos(text: &str, mut i: usize) -> usize {
    let end = line_end(text, i);
    while i < end && text[i..].starts_with(' ') {
        i = next_boundary(text, i);
    }
    while i < end && !text[i..].starts_with(' ') {
        i = next_boundary(text, i);
    }
    i
}

fn move_line(text: &str, cursor: usize, down: bool) -> usize {
    let ls = line_start(text, cursor);
    let col = text[ls..cursor].chars().count();
    let (target_start, target_end) = if down {
        let le = line_end(text, cursor);
        if le >= text.len() {
            return cursor;
        }
        let ns = le + 1;
        (ns, line_end(text, ns))
    } else {
        if ls == 0 {
            return cursor;
        }
        let pe = ls - 1;
        let ps = text[..pe].rfind('\n').map(|p| p + 1).unwrap_or(0);
        (ps, pe)
    };
    let mut idx = target_start;
    for _ in 0..col {
        if idx >= target_end {
            break;
        }
        idx = next_boundary(text, idx);
    }
    idx
}

pub(crate) fn insert_at(text: &mut String, cursor: &mut usize, s: &str) {
    clamp_cursor(text, cursor);
    text.insert_str(*cursor, s);
    *cursor += s.len();
}

/// Apply one editing key. Returns true when the text changed (vs pure
/// cursor movement). `insert` is the printable text for regular keys.
fn apply_edit(
    text: &mut String,
    cursor: &mut usize,
    key: &str,
    ctrl: bool,
    alt: bool,
    multiline: bool,
    insert: Option<&str>,
) -> bool {
    clamp_cursor(text, cursor);
    let lower = key.to_ascii_lowercase();
    if alt && key == "backspace" {
        let s = word_left_pos(text, *cursor);
        if s == *cursor {
            return false;
        }
        text.drain(s..*cursor);
        *cursor = s;
        return true;
    }
    if ctrl || alt {
        return match lower.as_str() {
            "a" if ctrl => {
                *cursor = line_start(text, *cursor);
                false
            }
            "e" if ctrl => {
                *cursor = line_end(text, *cursor);
                false
            }
            "u" if ctrl => {
                let s = line_start(text, *cursor);
                if s == *cursor {
                    return false;
                }
                text.drain(s..*cursor);
                *cursor = s;
                true
            }
            "k" if ctrl => {
                let e = line_end(text, *cursor);
                if e == *cursor {
                    return false;
                }
                text.drain(*cursor..e);
                true
            }
            "w" if ctrl => {
                let s = word_left_pos(text, *cursor);
                if s == *cursor {
                    return false;
                }
                text.drain(s..*cursor);
                *cursor = s;
                true
            }
            "left" => {
                *cursor = word_left_pos(text, *cursor);
                false
            }
            "right" => {
                *cursor = word_right_pos(text, *cursor);
                false
            }
            _ => false,
        };
    }
    match key {
        "backspace" => {
            if *cursor == 0 {
                return false;
            }
            let p = prev_boundary(text, *cursor);
            text.drain(p..*cursor);
            *cursor = p;
            true
        }
        "delete" => {
            if *cursor >= text.len() {
                return false;
            }
            let n = next_boundary(text, *cursor);
            text.drain(*cursor..n);
            true
        }
        "left" => {
            *cursor = prev_boundary(text, *cursor);
            false
        }
        "right" => {
            *cursor = next_boundary(text, *cursor);
            false
        }
        "home" => {
            *cursor = line_start(text, *cursor);
            false
        }
        "end" => {
            *cursor = line_end(text, *cursor);
            false
        }
        "up" if multiline => {
            *cursor = move_line(text, *cursor, false);
            false
        }
        "down" if multiline => {
            *cursor = move_line(text, *cursor, true);
            false
        }
        "enter" => false, // callers handle Enter (send / newline / save)
        _ => match insert {
            Some(s) => {
                insert_at(text, cursor, s);
                true
            }
            None => false,
        },
    }
}

pub(crate) fn key_edit(text: &mut String, cursor: &mut usize, ev: &KeyDownEvent, multiline: bool) -> bool {
    let ks = &ev.keystroke;
    let insert_owned: Option<String> = if ks.modifiers.control || ks.modifiers.alt {
        None
    } else if ks.key == "space" {
        Some(" ".into())
    } else if ks.key.chars().count() == 1 {
        match ks.key_char.as_deref().filter(|c| !c.chars().any(|ch| ch.is_control())) {
            Some(c) => Some(c.to_string()),
            None => Some(ks.key.to_string()),
        }
    } else {
        None
    };
    apply_edit(
        text,
        cursor,
        &ks.key,
        ks.modifiers.control,
        ks.modifiers.alt,
        multiline,
        insert_owned.as_deref(),
    )
}

/// Pattern for an "Allow always" rule: shell commands allow the whole
/// program (`git *`); other actions match the exact resource.
fn allow_pattern(action: &str, resource: &str) -> String {
    if action == "shell" {
        let program = resource.split_whitespace().next().unwrap_or("*");
        if program.contains('*') {
            program.to_string()
        } else {
            format!("{program} *")
        }
    } else {
        resource.to_string()
    }
}

pub(crate) fn paste_from_clipboard(cx: &mut Context<RamboApp>) -> Option<String> {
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
            if matches!(name.as_str(), ".git" | "target" | "node_modules") || name == ".env" {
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

#[cfg(test)]
mod tests {
    use super::apply_edit;

    #[test]
    fn insert_mid_string_after_left() {
        let mut t = "abcd".to_string();
        let mut c = 4usize;
        assert!(!apply_edit(&mut t, &mut c, "left", false, false, true, None));
        assert!(apply_edit(&mut t, &mut c, "x", false, false, true, Some("X")));
        assert_eq!(t, "abcXd");
        assert_eq!(c, 4);
    }

    #[test]
    fn backspace_delete_home_end() {
        let mut t = "abcd".to_string();
        let mut c = 2usize;
        assert!(apply_edit(&mut t, &mut c, "backspace", false, false, true, None));
        assert_eq!((t.as_str(), c), ("acd", 1));
        assert!(apply_edit(&mut t, &mut c, "delete", false, false, true, None));
        assert_eq!((t.as_str(), c), ("ad", 1));
        assert!(!apply_edit(&mut t, &mut c, "home", false, false, true, None));
        assert_eq!(c, 0);
        assert!(!apply_edit(&mut t, &mut c, "end", false, false, true, None));
        assert_eq!(c, 2);
    }

    #[test]
    fn ctrl_w_deletes_word_and_ctrl_u_line_start() {
        let mut t = "hello world".to_string();
        let mut c = t.len();
        assert!(apply_edit(&mut t, &mut c, "w", true, false, true, None));
        assert_eq!((t.as_str(), c), ("hello ", 6));
        assert!(apply_edit(&mut t, &mut c, "u", true, false, true, None));
        assert_eq!((t.as_str(), c), ("", 0));
    }

    #[test]
    fn up_down_moves_by_line_column() {
        let mut t = "ab\ncdef\ngh".to_string();
        let mut c = 6usize; // after "cde" on line 2 (column 3)
        assert!(!apply_edit(&mut t, &mut c, "up", false, false, true, None));
        assert_eq!(c, 2); // clamped to end of "ab"
        assert!(!apply_edit(&mut t, &mut c, "down", false, false, true, None));
        assert_eq!(c, 5); // line 2, column 2
    }
}

pub fn transcript_from_session(session: &Session) -> Vec<Item> {
    // Walk the leaf path (same branch context_messages builds), but keep
    // persisted thinking traces, which context building ignores.
    let mut path = Vec::new();
    let mut cur = session.leaf.clone();
    while let Some(id) = cur {
        let Some(entry) = session.entries.iter().find(|e| e.id == id) else { break };
        path.push(entry.clone());
        cur = entry.parent_id.clone();
    }
    path.reverse();
    let mut items = Vec::new();
    for entry in path {
        match entry.kind {
            EntryKind::Message { message } => match message {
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
            },
            EntryKind::Custom { custom_type, data } if custom_type == "thinking" => {
                if let Some(text) = data.get("text").and_then(serde_json::Value::as_str) {
                    items.push(Item::Thinking { text: text.to_string(), done: true });
                }
            }
            EntryKind::CustomMessage { content, custom_type, .. } => {
                items.push(Item::User(format!("[{custom_type}] {content}")));
            }
            EntryKind::BranchSummary { summary, .. } => {
                items.push(Item::User(format!("[Branch summary]\n{summary}")));
            }
            _ => {}
        }
    }
    items
}

