use crate::RamboApp;
use crate::terminal::{CellPos, cell_size};
use crate::theme::*;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, InteractiveElement, MouseButton, SharedString, Window, div, px, rgb};

impl RamboApp {
    pub(crate) fn render_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let files = self.files.clone();
        let selected_rel = self
            .editor_path
            .as_ref()
            .and_then(|p| p.strip_prefix(&self.project).ok())
            .map(|r| r.to_string_lossy().into_owned());
        let mut list = div().flex().flex_col().gap_1();
        for f in files.into_iter().take(400) {
            let name = f.clone();
            let is_selected = selected_rel.as_deref() == Some(f.as_str());
            let (dir_part, file_part) = match f.rsplit_once('/') {
                Some((d, n)) => (format!("{d}/"), n.to_string()),
                None => (String::new(), f.clone()),
            };
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("file-{f}"))))
                    .cursor_pointer().px_1().py_1().rounded_md()
                    .border_l_2().border_color(rgb(if is_selected { ACCENT } else { PANEL2 }))
                    .bg(rgb(if is_selected { HOVER } else { PANEL2 })).text_color(rgb(TEXT))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(&name, cx)))
                    .child(
                        div().flex().flex_row().flex_wrap().gap_0()
                            .child(if dir_part.is_empty() {
                                div()
                            } else {
                                div().text_xs().text_color(rgb(MUTED)).child(dir_part)
                            })
                            .child(div().child(file_part)),
                    ),
            );
        }
        let mut root = div().flex().flex_col().gap_2().p_3().w(px(280.)).h_full().border_r_1().border_color(rgb(BORDER))
            .child(div().flex().flex_row().gap_2().items_center()
                .child(page_title("Files"))
                .child(div().text_color(rgb(MUTED)).child(format!("{} in {}", self.files.len(), self.project.display())))
                .child(div().flex_1())
                .child(
                    btn("new-file", "New file", ACCENT).on_click(cx.listener(|this, _, window, cx| {
                        this.show_new_file = true;
                        window.focus(&this.new_file_focus, cx);
                        cx.notify();
                    })),
                ));
        if self.show_new_file {
            root = root.child(
                div().flex().flex_row().gap_1().items_center()
                    .child(
                        div().id("new-file-input").track_focus(&self.new_file_focus)
                            .on_key_down(cx.listener(Self::on_new_file_key))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                window.focus(&this.new_file_focus, cx);
                            }))
                            .flex_1().px_1().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if self.new_file_focus.is_focused(window) { ACCENT } else { BORDER }))
                            .child(if self.new_file_input.is_empty() {
                                div().text_color(rgb(MUTED)).child("path/to/new-file.txt")
                            } else {
                                div().child(cursor_text(&self.new_file_input, self.new_file_cursor))
                            }),
                    )
                    .child(btn("create-file-confirm", "Create", ACCENT).on_click(cx.listener(|this, _, _, cx| this.create_file(cx))))
                    .child(btn("create-file-cancel", "Cancel", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                        this.show_new_file = false;
                        this.new_file_input.clear();
                        this.new_file_cursor = 0;
                        cx.notify();
                    }))),
            );
        }
        root.child(div().id("scroll-list").flex().flex_col().flex_1().overflow_y_scroll().child(list))
    }

    pub(crate) fn render_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rel_path = self
            .editor_path
            .as_ref()
            .map(|p| {
                p.strip_prefix(&self.project)
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| p.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| "No file open".into());
        let (title_dir, title_file) = match rel_path.rsplit_once('/') {
            Some((d, n)) => (format!("{d}/"), n.to_string()),
            None => (String::new(), rel_path.clone()),
        };
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(page_title("Editor"))
                .child(
                    div().flex().flex_row().gap_0().items_center()
                        .child(if title_dir.is_empty() { div() } else { div().text_xs().text_color(rgb(MUTED)).child(title_dir) })
                        .child(div().child(title_file))
                        .child(if self.editor_dirty {
                            div().ml_2().text_xs().text_color(rgb(ACCENT)).child("● modified")
                        } else {
                            div()
                        }),
                )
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
                    .flex_1().w_full().p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if self.editor_focus.is_focused(window) { ACCENT } else { BORDER }))
                    .overflow_y_scroll()
                    .child(if self.editor_path.is_none() && self.editor_content.is_empty() {
                        lines("No file open\nPick a file on the left, or use New file to create one.", 10)
                    } else {
                        let mut col = div().flex().flex_col();
                        let hl_lines = crate::highlight::highlight_lines(
                            &self.editor_content,
                            self.editor_path.as_deref(),
                            600,
                            self.editor_cursor,
                        );
                        for (i, hl) in hl_lines.into_iter().enumerate() {
                            let ranges: Vec<_> = hl
                                .ranges
                                .into_iter()
                                .map(|(r, s)| {
                                    (
                                        r,
                                        gpui::HighlightStyle {
                                            color: Some(rgb(s.color).into()),
                                            font_style: if s.italic { Some(gpui::FontStyle::Italic) } else { None },
                                            font_weight: if s.bold { Some(gpui::FontWeight::BOLD) } else { None },
                                            ..Default::default()
                                        },
                                    )
                                })
                                .collect();
                            let mut style = gpui::TextStyle::default();
                            style.font_family = "monospace".into();
                            style.color = rgb(TEXT).into();
                            style.font_size = px(13.).into();
                            style.white_space = gpui::WhiteSpace::Nowrap;
                            col = col.child(
                                div().flex().flex_row()
                                    .child(
                                        div().w(px(44.)).pr_2().text_right()
                                            .text_color(rgb(MUTED))
                                            .child(format!("{}", i + 1)),
                                    )
                                    .child(
                                        div().flex_1().child(
                                            gpui::StyledText::new(hl.text).with_default_highlights(&style, ranges),
                                        ),
                                    ),
                            );
                        }
                        col
                    }),
            )
    }

    pub(crate) fn render_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shell = self.terminal.as_ref().map(|t| t.shell.clone()).unwrap_or_else(|| "no shell".into());
        let out = self.terminal_text.clone();
        let out_for_attach = out.clone();
        // Resize PTY + VT grid to the actual terminal area (on change only).
        {
            let (cw, ch) = cell_size(window);
            self.term_metrics = (cw, ch);
            let vp = window.viewport_size();
            let avail_w = (f32::from(vp.width) - 56. - 32.).max(160.);
            let avail_h = (f32::from(vp.height) - 170.).max(120.);
            let cols = ((avail_w / cw) as usize).clamp(20, 400);
            let rows = ((avail_h / ch) as usize).clamp(5, 200);
            if self.term_size != Some((cols, rows)) {
                self.term_size = Some((cols, rows));
                if let Some(t) = &self.terminal {
                    t.resize(cols, rows);
                }
            }
        }
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center().h(px(28.))
                .child(page_title("Terminal"))
                .child(div().text_color(rgb(MUTED)).child(shell))
                .child(btn("term-attach", "Attach output to chat", YELLOW)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let tail: String = out_for_attach.chars().rev().take(3000).collect::<String>().chars().rev().collect();
                        let current = this.chat_state.read(cx).value().to_string();
                        let mut next = String::new();
                        if !current.is_empty() {
                            next.push_str(&current);
                            next.push('\n');
                        }
                        next.push_str("Terminal output:\n");
                        next.push_str(&tail);
                        this.chat_state.update(cx, |state, cx| state.set_value(next, window, cx));
                        cx.notify();
                    }))))
            .child(
                div()
                    .id("term-grid")
                    .track_focus(&self.terminal_focus)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(DARK))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, cx.listener(Self::on_term_mouse_down))
                    .on_mouse_move(cx.listener(Self::on_term_mouse_move))
                    .on_mouse_up(MouseButton::Left, cx.listener(Self::on_term_mouse_up))
                    .on_scroll_wheel(cx.listener(Self::on_term_scroll))
                    .child(div().flex().flex_col().children(self.vt_rows.iter().map(vt_line))),
            )
            .child(
                div()
                    .id("terminal-input")
                    .track_focus(&self.terminal_focus)
                    .on_key_down(cx.listener(Self::on_terminal_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.terminal_focus, cx);
                    }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if self.terminal_focus.is_focused(window) { ACCENT } else { BORDER }))
                    .child(format!("$ {}▌", self.terminal_input)),
            )
    }

    /// Re-snapshot the terminal grid with the current selection overlay.
    fn term_refresh(&mut self) {
        let vt = self.terminal.as_ref().map(|t| t.vt.clone());
        if let Some(vt) = vt {
            let rows = crate::terminal::snapshot_rows_sel(&vt, self.term_sel);
            self.terminal_text = crate::terminal::plain_text(&rows);
            self.vt_rows = rows;
        }
    }

    /// Snap viewport back to the live row and refresh (on typing).
    pub(crate) fn terminal_scroll_bottom(&mut self) {
        if let Some(t) = &self.terminal {
            if let Ok(mut st) = t.vt.lock() {
                st.scroll_bottom();
            }
        }
        self.term_refresh();
    }

    fn term_cell_at(&self, pos: gpui::Point<gpui::Pixels>) -> CellPos {
        // Grid origin in window coords: rail 56 + page pad 12 + grid pad 8;
        // header 28 + page pad 12 + gap 8 + grid pad 8.
        let (cw, ch) = self.term_metrics;
        let col = ((f32::from(pos.x) - 76.) / cw.max(1.)).max(0.) as usize;
        let row = ((f32::from(pos.y) - 56.) / ch.max(1.)).max(0.) as usize;
        let max_row = self.vt_rows.len().saturating_sub(1);
        CellPos { row: row.min(max_row), col }
    }

    pub(crate) fn on_term_scroll(
        &mut self,
        ev: &gpui::ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let lines = match ev.delta {
            gpui::ScrollDelta::Lines(p) => p.y,
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y) / self.term_metrics.1.max(1.),
        };
        let n = lines.round() as i32;
        if n == 0 {
            return;
        }
        if let Some(t) = &self.terminal {
            if let Ok(mut st) = t.vt.lock() {
                st.scroll(n);
            }
        }
        self.term_refresh();
        cx.notify();
    }

    pub(crate) fn on_term_mouse_down(
        &mut self,
        ev: &gpui::MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.terminal_focus, cx);
        let cell = self.term_cell_at(ev.position);
        self.term_sel = Some(crate::terminal::TermSelection { anchor: cell, end: cell });
        self.term_refresh();
        cx.notify();
    }

    pub(crate) fn on_term_mouse_move(
        &mut self,
        ev: &gpui::MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.pressed_button != Some(MouseButton::Left) {
            return;
        }
        let Some(sel) = self.term_sel else { return };
        let cell = self.term_cell_at(ev.position);
        if cell != sel.end {
            self.term_sel = Some(crate::terminal::TermSelection { anchor: sel.anchor, end: cell });
            self.term_refresh();
            cx.notify();
        }
    }

    pub(crate) fn on_term_mouse_up(
        &mut self,
        _ev: &gpui::MouseUpEvent,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(crate) fn render_changes(&mut self, cx: &mut Context<Self>) -> Div {
        // Same tinted per-file hunks as the Review pane (was a --stat dump).
        let files = crate::project::changed_files(&self.project);
        let mut diff_col = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(rgb(MUTED)).child("DIFF vs HEAD"));
        if files.is_empty() {
            diff_col = diff_col.child(
                div().text_color(rgb(MUTED)).child("No changes. Working tree clean (or not a git repository)."),
            );
        }
        for rel in &files {
            diff_col = diff_col.child(div().mt_2().child(SharedString::from(rel.clone())));
            let dlines = crate::panes::file_diff_lines(&self.project, rel);
            if dlines.is_empty() {
                diff_col = diff_col.child(
                    div().text_xs().text_color(rgb(MUTED)).child("(untracked or binary — no diff)"),
                );
            }
            for line in dlines.into_iter().take(120) {
                diff_col = diff_col.child(diff_line_div(&line));
            }
        }
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(page_title("Changes"))
                .child(btn("refresh-changes", "Refresh", YELLOW)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.refresh_changes();
                        this.status = "Changes refreshed".into();
                        cx.notify();
                    })))
                .child(btn("undo-turn", format!("Undo last turn ({})", self.snapshot_count), RED)
                    .on_click(cx.listener(|this, _, _, cx| this.undo_last_snapshot(cx)))))
            .child(div().text_color(rgb(MUTED)).text_xs().child("Snapshots are taken before every turn · per-file diff vs HEAD"))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(diff_col))
    }

    pub(crate) fn render_system(&mut self) -> Div {
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let os_line = os.lines().find(|l| l.starts_with("PRETTY_NAME="))
            .map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())
            .unwrap_or_else(|| "Linux".into());
        let kernel = std::process::Command::new("uname").arg("-srmo").output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let hostname = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
        let rows: Vec<(&str, String)> = vec![
            ("OS", os_line),
            ("Kernel", kernel),
            ("Hostname", hostname),
            ("Project", self.project.display().to_string()),
            ("Model", self.host.settings.model.clone()),
            ("Base URL", self.host.settings.resolve_base_url()),
            ("API key configured", self.host.settings.resolve_api_key(&self.host.paths).is_some().to_string()),
            ("Sessions", self.sessions.len().to_string()),
            ("Tools loaded", self.tools.len().to_string()),
        ];
        let mut list = div().flex().flex_col().gap_2();
        for (k, v) in rows {
            list = list.child(
                div().flex().flex_row().gap_2()
                    .child(div().w(px(190.)).text_color(rgb(MUTED)).child(k.to_string()))
                    .child(div().child(v)),
            );
        }
        if !self.host.diagnostics.is_empty() {
            list = list.child(
                div().flex().flex_col().gap_1().mt_2()
                    .child(label("DIAGNOSTICS", MUTED))
                    .child(lines(&self.host.diagnostics.join("\n"), 20)),
            );
        }
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(page_title("System"))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().child(list))
    }

    pub(crate) fn render_tools(&mut self, cx: &mut Context<Self>) -> Div {
        let inv = self.host.inventory.clone();
        let mut list = div().flex().flex_col().gap_1();
        for t in &inv {
            let (badge, badge_color) = if t.bundled { ("bundled", ACCENT) } else { ("host", MUTED) };
            list = list.child(
                div().flex().flex_row().gap_2().items_center().px_2().py_1().rounded_md().bg(rgb(PANEL2))
                    .child(div().w(px(150.)).child(t.name.clone()))
                    .child(
                        div().text_xs().text_color(rgb(badge_color)).border_1().border_color(rgb(BORDER))
                            .rounded_md().px_1().child(badge),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child(t.version.clone()))
                    .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child(t.path.clone())),
            );
        }
        let agent_tools: Vec<String> = self.tools.iter().map(|t| t.def().name).collect();
        let list = list.child(
            div().mt_2().text_color(rgb(MUTED)).text_xs()
                .child(format!("Agent tools ({}): {}", agent_tools.len(), agent_tools.join(", "))),
        );
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(div().flex().flex_row().gap_2().items_center()
                .child(page_title("Tools"))
                .child(div().text_color(rgb(MUTED)).child(format!("{} available on this computer", inv.len())))
                .child(div().flex_1())
                .child(btn("rescan-tools", "Rescan", YELLOW)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.host.rescan_inventory();
                        this.status = "Host tools rescanned".into();
                        cx.notify();
                    }))))
            .child(div().text_color(rgb(MUTED)).text_xs().child("Bundled: rg fd jq yq curl aria2c ffmpeg sqlite3 zstd bat pandoc python3 · others host-detected"))
            .child(div().id("scroll-pane").flex().flex_col().flex_1().overflow_y_scroll().child(list))
    }
}
