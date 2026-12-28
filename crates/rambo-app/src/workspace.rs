use crate::RamboApp;
use crate::terminal::{CellPos, cell_size};
use crate::theme::*;
use gpui::prelude::*;
use gpui::{Context, Div, InteractiveElement, MouseButton, SharedString, Window, div, px, rgb};

impl RamboApp {
    pub(crate) fn render_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let shell = self.terminal.as_ref().map(|t| t.shell.clone()).unwrap_or_else(|| "no shell".into());
        let out = self.terminal_text.clone();
        let out_for_attach = out.clone();
        // Resize PTY + VT grid to the actual terminal area (on change only).
        {
            let (cw, ch) = cell_size(window);
            self.term_metrics = (cw, ch);
            let vp = window.viewport_size();
            let avail_w = (f32::from(vp.width) - 64. - 24.).max(160.);
            let avail_h = (f32::from(vp.height) - 116.).max(120.);
            let cols = ((avail_w / cw) as usize).clamp(20, 400);
            let rows = ((avail_h / ch) as usize).clamp(5, 200);
            if self.term_size != Some((cols, rows)) {
                self.term_size = Some((cols, rows));
                if let Some(t) = &self.terminal {
                    t.resize(cols, rows);
                }
            }
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .h(px(44.))
                    .px_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(page_title("Terminal"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(shell))
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Click grid to focus · scroll for history · Ctrl+Shift+C copies"),
                    )
                    .child(
                        btn("term-attach", "Attach to chat", PANEL2).on_click(cx.listener(move |this, _, window, cx| {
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
                        })),
                    ),
            )
            .child(
                div()
                    .id("term-grid")
                    .track_focus(&self.terminal_focus)
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_3()
                    .py_3()
                    .bg(rgb(crate::terminal::TERM_BG))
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
                        cx.notify();
                    }))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_2()
                    .bg(rgb(PANEL))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(div().font_family("monospace").text_color(rgb(MUTED)).child("$"))
                    .child(
                        div()
                            .flex_1()
                            .font_family("monospace")
                            .text_color(rgb(TEXT))
                            .child(format!("{}▌", self.terminal_input)),
                    ),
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
        // Grid origin in window coords: rail 64 + grid pad 12;
        // header 44 + grid pad 12.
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
        let files = crate::project::changed_files(&self.project);
        let count = files.len();
        let mut cards = div().flex().flex_col().gap_3();
        if files.is_empty() {
            cards = cards.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .py_12()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .bg(rgb(PANEL))
                    .child(div().text_color(rgb(TEXT)).font_weight(gpui::FontWeight::MEDIUM).child("Working tree clean"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child("Files modified by the agent or editor appear here with a per-file diff vs HEAD."),
                    ),
            );
        } else {
            for rel in &files {
                cards = cards.child(crate::diff::render_diff_card(&self.project, rel, 120));
            }
            cards = cards.child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("Snapshots are taken before every turn · diffs include staged and unstaged changes vs HEAD"),
            );
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .h(px(44.))
                    .px_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(page_title("Changes"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!("{count} files changed")))
                    .child(div().flex_1())
                    .child(
                        btn("refresh-changes", "Refresh", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                            this.refresh_changes();
                            this.status = "Changes refreshed".into();
                            cx.notify();
                        })),
                    )
                    .child(
                        btn(
                            "undo-turn",
                            format!("Undo last turn ({})", self.snapshot_count),
                            if self.snapshot_count > 0 { RED } else { PANEL2 },
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.undo_last_snapshot(cx))),
                    ),
            )
            .child(
                div()
                    .id("scroll-pane")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_4()
                    .child(div().w_full().max_w(px(1000.)).flex().flex_col().gap_3().child(cards)),
            )
    }

    pub(crate) fn render_system(&mut self) -> Div {
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let os_line = os.lines().find(|l| l.starts_with("PRETTY_NAME="))
            .map(|l| l.trim_start_matches("PRETTY_NAME=").trim_matches('"').to_string())
            .unwrap_or_else(|| "Linux".into());
        let kernel = std::process::Command::new("uname").arg("-srmo").output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        let hostname = std::fs::read_to_string("/etc/hostname").unwrap_or_default().trim().to_string();
        let api_configured = self.host.settings.resolve_api_key(&self.host.paths).is_some();

        let machine = system_card(
            "Machine",
            "Host identity reported by the Linux system.",
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(system_tile("OS", &os_line))
                .child(system_tile("Kernel", &kernel))
                .child(system_tile("Hostname", &hostname)),
        );
        let runtime = system_card(
            "Workspace",
            "Active project and model endpoint for this session.",
            div()
                .flex()
                .flex_col()
                .child(system_row("Project", &self.project.display().to_string(), true))
                .child(system_row("Model", &self.host.settings.model, true))
                .child(system_row("Base URL", &self.host.settings.resolve_base_url(), true))
                .child(system_row("API key", if api_configured { "configured" } else { "not configured" }, false))
                .child(system_row("Sessions", &self.sessions.len().to_string(), false))
                .child(system_row("Tools loaded", &self.tools.len().to_string(), false))
                .child(system_row("Status", &self.status, false)),
        );
        let diag_body = if self.host.diagnostics.is_empty() {
            div().id("diagnostics-scroll").text_xs().text_color(rgb(MUTED)).child("No diagnostics reported.")
        } else {
            div()
                .id("diagnostics-scroll")
                .max_h(px(220.))
                .overflow_y_scroll()
                .p_3()
                .rounded_md()
                .bg(rgb(DARK))
                .border_1()
                .border_color(rgb(BORDER))
                .font_family("monospace")
                .text_xs()
                .text_color(rgb(MUTED))
                .child(lines(&self.host.diagnostics.join("\n"), 20))
        };
        let diagnostics = system_card("Diagnostics", "Startup notes from host, project and tool scanning.", div().child(diag_body));

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(44.))
                    .px_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(page_title("System"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(truncate(&hostname, 30)))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(rgb(MUTED)).child("Linux · Wayland")),
            )
            .child(
                div()
                    .id("scroll-pane")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1000.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(machine)
                            .child(runtime)
                            .child(diagnostics),
                    ),
            )
    }

    pub(crate) fn render_tools(&mut self, cx: &mut Context<Self>) -> Div {
        let mut inv = self.host.inventory.clone();
        inv.sort_by(|a, b| a.name.cmp(&b.name));
        let bundled: Vec<_> = inv.iter().filter(|t| t.bundled).cloned().collect();
        let host: Vec<_> = inv.iter().filter(|t| !t.bundled).cloned().collect();
        let total = inv.len();

        let mut bundled_rows = div().flex().flex_col();
        if bundled.is_empty() {
            bundled_rows = bundled_rows.child(div().text_xs().text_color(rgb(MUTED)).child("No bundled tools found."));
        }
        for t in &bundled {
            bundled_rows = bundled_rows.child(tool_row(t));
        }
        let mut host_rows = div().flex().flex_col();
        if host.is_empty() {
            host_rows = host_rows.child(div().text_xs().text_color(rgb(MUTED)).child("No host tools detected yet."));
        }
        for t in &host {
            host_rows = host_rows.child(tool_row(t));
        }

        let agent_tools: Vec<String> = self.tools.iter().map(|t| t.def().name).collect();
        let mut chips = div().flex().flex_row().flex_wrap().gap_2();
        for name in &agent_tools {
            chips = chips.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(PANEL2))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .font_family("monospace")
                    .text_xs()
                    .text_color(rgb(TEXT))
                    .child(name.clone()),
            );
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .h(px(44.))
                    .px_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(page_title("Tools"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!("{total} available")))
                    .child(div().flex_1())
                    .child(
                        btn("rescan-tools", "Rescan", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                            this.host.rescan_inventory();
                            this.status = "Host tools rescanned".into();
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .id("scroll-pane")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_4()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(1000.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(MUTED))
                                    .child("Bundled binaries ship inside the AppImage · host tools are detected from PATH"),
                            )
                            .child(system_card(
                                "Bundled toolbox",
                                &format!("{} binaries bundled in the AppImage.", bundled.len()),
                                bundled_rows,
                            ))
                            .child(system_card(
                                "Host tools",
                                &format!("{} tools detected on this computer.", host.len()),
                                host_rows,
                            ))
                            .child(system_card(
                                "Agent tools",
                                &format!("{} tool definitions exposed to the model.", agent_tools.len()),
                                div().flex().flex_row().child(chips),
                            )),
                    ),
            )
    }
}

fn tool_row(t: &rambo_tools::system::HostTool) -> Div {
    let color = if t.bundled { ACCENT } else { MUTED };
    div()
        .flex()
        .flex_row()
        .gap_3()
        .items_center()
        .px_2()
        .py_2()
        .border_b_1()
        .border_color(rgb(PANEL2))
        .child(div().w(px(120.)).font_family("monospace").text_xs().text_color(rgb(TEXT)).child(t.name.clone()))
        .child(
            div()
                .text_xs()
                .text_color(rgb(color))
                .px_1()
                .rounded_md()
                .border_1()
                .border_color(rgb(BORDER))
                .child(if t.bundled { "bundled" } else { "host" }),
        )
        .child(
            div()
                .w(px(230.))
                .text_xs()
                .text_color(rgb(MUTED))
                .child(truncate(&t.version.replace('\n', " "), 30)),
        )
        .child(
            div()
                .flex_1()
                .font_family("monospace")
                .text_xs()
                .text_color(rgb(MUTED))
                .child(truncate(&t.path, 70)),
        )
}

fn system_card(title: &'static str, description: &str, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(px(12.))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child(title))
                .child(div().text_xs().text_color(rgb(MUTED)).child(description.to_string())),
        )
        .child(body)
}

fn system_tile(label: &'static str, value: &str) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .rounded_md()
        .bg(rgb(PANEL2))
        .border_1()
        .border_color(rgb(BORDER))
        .child(div().text_xs().text_color(rgb(MUTED)).child(label))
        .child(div().text_sm().text_color(rgb(TEXT)).child(truncate(value, 42)))
}

fn system_row(label: &'static str, value: &str, mono: bool) -> Div {
    div()
        .flex()
        .flex_row()
        .gap_3()
        .items_start()
        .py_2()
        .border_b_1()
        .border_color(rgb(PANEL2))
        .child(div().w(px(150.)).text_xs().text_color(rgb(MUTED)).child(label))
        .child(
            div()
                .flex_1()
                .when(mono, |d| d.font_family("monospace").text_xs())
                .text_color(rgb(TEXT))
                .child(value.to_string()),
        )
}
