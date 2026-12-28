use crate::icons::*;
use crate::palette::*;
use crate::theme::*;
use crate::{Item, Page, RamboApp, ReviewTab, SendMode};
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, FontWeight, InteractiveElement, MouseButton, Render, SharedString, Window, div,
    px, rgb,
};
use rambo_host::permissions::Decision;

impl RamboApp {
    fn render_transcript_item(&mut self, idx: usize, item: &Item, cx: &mut Context<Self>) -> Div {
        match item {
            Item::User(t) => div()
                .flex()
                .flex_col()
                .gap_1()
                .border_l_2()
                .border_color(rgb(ACCENT))
                .pl_3()
                .child(div().text_xs().text_color(rgb(MUTED)).child("You"))
                .child(lines(t, 200)),
            Item::Assistant { text, streaming } => div()
                .flex()
                .flex_col()
                .gap_1()
                .pl_3()
                .child(div().text_xs().text_color(rgb(MUTED)).child(if *streaming { "Rambo …" } else { "Rambo" }))
                .child(if *streaming {
                    // Plain while streaming (cheap, no reparse churn);
                    // completed answers render as Markdown (GFM via
                    // gpui-component TextView — spike-verified).
                    lines(text, 200)
                } else {
                    div().child(gpui_component::text::TextView::markdown(
                        SharedString::from(format!("md-{idx}")),
                        SharedString::from(text.clone()),
                    ))
                }),
            Item::Thinking { text, done } => {
                // Minimised by default; clicking opens the full trace in
                // the side pane's Thinking tab.
                let selected = self.thinking_selected == Some(idx);
                div().child(
                div()
                    .id(ElementId::from(SharedString::from(format!("thinking-{idx}"))))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if selected { PANEL2 } else { PANEL }))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.thinking_selected = Some(idx);
                        this.review_tab = ReviewTab::Thinking;
                        this.review_open = true;
                        cx.notify();
                    }))
                    .child(icon(ICON_BRAIN, if *done { MUTED } else { ACCENT }, 14.))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(if *done { "Thinking" } else { "Thinking…" }))
                    .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child(truncate(text.lines().next().unwrap_or(""), 60)))
                    .child(icon(ICON_CHEVRON_RIGHT, MUTED, 14.)),
                )
            }
            Item::Tool { id, name, args, output, running, error } => {
                let (icon_data, icon_color) = if *running {
                    (ICON_LOADER, YELLOW)
                } else if *error {
                    (ICON_X, RED)
                } else {
                    (ICON_CHECK, GREEN)
                };
                let expanded = self.expanded_tools.contains(id);
                let summary = output
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| truncate(l.trim(), 90))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| truncate(args.trim(), 90));
                let toggle_id = id.clone();
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .pl_3()
                    .child(
                        div()
                            .id(ElementId::from(SharedString::from(format!("tool-{id}"))))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(icon(icon_data, icon_color, 14.))
                            .child(SharedString::from(name.clone()))
                            .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child(summary))
                            .child(icon(if expanded { ICON_CHEVRON_DOWN } else { ICON_CHEVRON_RIGHT }, MUTED, 14.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.expanded_tools.contains(&toggle_id) {
                                    this.expanded_tools.remove(&toggle_id);
                                } else {
                                    this.expanded_tools.insert(toggle_id.clone());
                                }
                                cx.notify();
                            })),
                    );
                if expanded {
                    card = card
                        .child(div().text_color(rgb(MUTED)).child(truncate(args, 300)))
                        .child(
                            div().p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                                .child(lines(output, 25)),
                        );
                }
                card
            }
            Item::Info(t) => div()
                .border_l_2()
                .border_color(rgb(YELLOW))
                .pl_3()
                .text_color(rgb(MUTED))
                .child(t.clone()),
        }
    }

    fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut out = Vec::new();
        if let Some(p) = self.pending_permissions.front() {
            let title = format!("Permission: {}  {}", p.tool, truncate(&p.args.to_string(), 220));
            out.push(
                div().flex().flex_col().gap_2().p_3().rounded_md().bg(rgb(0x2a2418))
                    .border_1().border_color(rgb(YELLOW))
                    .child(label("PERMISSION REQUIRED", YELLOW))
                    .child(title)
                    .child(
                        div().flex().flex_row().gap_2()
                            .child(btn("perm-allow", "Allow once", GREEN).on_click(cx.listener(|this, _, _, cx| {
                                this.answer_permission(Decision::Allow, cx)
                            })))
                            .child(btn("perm-always", "Allow always", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                                this.answer_permission_always(cx)
                            })))
                            .child(btn("perm-deny", "Deny", RED).on_click(cx.listener(|this, _, _, cx| {
                                this.answer_permission(Decision::Deny, cx)
                            }))),
                    ),
            );
        }
        if let Some(q) = self.question_queue.front() {
            let question = q.question.clone();
            let options = q.options.clone();
            let mut card = div()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(rgb(0x16202a))
                .border_1()
                .border_color(rgb(ACCENT))
                .child(label("QUESTION", ACCENT))
                .child(question);
            if !options.is_empty() {
                let mut opts = div().flex().flex_row().flex_wrap().gap_2();
                for opt in options {
                    let answer = opt.clone();
                    opts = opts.child(btn(
                        ElementId::from(SharedString::from(format!("q-opt-{opt}"))),
                        opt,
                        PANEL2,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.answer_question(Some(answer.clone()), cx);
                    })));
                }
                card = card.child(opts);
            }
            card = card
                .child(
                    div().flex().flex_row().gap_2().items_center()
                        .child(
                            div().id("question-input")
                                .track_focus(&self.question_focus)
                                .on_key_down(cx.listener(Self::on_question_key))
                                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                    window.focus(&this.question_focus, cx);
                                }))
                                .flex_1().px_2().py_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                                .child(if self.question_input.is_empty() {
                                    div().text_color(rgb(MUTED)).child("Type an answer, then Enter…")
                                } else {
                                    div().child(cursor_text(&self.question_input, self.question_cursor))
                                }),
                        )
                        .child(btn("q-answer", "Answer", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                            let text = this.question_input.trim().to_string();
                            if text.is_empty() {
                                this.answer_question(None, cx);
                            } else {
                                this.answer_question(Some(text), cx);
                            }
                        })))
                        .child(btn("q-dismiss", "Dismiss", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                            this.answer_question(None, cx);
                        }))),
                );
            out.push(card);
        }
        if let Some(p) = self.install_queue.front() {
            let tool = p.request.tool.clone();
            let cmd = p.request.command.clone();
            out.push(
                div().flex().flex_col().gap_2().p_3().rounded_md().bg(rgb(0x16242a))
                    .border_1().border_color(rgb(ACCENT))
                    .child(label("TOOL INSTALL NEEDED", ACCENT))
                    .child(format!("Rambo paused: run this one-liner for {tool}, then click Done, rescan:"))
                    .child(div().p_1().rounded_md().bg(rgb(DARK)).text_color(rgb(GREEN)).child(cmd))
                    .child(
                        div().flex().flex_row().gap_2()
                            .child(btn("inst-copy", "Copy", ACCENT).on_click(cx.listener(|this, _, _, cx| this.copy_install(cx))))
                            .child(btn("inst-done", "Done, rescan", GREEN).on_click(cx.listener(|this, _, _, cx| this.finish_install(true, cx))))
                            .child(btn("inst-cancel", "Cancel", YELLOW).on_click(cx.listener(|this, _, _, cx| this.finish_install(false, cx)))),
                    ),
            );
        }
        out
    }

    fn render_chat(&mut self, cx: &mut Context<Self>) -> Div {
        let items: Vec<Item> = self.transcript.clone();
        let mut tlist = div().flex().flex_col().gap_3().p_3().w(px(780.));
        if items.is_empty() {
            let model = self.host.settings.model.clone();
            tlist = tlist.child(
                div().flex().flex_col().items_center().gap_2().mt_10().w_full()
                    .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("Rambo"))
                    .child(div().text_color(rgb(MUTED)).child(format!("{} · {}", self.project.display(), model)))
                    .child(div().text_color(rgb(MUTED)).text_xs().child("code + system agent — sessions live under this project"))
                    .child(div().text_color(rgb(MUTED)).text_xs().child("Bundled: rg fd jq yq curl aria2c ffmpeg sqlite3 zstd bat pandoc python3")),
            );
        }
        let visible_from = items.len().saturating_sub(150);
        for (idx, item) in items.iter().enumerate().skip(visible_from) {
            tlist = tlist.child(self.render_transcript_item(idx, item, cx));
        }
        let session_name = self
            .session
            .path
            .as_ref()
            .map(|p| {
                let stem = p.file_stem().unwrap_or_default().to_string_lossy();
                // "20261228-030738_ddc8dc5b" -> "session ddc8dc5b"
                let short = stem.rsplit('_').next().unwrap_or(&stem).to_string();
                format!("session {short}")
            })
            .unwrap_or_else(|| "scratch session".into());
        let header = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .child(
                pill("project-chip", format!("{} ▾", truncate(&self.project.display().to_string(), 38)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_sessions = !this.show_sessions;
                        cx.notify();
                    })),
            )
            .child(div().text_color(rgb(MUTED)).text_xs().child(session_name))
            .child(
                btn("new-session-top", "+ New", PANEL2)
                    .on_click(cx.listener(|this, _, _, cx| this.new_session(cx))),
            )
            .child(
                btn("delete-session-top", "Delete", PANEL2)
                    .on_click(cx.listener(|this, _, _, cx| this.delete_current_session(cx))),
            )
            .child(div().flex_1())
            .child(
                btn("toggle-review", if self.review_open { "Hide review" } else { "Review" }, PANEL2)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review_open = !this.review_open;
                        cx.notify();
                    })),
            );
        let mut col = div().flex().flex_col().flex_1().h_full().gap_2().p_3();
        col = col.child(header);
        if !self.trust_banner_dismissed && !self.host.trust.is_trusted(&self.project) {
            col = col.child(
                div().flex().flex_row().gap_2().items_center().p_2().rounded_md()
                    .bg(rgb(0x1a2230)).border_1().border_color(rgb(ACCENT))
                    .child(div().flex_1().text_xs().child(
                        "Project not trusted yet — trust it to load .rambo/plugins, .rambo/mcp.json and project skills (.agents/skills).",
                    ))
                    .child(btn("trust-project", "Trust project", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                        this.trust_project(cx);
                    })))
                    .child(btn("trust-dismiss", "Later", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                        this.trust_banner_dismissed = true;
                        cx.notify();
                    }))),
            );
        }
        if self.show_sessions {
            col = col.child(self.render_session_picker(cx));
        }
        for o in self.render_overlays(cx) {
            col = col.child(o);
        }
        let mut pills = div()
            .flex()
            .flex_row()
            .gap_1()
            .items_center()
            .mt_1()
            .child(
                pill("pill-model", format!("{} ▾", self.host.settings.model))
                    .on_click(cx.listener(|this, _, window, cx| this.open_model_picker(window, cx))),
            )
            .child(
                pill(
                    "pill-send-mode",
                    format!(
                        "Mode: {} ▾",
                        match self.send_mode {
                            SendMode::Steer => "Steer",
                            SendMode::Queue => "Queue",
                        }
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.send_mode = match this.send_mode {
                        SendMode::Steer => SendMode::Queue,
                        SendMode::Queue => SendMode::Steer,
                    };
                    cx.notify();
                })),
            )
            .child(pill(
                "pill-tokens",
                format!(
                    "ctx {} · Σ{} in / {} out",
                    self.last_input_tokens, self.usage_total.input_tokens, self.usage_total.output_tokens
                ),
            ));
        if self.running {
            pills = pills.child(
                btn("stop-run", "Stop", PANEL2).on_click(cx.listener(|this, _, _, cx| this.stop_run(cx))),
            );
        }
        let pills = pills
            .child(div().flex_1())
            .child(div().text_color(rgb(MUTED)).text_xs().child(self.status.clone()));
        col.child(
            // flex_col (not row): the list must size to its content height
            // so overflow_y_scroll has something to scroll. A row wrapper
            // stretched it to the viewport height and scrolling died.
            div()
                .id("scroll-chat")
                .track_scroll(&self.chat_scroll)
                .flex()
                .flex_col()
                .items_center()
                .flex_1()
                .overflow_y_scroll()
                .child(tlist),
        )
        .child(
            div().flex().flex_col().items_center().gap_1()
                .child(
                    div().w(px(780.)).flex().flex_col().gap_1()
                        .child(div().text_color(rgb(MUTED)).text_xs().child(if self.running {
                            match self.send_mode {
                                SendMode::Steer => "Working… (Enter to steer · Shift+Enter newline)",
                                SendMode::Queue => "Working… (Enter to queue follow-up · Shift+Enter newline)",
                            }
                        } else {
                            "Enter to send · Shift+Enter newline"
                        }))
                        .child(gpui_component::input::Textarea::new(&self.chat_state))
                        .child(pills),
                ),
        )
    }
    /// Variant C shell: slim icon rail switching whole pages.
    fn render_rail(&mut self, cx: &mut Context<Self>) -> Div {
        let dirty = !self.changes_text.is_empty()
            && !self.changes_text.contains("(clean")
            && !self.changes_text.starts_with("Not a git");
        let items: [(Page, &'static str, &'static [u8], &'static str); 7] = [
            (Page::Chat, "nav-chat", ICON_CHAT, "Chat"),
            (Page::Files, "nav-files", ICON_FOLDER, "Files"),
            (Page::Terminal, "nav-terminal", ICON_TERMINAL, "Term"),
            (Page::Changes, "nav-changes", ICON_DIFF, "Diff"),
            (Page::System, "nav-system", ICON_ACTIVITY, "System"),
            (Page::Tools, "nav-tools", ICON_WRENCH, "Tools"),
            (Page::Settings, "nav-settings", ICON_SETTINGS, "Gear"),
        ];
        let mut rail = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w(px(56.))
            .h_full()
            .py_2()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .text_color(rgb(ACCENT))
                    .font_weight(FontWeight::BOLD)
                    .text_xs()
                    .mb_2()
                    .child("RM"),
            );
        for (page, id, data, label) in items {
            if page == Page::Settings {
                rail = rail.child(div().flex_1());
            }
            let badge = page == Page::Changes && dirty;
            rail = rail.child(
                rail_btn(id, data, label, self.page == page, badge)
                    .on_click(cx.listener(move |this, _, window, cx| this.goto_page(page, window, cx))),
            );
        }
        rail
    }

    /// Chat page: transcript/composer left, Review split pane right.
    fn render_chat_page(&mut self, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().flex_row().flex_1().h_full().child(self.render_chat(cx));
        if self.review_open {
            row = row.child(self.render_review_pane(cx));
        }
        row
    }

    /// Files page: tree list left, editor right (one page, no tab jump).
    fn render_files_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_row()
            .flex_1()
            .h_full()
            .child(self.render_files(window, cx))
            .child(self.render_editor(window, cx))
    }
}
impl Render for RamboApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        manager(self, window, cx)
    }
}

fn manager(this: &mut RamboApp, window: &mut Window, cx: &mut Context<RamboApp>) -> Div {
    let rail = this.render_rail(cx);
    let content = match this.page {
        Page::Chat => this.render_chat_page(cx),
        Page::Files => this.render_files_page(window, cx),
        Page::Terminal => this.render_terminal(window, cx),
        Page::Changes => this.render_changes(cx),
        Page::System => this.render_system(),
        Page::Tools => this.render_tools(cx),
        Page::Settings => this.render_settings(window, cx),
    };
    let mut outer = div()
        .relative()
        .flex()
        .flex_row()
        .size_full()
        .bg(rgb(BG))
        .text_color(rgb(TEXT))
        .text_sm()
        .child(rail)
        .child(content)
        .on_action(cx.listener(|this, _: &SwitchChat, window, cx| this.goto_page(Page::Chat, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchFiles, window, cx| this.goto_page(Page::Files, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchTerminal, window, cx| this.goto_page(Page::Terminal, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchChanges, window, cx| this.goto_page(Page::Changes, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchSystem, window, cx| this.goto_page(Page::System, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchTools, window, cx| this.goto_page(Page::Tools, window, cx)))
        .on_action(cx.listener(|this, _: &SwitchSettings, window, cx| this.goto_page(Page::Settings, window, cx)))
        .on_action(cx.listener(|this, _: &OpenPalette, window, cx| this.open_palette(false, window, cx)))
        .on_action(cx.listener(|this, _: &OpenFilesPalette, window, cx| this.open_palette(true, window, cx)))
        .on_action(cx.listener(|this, _: &CloseOverlay, window, cx| this.close_overlay(window, cx)));
    if this.show_palette {
        outer = outer.child(
            div()
                .absolute()
                .top(px(64.))
                .left(px(0.))
                .right(px(0.))
                .flex()
                .flex_row()
                .justify_center()
                .child(this.render_palette(cx)),
        );
    }
    if this.show_models {
        outer = outer.child(
            div()
                .absolute()
                .top(px(64.))
                .left(px(0.))
                .right(px(0.))
                .flex()
                .flex_row()
                .justify_center()
                .child(this.render_model_picker(cx)),
        );
    }
    outer
}
