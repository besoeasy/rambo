use crate::RamboApp;
use crate::theme::*;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, InteractiveElement, MouseButton, SharedString, div, px, rgb};

impl RamboApp {
    pub(crate) fn render_files(&mut self, cx: &mut Context<Self>) -> Div {
        let files = self.files.clone();
        let mut list = div().flex().flex_col().gap_1();
        for f in files.into_iter().take(400) {
            let name = f.clone();
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("file-{f}"))))
                    .cursor_pointer().px_1().py_1().rounded_md().bg(rgb(PANEL2)).text_color(rgb(TEXT))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(&name, cx)))
                    .child(f),
            );
        }
        div().flex().flex_col().gap_2().p_2().w(px(280.)).h_full().border_r_1().border_color(rgb(BORDER))
            .child(div().flex().flex_row().gap_2()
                .child(label("FILES", ACCENT))
                .child(div().text_color(rgb(MUTED)).child(format!("{} in {}", self.files.len(), self.project.display()))))
            .child(div().id("scroll-list").flex().flex_col().flex_1().overflow_y_scroll().child(list))
    }

    pub(crate) fn render_editor(&mut self, cx: &mut Context<Self>) -> Div {
        let title = self.editor_path.as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "No file open".into());
        let dirty = if self.editor_dirty { " *modified" } else { "" };
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(label("EDITOR", ACCENT))
                .child(div().text_color(rgb(MUTED)).child(format!("{title}{dirty}")))
                .child(btn("save-editor", "Save (Ctrl+S)", GREEN)
                    .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx)))))
            .child(
                div()
                    .id("editor-input")
                    .track_focus(&self.editor_focus)
                    .on_key_down(cx.listener(Self::on_editor_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.editor_focus, cx);
                    }))
                    .flex_1().w_full().p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                    .overflow_y_scroll()
                    .child(lines(&format!("{}▌", self.editor_content), 600)),
            )
    }

    pub(crate) fn render_terminal(&mut self, cx: &mut Context<Self>) -> Div {
        let shell = self.terminal.as_ref().map(|t| t.shell.clone()).unwrap_or_else(|| "no shell".into());
        let out = self.terminal_text.clone();
        let out_for_attach = out.clone();
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(label("TERMINAL", ACCENT))
                .child(div().text_color(rgb(MUTED)).child(shell))
                .child(btn("term-attach", "Attach output to chat", YELLOW)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let tail: String = out_for_attach.chars().rev().take(3000).collect::<String>().chars().rev().collect();
                        if !this.chat_input.is_empty() {
                            this.chat_input.push('\n');
                        }
                        this.chat_input.push_str("Terminal output:\n");
                        this.chat_input.push_str(&tail);
                        cx.notify();
                    }))))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(lines(&tail_lines(&out, 500), 500)))
            .child(
                div()
                    .id("terminal-input")
                    .track_focus(&self.terminal_focus)
                    .on_key_down(cx.listener(Self::on_terminal_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.terminal_focus, cx);
                    }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                    .child(format!("$ {}▌", self.terminal_input)),
            )
    }

    pub(crate) fn render_changes(&mut self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(label("CHANGES", ACCENT))
                .child(btn("refresh-changes", "Refresh", YELLOW)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_changes();
                        this.status = "Changes refreshed".into();
                        cx.notify();
                    })))
                .child(btn("undo-turn", format!("Undo last turn ({})", self.snapshot_count), RED)
                    .on_click(cx.listener(|this, _, _, cx| this.undo_last_snapshot(cx)))))
            .child(div().text_color(rgb(MUTED)).child("Snapshots are taken before every turn · git status + diff --stat"))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(lines(&self.changes_text, 200)))
    }

    pub(crate) fn render_system(&mut self) -> Div {
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let os_line = os.lines().find(|l| l.starts_with("PRETTY_NAME="))
            .map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())
            .unwrap_or_else(|| "Linux".into());
        let kernel = std::process::Command::new("uname").arg("-srmo").output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let hostname = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
        let mut body = String::new();
        body.push_str(&format!("OS: {os_line}\nKernel: {kernel}\nHostname: {hostname}\n"));
        body.push_str(&format!("Project: {}\n", self.project.display()));
        body.push_str(&format!("Model: {}\nBase URL: {}\n", self.host.settings.model, self.host.settings.resolve_base_url()));
        body.push_str(&format!("API key configured: {}\n", self.host.settings.resolve_api_key(&self.host.paths).is_some()));
        body.push_str(&format!("Sessions: {}\nTools loaded: {}\n", self.sessions.len(), self.tools.len()));
        if !self.host.diagnostics.is_empty() {
            body.push_str(&format!("Diagnostics: {:?}\n", self.host.diagnostics));
        }
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(label("SYSTEM", ACCENT))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(lines(&body, 100)))
    }

    pub(crate) fn render_tools(&mut self, cx: &mut Context<Self>) -> Div {
        let inv = self.host.inventory.clone();
        let mut body = String::new();
        body.push_str(&format!("Available tools on this computer ({}):\n\n", inv.len()));
        for t in &inv {
            body.push_str(&format!(
                "{:<16} {:<8} {}  {}\n",
                t.name,
                if t.bundled { "bundled" } else { "host" },
                t.version,
                t.path
            ));
        }
        let agent_tools: Vec<String> = self.tools.iter().map(|t| t.def().name).collect();
        body.push_str(&format!("\nAgent tools ({}): {}\n", agent_tools.len(), agent_tools.join(", ")));
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(label("TOOLS", ACCENT))
                .child(btn("rescan-tools", "Rescan", YELLOW)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.host.rescan_inventory();
                        this.status = "Host tools rescanned".into();
                        cx.notify();
                    }))))
            .child(div().text_color(rgb(MUTED)).child("Bundled: rg fd jq yq curl aria2c ffmpeg sqlite3 zstd bat pandoc python3 · others host-detected"))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(lines(&body, 400)))
    }
}
