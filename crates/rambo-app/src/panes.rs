//! Variant C panes: the Chat page's right-hand Review/Terminal split
//! pane, the sessions-by-project picker, and the Settings page
//! (extracted from the old always-on sidebar).

use crate::project::changed_files;
use crate::theme::*;
use crate::{Item, Page, RamboApp, ReviewTab};
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, InteractiveElement, MouseButton, SharedString, Window, div, px, rgb};
use rambo_host::default_project;
use rambo_session::list_projects;
use std::path::Path;
use std::process::Command;

/// Unified-diff lines for one changed file vs HEAD (includes staged +
/// unstaged; empty for untracked files, which git diff does not show).
pub(crate) fn file_diff_lines(project: &Path, rel: &str) -> Vec<String> {
    let Ok(o) = Command::new("git")
        .args(["-C", &project.to_string_lossy(), "diff", "HEAD", "--", rel])
        .output()
    else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(|l| l.chars().take(180).collect())
        .collect()
}

impl RamboApp {
    pub(crate) fn render_review_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let tab = self.review_tab;
        let header = div()
            .flex()
            .flex_row()
            .gap_1()
            .items_center()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                tab_btn("rev-tab-review", "Review", tab == ReviewTab::Review).on_click(cx.listener(|this, _, _, cx| {
                    this.review_tab = ReviewTab::Review;
                    cx.notify();
                })),
            )
            .child(
                tab_btn("rev-tab-terminal", "Terminal", tab == ReviewTab::Terminal).on_click(cx.listener(|this, _, _, cx| {
                    this.review_tab = ReviewTab::Terminal;
                    cx.notify();
                })),
            )
            .child(
                tab_btn("rev-tab-thinking", "Thinking", tab == ReviewTab::Thinking).on_click(cx.listener(|this, _, _, cx| {
                    this.review_tab = ReviewTab::Thinking;
                    cx.notify();
                })),
            )
            .child(div().flex_1())
            .child(
                btn("rev-hide", "Hide", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                    this.review_open = false;
                    cx.notify();
                })),
            );
        let body = match tab {
            ReviewTab::Terminal => self.render_review_terminal(cx),
            ReviewTab::Thinking => self.render_thinking_pane(cx),
            ReviewTab::Review => self.render_review_files(cx),
        };
        div()
            .flex()
            .flex_col()
            .w(px(380.))
            .h_full()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(header)
            .child(body)
    }

    fn render_review_files(&mut self, cx: &mut Context<Self>) -> Div {
        let files = changed_files(&self.project);
        let diff_files = files.clone();
        let mut col = div().flex().flex_col().gap_2().p_3().flex_1().h_full();
        col = col.child(
            div().flex().flex_row().gap_2().items_center()
                .child(page_title("Changes"))
                .child(div().text_xs().text_color(rgb(MUTED)).child(format!("{} files · {} snapshots", files.len(), self.snapshot_count)))
                .child(div().flex_1())
                .child(btn("rev-accept-all", "Accept all", GREEN).on_click(cx.listener(|this, _, _, cx| {
                    let _ = this.snapshots.snapshot("accepted");
                    this.snapshot_count = this.snapshots.list().len();
                    this.status = "Checkpoint saved (accepted current changes)".into();
                    cx.notify();
                }))),
        );
        if files.is_empty() {
            col = col.child(
                div().text_color(rgb(MUTED)).child(
                    "No changes yet. Files the agent edits appear here with per-file Accept / Revert.",
                ),
            );
        }
        for rel in files {
            let rel_accept = rel.clone();
            let rel_revert = rel.clone();
            let row = div()
                .id(ElementId::from(SharedString::from(format!("rev-file-{rel}"))))
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .px_2()
                .py_1()
                .rounded_md()
                .bg(rgb(PANEL2))
                .child(div().flex_1().child(SharedString::from(rel.clone())))
                .child(
                    btn(ElementId::from(SharedString::from(format!("rev-accept-{rel}"))), "Accept", GREEN)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.snapshots.snapshot("accepted");
                            this.snapshot_count = this.snapshots.list().len();
                            this.status = format!("Accepted {rel_accept} (checkpoint saved)");
                            cx.notify();
                        })),
                )
                .child(
                    btn(ElementId::from(SharedString::from(format!("rev-revert-{rel}"))), "Revert", RED)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match this.snapshots.restore_file(Path::new(&rel_revert)) {
                                Ok(_) => {
                                    this.status = format!("Reverted {rel_revert}");
                                    if this.editor_path.as_ref() == Some(&this.project.join(&rel_revert)) {
                                        this.editor_content = std::fs::read_to_string(this.project.join(&rel_revert)).unwrap_or_default();
                                        this.editor_dirty = false;
                                    }
                                    this.refresh_files();
                                    this.refresh_changes();
                                }
                                Err(e) => this.status = format!("Revert failed: {e}"),
                            }
                            cx.notify();
                        })),
                );
            col = col.child(row);
        }
        col = col.child(
            div().flex().flex_row().child(
                btn("rev-undo-turn", format!("Undo last turn ({})", self.snapshot_count), RED)
                    .on_click(cx.listener(|this, _, _, cx| this.undo_last_snapshot(cx))),
            ),
        );
        // Real diff hunks vs HEAD, tinted +/- lines (Codex review style),
        // replacing the old --stat text dump.
        let mut diff_box = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_xs().text_color(rgb(MUTED)).child("DIFF vs HEAD"));
        if diff_files.is_empty() {
            diff_box = diff_box.child(div().text_xs().text_color(rgb(MUTED)).child("No changes."));
        }
        for rel in &diff_files {
            diff_box = diff_box.child(div().mt_2().child(SharedString::from(rel.clone())));
            let dlines = file_diff_lines(&self.project, rel);
            if dlines.is_empty() {
                diff_box = diff_box.child(
                    div().text_xs().text_color(rgb(MUTED)).child("(untracked or binary — no diff)"),
                );
            }
            for line in dlines.into_iter().take(80) {
                diff_box = diff_box.child(diff_line_div(&line));
            }
        }
        col.child(
            div().id("rev-scroll").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                .child(diff_box),
        )
    }

    fn render_review_terminal(&mut self, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_2().p_3().flex_1().h_full()
            .child(
                div().flex().flex_row().gap_2().items_center()
                    .child(page_title("Terminal"))
                    .child(div().flex_1())
                    .child(btn("rev-open-terminal", "Open page", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                        this.page = Page::Terminal;
                        cx.notify();
                    }))),
            )
            .child(
                div().id("rev-term-scroll").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                    .child(div().flex().flex_col().children(self.vt_rows.iter().map(vt_line))),
            )
            .child(div().text_color(rgb(MUTED)).child("Live output from the project shell. Full terminal with input is its own page (rail: Terminal)."))
    }

    /// Full reasoning trace for the thinking item clicked in the
    /// transcript (live-updates while it streams). Clicking a minimised
    /// Thinking row brings this tab forward in the side pane.
    fn render_thinking_pane(&mut self, _cx: &mut Context<Self>) -> Div {
        let selected = self
            .thinking_selected
            .and_then(|i| self.transcript.get(i))
            .and_then(|item| match item {
                Item::Thinking { text, done } => Some((text.clone(), *done)),
                _ => None,
            });
        let mut col = div().flex().flex_col().gap_2().p_3().flex_1().h_full();
        match selected {
            Some((text, done)) => {
                col = col
                    .child(
                        div().flex().flex_row().gap_2().items_center()
                            .child(page_title("Thinking"))
                            .child(div().text_xs().text_color(rgb(MUTED)).child(if done { "complete" } else { "streaming…" })),
                    )
                    .child(
                        div().id("rev-thinking-scroll").flex().flex_col().flex_1().overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                            .child(div().text_color(rgb(MUTED)).child(lines(&text, 600))),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child("Click another Thinking row in chat to switch traces."));
            }
            None => {
                col = col.child(
                    div().text_color(rgb(MUTED)).child(
                        "No thinking selected — click a Thinking row in the transcript to read its reasoning here.",
                    ),
                );
            }
        }
        col
    }

    /// Sessions grouped under their owning project. Opening one also
    /// switches project context when it belongs to another project.
    pub(crate) fn render_session_picker(&mut self, cx: &mut Context<Self>) -> Div {
        let projects = list_projects(&self.host.paths.root);
        let mut col = div().id("sess-picker-scroll").flex().flex_col().gap_1().max_h(px(300.)).overflow_y_scroll();
        col = col.child(
            div().flex().flex_row().gap_2().items_center()
                .child(label("SESSIONS BY PROJECT", ACCENT))
                .child(div().flex_1())
                .child(btn("sess-new", "New session", GREEN).on_click(cx.listener(|this, _, _, cx| {
                    this.new_session(cx);
                })))
                .child(btn("sess-close", "Close", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                    this.show_sessions = false;
                    cx.notify();
                }))),
        );
        if projects.is_empty() {
            col = col.child(div().text_color(rgb(MUTED)).child(format!(
                "No sessions yet — sending a message creates one under {}.",
                self.project.display()
            )));
        }
        let current = self.project.clone();
        let active_path = self.session.path.clone();
        for (proj, sessions) in projects {
            let badge = if proj == default_project() {
                " · default project"
            } else if proj == current {
                " · current"
            } else {
                ""
            };
            col = col.child(
                div().text_color(rgb(TEXT)).font_weight(gpui::FontWeight::BOLD).mt_2()
                    .child(format!("{}{}", proj.display(), badge)),
            );
            for s in sessions.into_iter().take(100) {
                let name = s
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let is_active = active_path.as_ref() == Some(&s);
                let spath = s.clone();
                let dpath = s.clone();
                col = col.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_1()
                        .items_center()
                        .child(
                            div()
                                .id(ElementId::from(SharedString::from(format!("sess-{name}"))))
                                .cursor_pointer()
                                .flex_1()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(if is_active { PANEL } else { PANEL2 }))
                                .hover(|s| s.bg(rgb(HOVER)))
                                .text_color(rgb(if is_active { ACCENT } else { TEXT }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_sessions = false;
                                    this.open_session(spath.clone(), cx);
                                }))
                                .child(format!("{}  {}", if is_active { "●" } else { "○" }, name)),
                        )
                        .child(
                            btn(ElementId::from(SharedString::from(format!("sess-del-{name}"))), "×", PANEL2)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.delete_session(dpath.clone(), cx);
                                })),
                        ),
                );
            }
        }
        div()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .rounded_md()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(col)
    }

    pub(crate) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project_focused = self.project_focus.is_focused(window);
        let model_focused = self.model_focus.is_focused(window);
        let base_focused = self.base_focus.is_focused(window);
        let key_focused = self.key_focus.is_focused(window);
        let stats = format!(
            "tools loaded: {}\nhost inventory: {}\nsnapshots: {}\ncontext (last request): {}\nbilled Σ in {} / Σ out {}\npermissions rules: {}\nstatus: {}",
            self.tools.len(),
            self.host.inventory.len(),
            self.snapshot_count,
            self.last_input_tokens,
            self.usage_total.input_tokens,
            self.usage_total.output_tokens,
            self.host.settings.permissions.len(),
            self.status
        );
        div().flex().flex_col().flex_1().h_full().child(
            div().id("settings-page-scroll").flex().flex_col().gap_2().p_3().flex_1().overflow_y_scroll()
            .child(page_title("Settings"))
            .child(div().text_color(rgb(MUTED)).child(format!(
                "Sessions live under their project ({}/sessions). Default project: {} — a session is never created without one.",
                "~/.rambo", default_project().display()
            )))
            .child(label("PROJECT", MUTED).mt_2())
            .child(
                div().id("project-input").track_focus(&self.project_focus)
                    .on_key_down(cx.listener(Self::on_project_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.project_focus, cx); }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if project_focused { ACCENT } else { BORDER })).w(px(520.))
                    .child(cursor_text(&self.project_input, self.project_cursor)),
            )
            .child(
                div().flex().flex_row().gap_1()
                    .child(btn("browse-project", "Open folder…", ACCENT).on_click(cx.listener(|this, _, _, cx| this.browse_project(cx))))
                    .child(btn("open-project", "Open typed path", PANEL2).on_click(cx.listener(|this, _, _, cx| this.open_project(cx)))),
            )
            .child(label("MODEL", MUTED).mt_2())
            .child(
                div().id("model-input").track_focus(&self.model_focus)
                    .on_key_down(cx.listener(Self::on_model_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.model_focus, cx); }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if model_focused { ACCENT } else { BORDER })).w(px(520.))
                    .child(cursor_text(&self.model_input, self.model_cursor)),
            )
            .child(label("BASE URL", MUTED))
            .child(
                div().id("base-input").track_focus(&self.base_focus)
                    .on_key_down(cx.listener(Self::on_base_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.base_focus, cx); }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if base_focused { ACCENT } else { BORDER })).w(px(520.))
                    .child(cursor_text(&self.base_input, self.base_cursor)),
            )
            .child(label("API KEY", MUTED))
            .child(
                div().id("key-input").track_focus(&self.key_focus)
                    .on_key_down(cx.listener(Self::on_key_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.key_focus, cx); }))
                    .px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(if key_focused { ACCENT } else { BORDER })).w(px(520.))
                    .child(cursor_text(if self.key_input.is_empty() { "" } else { "••••••••" }, self.key_cursor)),
            )
            .child(div().flex().flex_row().child(btn("save-settings", "Save settings", GREEN).on_click(cx.listener(|this, _, _, cx| this.save_settings(cx)))))
            .child(label("SYSTEM PROMPT", MUTED).mt_3())
            .child(
                div().flex().flex_row().child(
                    btn(
                        "view-prompt",
                        if self.show_prompt { "Hide assembled prompt" } else { "View assembled prompt" },
                        PANEL2,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_prompt = !this.show_prompt;
                        cx.notify();
                    })),
                ),
            )
            .child(if self.show_prompt {
                let prompt = self.host.system_prompt();
                let est = (prompt.len() + 3) / 4;
                div().flex().flex_col().gap_1()
                    .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                        "~{est} tokens (chars/4) · {} chars · layers: core → project (AGENTS.md) → skills → environment → repo map",
                        prompt.len()
                    )))
                    .child(
                        div().id("prompt-scroll").flex().flex_col().max_h(px(320.)).overflow_y_scroll().p_2().rounded_md().bg(rgb(DARK))
                            .child(div().font_family("monospace").text_xs().child(lines(&prompt, 500))),
                    )
            } else {
                div()
            })
            .child(label("STATISTICS", MUTED).mt_3())
            .child(div().id("settings-scroll").p_2().rounded_md().bg(rgb(DARK)).child(lines(&stats, 20)))
        )
    }
}
