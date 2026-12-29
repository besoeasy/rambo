//! Variant C panes: the Chat page's right-hand Review/Terminal split
//! pane, the sessions-by-project picker, and the Settings page
//! (extracted from the old always-on sidebar).

use crate::icons::*;
use crate::project::changed_files;
use crate::components::section_card;
use crate::theme::*;
use crate::{Item, Page, ProviderField, RamboApp, ReviewTab};
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, InteractiveElement, MouseButton, SharedString, Window, div, px, rgb};
use rambo_host::default_project;
use rambo_session::list_projects;
use std::path::Path;

impl RamboApp {
    pub(crate) fn render_review_pane(&mut self, cx: &mut Context<Self>) -> Div {
        let tab = self.review_tab;
        let header = div()
            .flex()
            .flex_row()
            .gap_2()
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
            .w(px(360.))
            .h_full()
            .bg(rgb(PANEL))
            .border_l_1()
            .border_color(rgb(BORDER))
            .child(header)
            .child(body)
    }

    fn render_review_files(&mut self, cx: &mut Context<Self>) -> Div {
        let files = changed_files(&self.project);
        let mut col = div().flex().flex_col().gap_3().p_3().flex_1().h_full();
        col = col.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Changes"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!("{} files · {} snapshots", files.len(), self.snapshot_count)),
                )
                .child(div().flex_1())
                .child(
                    btn("rev-accept-all", "Accept all", GREEN).on_click(cx.listener(|this, _, _, cx| {
                        let _ = this.snapshots.snapshot("accepted");
                        this.snapshot_count = this.snapshots.list().len();
                        this.status = "Checkpoint saved (accepted current changes)".into();
                        cx.notify();
                    })),
                ),
        );
        if files.is_empty() {
            col = col.child(
                div()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(PANEL2))
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("No changes yet. Files the agent edits appear here with per-file Accept / Revert."),
            );
        }
        for rel in &files {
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
                .border_1()
                .border_color(rgb(BORDER))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(TEXT))
                        .child(SharedString::from(rel.clone())),
                )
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
                btn(
                    "rev-undo-turn",
                    format!("Undo last turn ({})", self.snapshot_count),
                    if self.snapshot_count > 0 { RED } else { PANEL2 },
                )
                .on_click(cx.listener(|this, _, _, cx| this.undo_last_snapshot(cx))),
            ),
        );
        let mut diff_box = div().flex().flex_col().gap_2();
        if files.is_empty() {
            diff_box = diff_box.child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .py_8()
                    .child(div().text_xs().text_color(rgb(MUTED)).child("No changes vs HEAD"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child("Edits appear here as a compact diff.")),
            );
        } else {
            for rel in &files {
                diff_box = diff_box.child(crate::diff::render_diff_card(&self.project, rel, 80));
            }
        }
        let todos = load_project_todos(&self.project);
        let mut todo_box = div().flex().flex_col().gap_1().mt_2()
            .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child("Plan / Todos"));
        if todos.is_empty() {
            todo_box = todo_box.child(div().text_xs().text_color(rgb(MUTED)).child("No todos yet. Use /plan or todo_write."));
        } else {
            for (status, content) in todos.into_iter().take(12) {
                let (mark, color) = match status.as_str() {
                    "done" => ("✓", GREEN),
                    "in_progress" => ("•", YELLOW),
                    _ => ("○", MUTED),
                };
                todo_box = todo_box.child(
                    div().flex().flex_row().gap_2().items_start()
                        .child(div().text_xs().text_color(rgb(color)).child(mark))
                        .child(div().text_xs().text_color(rgb(TEXT)).child(content))
                );
            }
        }

        col.child(
            div()
                .id("rev-scroll")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .gap_3()
                .child(diff_box)
                .child(todo_box),
        )
    }

    fn render_review_terminal(&mut self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .flex_1()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Terminal"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child("project shell"))
                    .child(div().flex_1())
                    .child(
                        btn("rev-open-terminal", "Open page", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Terminal;
                            cx.notify();
                        })),
                    ),
            )
            .child(
                div()
                    .id("rev-term-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .overflow_y_scroll()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(crate::terminal::TERM_BG))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(div().flex().flex_col().children(self.vt_rows.iter().map(vt_line))),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("Live project shell output. Open the Terminal page to type commands."),
            )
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
        let mut col = div().flex().flex_col().gap_3().p_3().flex_1().h_full();
        match selected {
            Some((text, done)) => {
                col = col
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Thinking"))
                            .child(div().text_xs().text_color(rgb(MUTED)).child(if done { "complete" } else { "streaming…" })),
                    )
                    .child(
                        div()
                            .id("rev-thinking-scroll")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .overflow_y_scroll()
                            .p_3()
                            .rounded_md()
                            .bg(rgb(DARK))
                            .border_1()
                            .border_color(rgb(BORDER))
                            .text_color(rgb(MUTED))
                            .child(lines(&text, 600)),
                    )
                    .child(div().text_xs().text_color(rgb(MUTED)).child("Click another Thinking row in chat to switch traces."));
            }
            None => {
                col = col.child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2()
                        .py_10()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("No thinking selected")
                        .child("Click a Thinking row in the transcript to read its reasoning here."),
                );
            }
        }
        col
    }

    /// Persistent session sidebar on the Chat page (OpenChamber-style shell).
    pub(crate) fn render_chat_sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let mut projects = list_projects(&self.host.paths.root);
        let current = self.project.clone();
        let default = default_project();
        projects.sort_by_key(|(p, _)| {
            if *p == current {
                0
            } else if *p == default {
                1
            } else {
                2
            }
        });
        let active_path = self.session.path.clone();
        let mut list = div()
            .id("side-sessions")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .overflow_y_scroll()
            .px_2()
            .py_3();
        if projects.is_empty() {
            list = list.child(
                div()
                    .px_2()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("No sessions yet — send a message to start one."),
            );
        }
        for (proj, sessions) in projects {
            let is_current_project = proj == current;
            list = list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pt_2()
                    .pb_1()
                    .child(icon(ICON_FOLDER, MUTED, 12.))
                    .child(
                        div()
                            .flex_1()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(if is_current_project { TEXT } else { MUTED }))
                            .child(truncate(&proj.display().to_string(), 28)),
                    )
                    .when(is_current_project, |d| {
                        d.child(div().w(px(5.)).h(px(5.)).rounded_md().bg(rgb(ACCENT)))
                    }),
            );
            for s in sessions.into_iter().take(80) {
                let name = s.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let (fallback, when) = session_row_parts(&name);
                let label = self.session_titles.get(&s).cloned().unwrap_or(fallback);
                let is_active = active_path.as_ref() == Some(&s);
                let spath = s.clone();
                let dpath = s.clone();
                list = list.child(
                    div()
                        .id(ElementId::from(SharedString::from(format!("sess-side-{name}"))))
                        .cursor_pointer()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_2()
                        .rounded(px(9.))
                        .bg(rgb(if is_active { PANEL2 } else { PANEL }))
                        .border_1()
                        .border_color(rgb(if is_active { BORDER_HI } else { PANEL }))
                        .hover(|s| s.bg(rgb(PANEL2)).border_color(rgb(BORDER)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.show_sessions = false;
                            this.open_session(spath.clone(), cx);
                        }))
                        .child(
                            div()
                                .w(px(6.))
                                .h(px(6.))
                                .rounded_md()
                                .bg(rgb(if is_active { ACCENT } else { BORDER_HI })),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(1.))
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(if is_active { TEXT } else { 0xc4bfb4 }))
                                        .child(label),
                                )
                                .child(div().text_xs().text_color(rgb(MUTED)).child(when)),
                        )
                        .child(
                            btn(
                                ElementId::from(SharedString::from(format!("sess-side-del-{name}"))),
                                "×",
                                PANEL2,
                            )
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
            .w(px(244.))
            .h_full()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_4()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Workspace"))
                            .child(div().flex_1())
                            .child(
                                btn("side-open-folder", "Open", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_project(cx);
                                })),
                            )
                            .child(
                                btn("side-new-session", "+ New", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                                    this.new_session(cx);
                                })),
                            ),
                    )
                    .child(
                        div()
                            .font_family(MONO)
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(truncate(&self.project.display().to_string(), 30)),
                    ),
            )
            .child(list)
    }

    /// Sessions grouped under their owning project. Opening one also
    /// switches project context when it belongs to another project.
    pub(crate) fn render_session_picker(&mut self, cx: &mut Context<Self>) -> Div {
        let projects = list_projects(&self.host.paths.root);
        let mut col = div().id("sess-picker-scroll").flex().flex_col().gap_1().max_h(px(320.)).overflow_y_scroll();
        col = col.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Sessions"))
                .child(div().text_xs().text_color(rgb(MUTED)).child("grouped by project"))
                .child(div().flex_1())
                .child(
                    btn("sess-new", "New session", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                        this.new_session(cx);
                    })),
                )
                .child(
                    btn("sess-close", "Close", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                        this.show_sessions = false;
                        cx.notify();
                    })),
                ),
        );
        if projects.is_empty() {
            col = col.child(
                div().text_xs().text_color(rgb(MUTED)).child(format!(
                    "No sessions yet — sending a message creates one under {}.",
                    self.project.display()
                )),
            );
        }
        let current = self.project.clone();
        let active_path = self.session.path.clone();
        for (proj, sessions) in projects {
            let badge = if proj == default_project() {
                Some(("default", MUTED))
            } else if proj == current {
                Some(("current", ACCENT))
            } else {
                None
            };
            let mut head = div()
                .flex()
                .flex_row()
                .gap_2()
                .items_center()
                .mt_2()
                .px_1()
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(truncate(&proj.display().to_string(), 46)),
                );
            if let Some((label, color)) = badge {
                head = head.child(
                    div()
                        .px_1()
                        .rounded_md()
                        .border_1()
                        .border_color(rgb(BORDER))
                        .text_xs()
                        .text_color(rgb(color))
                        .child(label),
                );
            }
            col = col.child(head);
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
                        .gap_2()
                        .items_center()
                        .child(
                            div()
                                .id(ElementId::from(SharedString::from(format!("sess-{name}"))))
                                .cursor_pointer()
                                .flex_1()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(if is_active { PANEL2 } else { PANEL }))
                                .border_1()
                                .border_color(rgb(if is_active { BORDER_HI } else { BORDER }))
                                .hover(|s| s.bg(rgb(PANEL2)))
                                .text_color(rgb(if is_active { TEXT } else { MUTED }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.show_sessions = false;
                                    this.open_session(spath.clone(), cx);
                                }))
                                .child(div().w(px(8.)).text_color(rgb(if is_active { ACCENT } else { MUTED })).child(if is_active { "●" } else { "○" }))
                                .child(div().flex_1().font_family(MONO).text_xs().child(SharedString::from(truncate(&name, 44)))),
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
            .rounded(px(12.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .child(col)
    }

    fn render_provider_draft(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let Some(d) = self.provider_drafts.get(idx) else {
            return div();
        };
        let name_focused = d.name_focus.is_focused(window);
        let base_focused = d.base_focus.is_focused(window);
        let key_focused = d.api_key_focus.is_focused(window);
        let model_focused = d.model_focus.is_focused(window);
        let priority_focused = d.priority_focus.is_focused(window);
        let name = d.name.clone();
        let base_url = d.base_url.clone();
        let api_key = d.api_key.clone();
        let model = d.model.clone();
        let priority = d.priority.clone();
        let name_cursor = d.name_cursor;
        let base_cursor = d.base_cursor;
        let key_cursor = d.api_key_cursor;
        let model_cursor = d.model_cursor;
        let priority_cursor = d.priority_cursor;
        let enabled = d.enabled;

        let input_style = |id: String, focused: bool| {
            div()
                .id(ElementId::from(SharedString::from(id)))
                .w_full()
                .px_2()
                .py_1()
                .rounded(px(9.))
                .bg(rgb(DARK))
                .border_1()
                .border_color(rgb(if focused { ACCENT } else { BORDER }))
                .text_xs()
        };
        let shown = |text: &str, cursor: usize, focused: bool, placeholder: &'static str| -> Div {
            if text.is_empty() && !focused {
                div().text_color(rgb(MUTED)).child(placeholder)
            } else {
                div().child(cursor_text(text, cursor))
            }
        };

        let name_el = input_style(format!("prov-{idx}-name"), name_focused)
            .track_focus(&self.provider_drafts[idx].name_focus)
            .on_key_down(cx.listener(move |this, ev, window, cx| {
                this.on_provider_key(idx, ProviderField::Name, ev, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&this.provider_drafts[idx].name_focus, cx);
            }))
            .child(shown(&name, name_cursor, name_focused, "Optional name"));
        let priority_el = input_style(format!("prov-{idx}-priority"), priority_focused)
            .track_focus(&self.provider_drafts[idx].priority_focus)
            .on_key_down(cx.listener(move |this, ev, window, cx| {
                this.on_provider_key(idx, ProviderField::Priority, ev, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&this.provider_drafts[idx].priority_focus, cx);
            }))
            .child(shown(&priority, priority_cursor, priority_focused, "100"));
        let base_el = input_style(format!("prov-{idx}-base"), base_focused)
            .track_focus(&self.provider_drafts[idx].base_focus)
            .on_key_down(cx.listener(move |this, ev, window, cx| {
                this.on_provider_key(idx, ProviderField::BaseUrl, ev, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&this.provider_drafts[idx].base_focus, cx);
            }))
            .child(shown(&base_url, base_cursor, base_focused, "https://api.openai.com/v1"));
        let model_el = input_style(format!("prov-{idx}-model"), model_focused)
            .track_focus(&self.provider_drafts[idx].model_focus)
            .on_key_down(cx.listener(move |this, ev, window, cx| {
                this.on_provider_key(idx, ProviderField::Model, ev, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&this.provider_drafts[idx].model_focus, cx);
            }))
            .child(shown(&model, model_cursor, model_focused, "model id"));
        let key_el = input_style(format!("prov-{idx}-key"), key_focused)
            .track_focus(&self.provider_drafts[idx].api_key_focus)
            .on_key_down(cx.listener(move |this, ev, window, cx| {
                this.on_provider_key(idx, ProviderField::ApiKey, ev, window, cx)
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                window.focus(&this.provider_drafts[idx].api_key_focus, cx);
            }))
            .child(shown(&api_key, key_cursor, key_focused, "API key (optional)"));
        let enabled_toggle = div()
            .id(ElementId::from(SharedString::from(format!("prov-{idx}-enabled"))))
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded(px(9.))
            .text_xs()
            .bg(rgb(if enabled { PANEL2 } else { DARK }))
            .border_1()
            .border_color(rgb(if enabled { ACCENT } else { BORDER }))
            .text_color(rgb(if enabled { TEXT } else { MUTED }))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_provider_enabled(idx, cx)))
            .child(div().w(px(6.)).h(px(6.)).rounded_md().bg(rgb(if enabled { ACCENT } else { BORDER_HI })))
            .child(if enabled { "Enabled" } else { "Paused" });

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(12.))
            .bg(rgb(PANEL2))
            .border_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_end()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .child(settings_label("Name"))
                            .child(name_el),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w(px(76.))
                            .child(settings_label("Priority"))
                            .child(priority_el),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .w(px(86.))
                            .child(settings_label("State"))
                            .child(enabled_toggle),
                    )
                    .child(
                        btn(
                            ElementId::from(SharedString::from(format!("prov-{idx}-remove"))),
                            "Remove",
                            RED,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.remove_provider(idx, cx))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .child(settings_label("Base URL"))
                            .child(base_el),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .flex_1()
                            .child(settings_label("Model"))
                            .child(model_el),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(settings_label("API key"))
                    .child(key_el),
            )
    }

    pub(crate) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let project_focused = self.project_focus.is_focused(window);
        let field = |id: &'static str, focused: bool| {
            div()
                .id(id)
                .w_full()
                .px_3()
                .py_2()
                .rounded(px(9.))
                .bg(rgb(DARK))
                .border_1()
                .border_color(rgb(if focused { ACCENT } else { BORDER }))
                .text_sm()
        };
        let page_header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(page_title("Settings"))
            .child(div().flex_1())
            .child(div().text_xs().text_color(rgb(MUTED)).child(truncate(&self.status, 60)));

        let project_card = settings_card(
            "Project",
            &format!(
                "Sessions live under their project (~/.rambo/sessions). Default project: {}.",
                default_project().display()
            ),
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(settings_label("Project folder"))
                .child(
                    field("project-input", project_focused)
                        .track_focus(&self.project_focus)
                        .on_key_down(cx.listener(Self::on_project_key))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            window.focus(&this.project_focus, cx);
                        }))
                        .child(cursor_text(&self.project_input, self.project_cursor)),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(btn("browse-project", "Open folder…", ACCENT).on_click(cx.listener(|this, _, _, cx| this.browse_project(cx))))
                        .child(btn("open-project", "Open typed path", PANEL2).on_click(cx.listener(|this, _, _, cx| this.open_project(cx)))),
                ),
        );

        let mut provider_rows = div().flex().flex_col().gap_3();
        if self.provider_drafts.is_empty() {
            provider_rows = provider_rows.child(
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child("No providers configured. Add one to start a fallback chain."),
            );
        }
        for i in 0..self.provider_drafts.len() {
            provider_rows = provider_rows.child(self.render_provider_draft(i, window, cx));
        }
        let model_card = settings_card(
            "Providers",
            "OpenAI-compatible endpoints tried by priority (1–100, higher first). On any error Rambo automatically chains to the next model.",
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(provider_rows)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(
                            btn("add-provider", "+ Add provider", PANEL2)
                                .on_click(cx.listener(|this, _, _, cx| this.add_provider(cx))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child("Disabled rows are skipped · small changes apply on Save"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .items_center()
                        .child(btn("save-settings", "Save settings", ACCENT).on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))))
                        .child(div().text_xs().text_color(rgb(MUTED)).child("Changes apply to the next chat turn.")),
                ),
        );

        let prompt = if self.show_prompt { Some(self.host.system_prompt()) } else { None };
        let prompt_body = if let Some(prompt) = &prompt {
            let est = (prompt.len() + 3) / 4;
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().text_xs().text_color(rgb(MUTED)).child(format!(
                    "~{est} tokens (chars/4) · {} chars · layers: core → project (AGENTS.md) → skills → environment → repo map",
                    prompt.len()
                )))
                .child(
                    div()
                        .id("prompt-scroll")
                        .flex()
                        .flex_col()
                        .max_h(px(320.))
                        .overflow_y_scroll()
                        .p_3()
                        .rounded_md()
                        .bg(rgb(DARK))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .font_family(MONO)
                        .text_xs()
                        .child(lines(prompt, 500)),
                )
        } else {
            div()
        };
        let prompt_card = settings_card(
            "System prompt",
            "Inspect the assembled prompt sent with each turn.",
            div()
                .flex()
                .flex_col()
                .gap_3()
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
                .child(prompt_body),
        );

        let stats: Vec<(String, String)> = vec![
            ("Tools loaded".into(), self.tools.len().to_string()),
            ("Host inventory".into(), self.host.inventory.len().to_string()),
            ("Snapshots".into(), self.snapshot_count.to_string()),
            ("Context (last request)".into(), self.last_input_tokens.to_string()),
            ("Billed in".into(), self.usage_total.input_tokens.to_string()),
            ("Billed out".into(), self.usage_total.output_tokens.to_string()),
            ("Permission rules".into(), self.host.settings.permissions.len().to_string()),
            ("Status".into(), self.status.clone()),
        ];
        let mut tiles = div().flex().flex_col().gap_2();
        for chunk in stats.chunks(4) {
            let mut row = div().flex().flex_row().gap_2();
            for (label, value) in chunk {
                row = row.child(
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
                        .child(div().text_xs().text_color(rgb(MUTED)).child(label.clone()))
                        .child(div().font_family(MONO).text_color(rgb(TEXT)).child(truncate(value, 24))),
                );
            }
            tiles = tiles.child(row);
        }
        let stats_card = settings_card("Statistics", "Session and workspace counters for this run.", tiles);

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .child(page_header)
            .child(
                div()
                    .id("settings-page-scroll")
                    .flex()
                    .flex_col()
                    .items_center()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_4()
                    .py_5()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(760.))
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(project_card)
                            .child(model_card)
                            .child(prompt_card)
                            .child(stats_card),
                    ),
            )
    }
}

fn session_row_parts(file: &str) -> (String, String) {
    let stem = file.strip_suffix(".jsonl").unwrap_or(file);
    let (ts, id) = stem.rsplit_once('_').unwrap_or((stem, stem));
    let short = format!("session {}", id.chars().take(8).collect::<String>());
    let when = if ts.len() >= 15 {
        format!("{}-{} · {}:{}", &ts[4..6], &ts[6..8], &ts[9..11], &ts[11..13])
    } else {
        ts.to_string()
    };
    (short, when)
}


fn load_project_todos(project: &Path) -> Vec<(String, String)> {
    let path = project.join(".rambo").join("todos.json");
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new(); };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { return Vec::new(); };
    let Some(arr) = v.as_array() else { return Vec::new(); };
    arr.iter().filter_map(|item| {
        let content = item.get("content").and_then(|v| v.as_str())?.to_string();
        let status = item.get("status").and_then(|v| v.as_str()).unwrap_or("pending").to_string();
        Some((status, content))
    }).collect()
}
fn settings_label(text: &'static str) -> Div {
    div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child(text)
}

fn settings_card(title: &str, description: &str, body: Div) -> Div {
    section_card(title.to_string(), description.to_string(), body)
}
