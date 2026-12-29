use crate::icons::*;
use crate::palette::*;
use crate::theme::*;
use crate::{Item, Page, RamboApp, ReviewTab, SendMode};
use gpui::prelude::*;
use std::sync::atomic::Ordering;
use std::time::Duration;
use gpui::AnimationExt;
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
                .px_3()
                .py_2()
                .rounded(px(12.))
                .bg(rgb(USER_BG))
                .border_1()
                .border_color(rgb(USER_BORDER))
                .child(div().text_xs().text_color(rgb(MUTED)).child("You"))
                .child(div().text_color(rgb(TEXT)).child(lines(t, 200))),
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
                    div().text_color(rgb(TEXT)).child(lines(text, 200))
                } else {
                    div().w_full().child(
                        gpui_component::text::TextView::markdown(
                            SharedString::from(format!("md-{idx}")),
                            SharedString::from(text.clone()),
                        )
                        .style(chat_markdown_style()),
                    )
                }),
            Item::Thinking { text, done } => {
                // Minimised by default; clicking opens the full trace in
                // the side pane's Thinking tab.
                let selected = self.thinking_selected == Some(idx);
                div().pl_3().child(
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
                    .when(selected, |d| d.bg(rgb(PANEL2)))
                    .when(!selected, |d| d.hover(|s| s.bg(rgb(PANEL))))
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
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .hover(|s| s.bg(rgb(PANEL)))
                            .child(icon(icon_data, icon_color, 14.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(SharedString::from(name.clone())))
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
                        .child(div().px_2().font_family(MONO).text_xs().text_color(rgb(MUTED)).child(truncate(args, 300)))
                        .child(
                            div().p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                                .font_family(MONO).text_xs()
                                .child(lines(output, 25)),
                        );
                }
                card
            }
            Item::Info(t) => div()
                .pl_3()
                .child(
                    div()
                        .border_l_2()
                        .border_color(rgb(YELLOW))
                        .pl_3()
                        .text_color(rgb(MUTED))
                        .child(t.clone()),
                ),
        }
    }

    fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut out = Vec::new();
        let tag = |text: &'static str, color: u32| {
            div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(text)
        };
        if let Some(p) = self.pending_permissions.front() {
            let title = format!("{}  {}", p.tool, truncate(&p.args.to_string(), 220));
            out.push(
                div().flex().flex_col().gap_2().p_3().rounded(px(12.)).bg(rgb(PANEL))
                    .border_1().border_color(rgb(BORDER)).border_l_2().border_color(rgb(YELLOW))
                    .child(tag("Permission required", YELLOW))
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
                .rounded(px(12.))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(BORDER))
                .border_l_2()
                .border_color(rgb(ACCENT))
                .child(tag("Question", ACCENT))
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
                div().flex().flex_col().gap_2().p_3().rounded(px(12.)).bg(rgb(PANEL))
                    .border_1().border_color(rgb(BORDER)).border_l_2().border_color(rgb(ACCENT))
                    .child(tag("Tool install needed", ACCENT))
                    .child(format!("Rambo paused: run this one-liner for {tool}, then click Done, rescan:"))
                    .child(div().p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                        .font_family(MONO).text_xs().text_color(rgb(GREEN)).child(cmd))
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
        // Keep the transcript pinned to the newest item when already at the
        // bottom (layout grows after markdown renders / streaming deltas).
        if self.chat_at_bottom() {
            self.chat_scroll.scroll_to_bottom();
        }
        let items: Vec<Item> = self.transcript.clone();
        let mut tlist = div().flex().flex_col().gap_4().px_6().py_6().w_full().max_w(px(780.));
        if items.is_empty() {
            let model = self.host.settings.model.clone();
            tlist = tlist.child(
                div().flex().flex_col().items_center().gap_2().mt_12().w_full()
                    .child(
                        div().w(px(42.)).h(px(42.)).rounded_lg().bg(rgb(PANEL)).border_1().border_color(rgb(BORDER))
                            .flex().items_center().justify_center()
                            .child(div().text_base().font_weight(FontWeight::BOLD).text_color(rgb(ACCENT)).child("R")),
                    )
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("What should we work on?"))
                    .child(div().text_color(rgb(MUTED)).child(format!("{} · {}", self.project.display(), model)))
                    .child(
                        div().text_color(rgb(MUTED)).text_xs().text_center()
                            .child("Ask for a code change, a system check, or a script. Everything stays under this project, with snapshots and undo."),
                    ),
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
                self.session_titles
                    .get(p)
                    .cloned()
                    .unwrap_or_else(|| {
                        let stem = p.file_stem().unwrap_or_default().to_string_lossy();
                        let short = stem.rsplit('_').next().unwrap_or(&stem).to_string();
                        format!("session {short}")
                    })
            })
            .unwrap_or_else(|| "New session".into());
        let header = div()
            .flex()
            .flex_row()
            .gap_2()
            .items_center()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .id("project-chip")
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .hover(|s| s.bg(rgb(PANEL2)).border_color(rgb(BORDER_HI)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.show_sessions = !this.show_sessions;
                        cx.notify();
                    }))
                    .child(icon(ICON_FOLDER, MUTED, 14.))
                    .child(truncate(&self.project.display().to_string(), 38))
                    .child(icon(ICON_CHEVRON_DOWN, MUTED, 12.)),
            )
            .child(
                div().flex().flex_col().gap(px(1.))
                    .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(rgb(TEXT)).child(truncate(&session_name, 48)))
                    .child(div().text_xs().text_color(rgb(MUTED)).child("Current session"))
            )
            .child(div().flex_1())
            .child(
                btn("toggle-review", if self.review_open { "Hide review" } else { "Review" }, PANEL2)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review_open = !this.review_open;
                        cx.notify();
                    })),
            );
        let mut col = div().flex().flex_col().flex_1().min_w_0().h_full();
        col = col.child(header);
        if !self.trust_banner_dismissed && !self.host.trust.is_trusted(&self.project) {
            col = col.child(
                div().px_4().pt_3().child(
                    div().flex().flex_col().gap_2().px_3().py_2().rounded(px(12.))
                        .bg(rgb(PANEL)).border_1().border_color(rgb(BORDER))
                        .child(div().text_xs().text_color(rgb(MUTED)).child(
                            "Project not trusted yet — trust it to load .rambo/plugins, .rambo/mcp.json and project skills (.agents/skills).",
                        ))
                        .child(
                            div().flex().flex_row().gap_2().justify_end()
                                .child(btn("trust-dismiss", "Later", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                                    this.trust_banner_dismissed = true;
                                    cx.notify();
                                })))
                                .child(btn("trust-project", "Trust project", ACCENT).on_click(cx.listener(|this, _, _, cx| {
                                    this.trust_project(cx);
                                }))),
                        ),
                ),
            );
        }
        if self.show_sessions {
            col = col.child(div().px_4().pt_3().child(self.render_session_picker(cx)));
        }
        for o in self.render_overlays(cx) {
            col = col.child(div().px_4().pt_3().child(o));
        }
        let autoon = self.auto_approve.load(Ordering::Relaxed);
        let auto_toggle = div()
            .id("pill-auto-approve")
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .rounded_md()
            .text_xs()
            .text_color(rgb(if autoon { TEXT } else { MUTED }))
            .bg(rgb(PANEL2))
            .border_1()
            .border_color(rgb(if autoon { ACCENT } else { BORDER }))
            .hover(|s| s.text_color(rgb(TEXT)).bg(rgb(HOVER)).border_color(rgb(BORDER_HI)))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_auto_approve(cx)))
            .child(div().w(px(6.)).h(px(6.)).rounded_md().bg(rgb(if autoon { ACCENT } else { BORDER_HI })))
            .child(format!("Auto-approve {}", if autoon { "on" } else { "off" }));
        let running = self.running;
        let send_btn = div()
            .id("send-run")
            .cursor_pointer()
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(9.))
            .bg(rgb(if running { PANEL2 } else { ACCENT }))
            .border_1()
            .border_color(rgb(if running { BORDER } else { ACCENT }))
            .hover(move |s| s.bg(rgb(if running { HOVER } else { ACCENT_HI })))
            .on_click(cx.listener(|this, _, _, cx| {
                if this.running {
                    this.stop_run(cx);
                } else {
                    this.send_prompt(cx);
                }
            }))
            .child(if running {
                div().w(px(8.)).h(px(8.)).rounded(px(2.)).bg(rgb(TEXT)).into_any_element()
            } else {
                div().text_color(rgb(DARK)).font_weight(FontWeight::BOLD).child("↑").into_any_element()
            });
        let toolbar = div()
            .flex()
            .flex_row()
            .gap_1()
            .items_center()
            .child({
                let key = format!("{}|{}", self.host.settings.resolve_base_url(), self.host.settings.model);
                let speed_note = self.provider_speed.get(&key).map(|(tps, _)| format!(" · {:.0}t/s {}", tps, self.speed_rating_for(*tps))).unwrap_or_default();
                pill("pill-model", format!("{}{} ▾", self.host.settings.model, speed_note))
                    .on_click(cx.listener(|this, _, window, cx| this.open_model_picker(window, cx)))
            })
            .child(
                pill(
                    "pill-send-mode",
                    format!(
                        "Send: {} ▾",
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
            .child(
                pill(
                    "pill-work-mode",
                    format!("Mode: {} ▾", self.work_mode.label()),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.work_mode = this.work_mode.next();
                    this.status = format!("Mode: {}", this.work_mode.label());
                    cx.notify();
                })),
            )
            .child(auto_toggle)
            .child(div().flex_1())
            .child(send_btn);
        let status = truncate(&self.status, 52);
        let speed = if self.last_tok_per_sec > 0.0 {
            let rating = if self.last_tok_per_sec >= 60.0 { "fast" } else if self.last_tok_per_sec >= 25.0 { "good" } else if self.last_tok_per_sec >= 10.0 { "ok" } else { "slow" };
            format!("{:.1} tok/s · {rating}", self.last_tok_per_sec)
        } else {
            String::new()
        };
        let tokens = format!(
            "ctx {} · Σ{} in / {} out",
            self.last_input_tokens, self.usage_total.input_tokens, self.usage_total.output_tokens
        );
        let chat_value = self.chat_state.read(cx).value().to_string();
        let slash_query = crate::commands::active_slash_query(&chat_value);
        let mention_query = if slash_query.is_none() { crate::commands::active_mention_query(&chat_value) } else { None };
        let mut suggest = div().flex().flex_col().gap_1();
        let mut has_suggest = false;
        if let Some(q) = slash_query.clone() {
            let items = crate::commands::slash_items(&self.host, &q);
            if !items.is_empty() {
                has_suggest = true;
                suggest = suggest.child(div().text_xs().text_color(rgb(MUTED)).px_2().py_1().child("Slash commands"));
                for item in items {
                    let name = item.name.clone();
                    let label = format!("/{}", item.name);
                    let desc = item.desc.clone();
                    suggest = suggest.child(
                        div()
                            .id(ElementId::from(SharedString::from(format!("slash-{}", item.name))))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap_2()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .hover(|s| s.bg(rgb(HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let value = format!("/{name} ");
                                this.chat_state.update(cx, |state, cx| state.set_value(value, window, cx));
                                use gpui::Focusable as _;
                                let h = this.chat_state.read(cx).focus_handle(cx).clone();
                                window.focus(&h, cx);
                                cx.notify();
                            }))
                            .child(div().font_family(MONO).text_xs().text_color(rgb(ACCENT)).child(label))
                            .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child(desc)),
                    );
                }
            }
        } else if let Some(q) = mention_query.clone() {
            let items = crate::commands::mention_items(&self.files, &q);
            if !items.is_empty() {
                has_suggest = true;
                suggest = suggest.child(div().text_xs().text_color(rgb(MUTED)).px_2().py_1().child("Attach file (@)"));
                for path in items {
                    let p = path.clone();
                    suggest = suggest.child(
                        div()
                            .id(ElementId::from(SharedString::from(format!("mention-{path}"))))
                            .cursor_pointer()
                            .px_2()
                            .py_1()
                            .rounded(px(6.))
                            .hover(|s| s.bg(rgb(HOVER)))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let current = this.chat_state.read(cx).value().to_string();
                                let value = crate::commands::replace_trailing_mention(&current, &p);
                                this.chat_state.update(cx, |state, cx| state.set_value(value, window, cx));
                                use gpui::Focusable as _;
                                let h = this.chat_state.read(cx).focus_handle(cx).clone();
                                window.focus(&h, cx);
                                cx.notify();
                            }))
                            .child(div().font_family(MONO).text_xs().text_color(rgb(TEXT)).child(path)),
                    );
                }
            }
        }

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
                .min_h(px(0.))
                .overflow_y_scroll()
                .child(tlist),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .px_6()
                .pt_3()
                .pb_5()
                .child(
                    div()
                        .w_full()
                        .max_w(px(780.))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(if has_suggest {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .mb_1()
                                .p_1()
                                .rounded(px(12.))
                                .bg(rgb(POPOVER))
                                .border_1()
                                .border_color(rgb(BORDER_HI))
                                .shadow(shadow_popover())
                                .child(suggest)
                        } else {
                            div()
                        })
                        .child(if !self.running && !self.next_steps.is_empty() {
                            let mut steps = div().flex().flex_col().gap_1();
                            for (i, step) in self.next_steps.iter().enumerate() {
                                let label = step.label.clone();
                                let rationale = step.rationale.clone();
                                steps = steps.child(
                                    div()
                                        .id(ElementId::from(SharedString::from(format!("next-step-{i}"))))
                                        .cursor_pointer()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .w_full()
                                        .px_3()
                                        .py_2()
                                        .rounded(px(10.))
                                        .bg(rgb(PANEL2))
                                        .border_1()
                                        .border_color(rgb(BORDER))
                                        .hover(|s| s.bg(rgb(HOVER)).border_color(rgb(BORDER_HI)))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.use_next_step(i, cx);
                                        }))
                                        .child(
                                            div().flex().flex_row().items_center().gap_2()
                                                .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(rgb(TEXT)).child(label))
                                                .child(div().flex_1())
                                                .child(div().text_xs().text_color(rgb(MUTED)).child("Run ↵")),
                                        )
                                        .child(div().text_xs().text_color(rgb(MUTED)).child(rationale)),
                                );
                            }
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .mb_2()
                                .p_3()
                                .rounded(px(12.))
                                .bg(rgb(PANEL))
                                .border_1()
                                .border_color(rgb(BORDER))
                                .child(div().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child("Next steps"))
                                .child(steps)
                                .with_animation(
                                    "next-steps-enter",
                                    gpui::Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_out_quint()),
                                    |el, delta| el.opacity(delta),
                                )
                                .into_any_element()
                        } else {
                            div().into_any_element()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_3()
                                .p_3()
                                .rounded(px(14.))
                                .bg(rgb(PANEL))
                                .border_1()
                                .border_color(rgb(BORDER_HI))
                                .shadow(shadow_raised())
                                .child(
                                    gpui_component::input::Textarea::new(&self.chat_state)
                                        .bordered(false)
                                        .bg(rgb(PANEL))
                                        .rounded(px(9.)),
                                )
                                .child(toolbar),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap_3()
                                .px_1()
                                .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child(status))
                                .child(if speed.is_empty() { div() } else { div().px_2().py(px(2.)).rounded(px(6.)).bg(rgb(PANEL2)).border_1().border_color(rgb(BORDER)).font_family(MONO).text_xs().text_color(rgb(TEXT)).child(speed) })
                                .child(div().font_family(MONO).text_xs().text_color(rgb(MUTED)).child(tokens)),
                        ),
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
            (Page::Terminal, "nav-terminal", ICON_TERMINAL, "Terminal"),
            (Page::Changes, "nav-changes", ICON_DIFF, "Changes"),
            (Page::System, "nav-system", ICON_ACTIVITY, "System"),
            (Page::Tools, "nav-tools", ICON_WRENCH, "Tools"),
            (Page::Settings, "nav-settings", ICON_SETTINGS, "Settings"),
        ];
        let mut rail = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_1()
            .w(px(64.))
            .h_full()
            .py_3()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(
                div()
                    .w(px(28.))
                    .h(px(28.))
                    .mb_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .bg(rgb(PANEL2))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(ACCENT))
                            .child("R"),
                    ),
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
        let mut row = div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(self.render_chat_sidebar(cx))
            .child(self.render_chat(cx));
        if self.review_open {
            row = row.child(self.render_review_pane(cx));
        }
        row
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
        .font_family(SANS)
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
