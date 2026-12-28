use crate::{Item, Panel, RamboApp};
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, FontWeight, InteractiveElement, MouseButton, Render, SharedString, Stateful,
    Window, div, px, rgb,
};
use rambo_host::permissions::Decision;
use std::io::Read;

const BG: u32 = 0x111318;
const PANEL: u32 = 0x171a21;
const PANEL2: u32 = 0x1d212b;
const BORDER: u32 = 0x2a2f3a;
const TEXT: u32 = 0xc8d0dc;
const MUTED: u32 = 0x7a8494;
const ACCENT: u32 = 0x7aa2f7;
const GREEN: u32 = 0x9ece6a;
const YELLOW: u32 = 0xe0af68;
const RED: u32 = 0xf7768e;
const DARK: u32 = 0x0d1015;

fn btn(id: &'static str, label: impl Into<SharedString>, bg: u32) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .bg(rgb(bg))
        .text_color(rgb(DARK))
        .font_weight(FontWeight::BOLD)
        .child(label.into())
}

fn tab_btn(id: &'static str, label: &'static str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_md()
        .cursor_pointer()
        .text_color(rgb(if active { DARK } else { TEXT }))
        .bg(rgb(if active { ACCENT } else { PANEL }))
        .child(label)
}

fn lines(text: &str, max_lines: usize) -> Div {
    let mut d = div().flex().flex_col();
    let mut n = 0;
    for line in text.lines() {
        if n >= max_lines {
            d = d.child(format!("… ({} lines total)", text.lines().count()));
            break;
        }
        d = d.child(line.to_string());
        n += 1;
    }
    if text.is_empty() {
        d = d.child(SharedString::from(" "));
    }
    d
}

fn label(text: &'static str, color: u32) -> Div {
    div()
        .text_color(rgb(color))
        .font_weight(FontWeight::BOLD)
        .child(text)
}

impl RamboApp {
    fn render_sidebar(&mut self, cx: &mut Context<Self>) -> Div {
        let sessions = self.sessions.clone();
        let mut list = div().flex().flex_col().gap_1().mt_2();
        for p in sessions.into_iter().take(40) {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            let pid = SharedString::from(format!("sess-{name}"));
            list = list.child(
                div()
                    .id(ElementId::from(pid))
                    .cursor_pointer()
                    .px_1()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(PANEL2))
                    .text_color(rgb(TEXT))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_session(p.clone(), cx)))
                    .child(name),
            );
        }
        div()
            .flex()
            .flex_col()
            .w(px(230.))
            .h_full()
            .p_2()
            .gap_1()
            .bg(rgb(PANEL))
            .border_r_1()
            .border_color(rgb(BORDER))
            .child(div().text_color(rgb(ACCENT)).font_weight(FontWeight::BOLD).child("RAMBO"))
            .child(div().text_color(rgb(MUTED)).child("code + system · GPUI"))
            .child(label("PROJECT", MUTED))
            .child(
                div()
                    .id("project-input")
                    .track_focus(&self.project_focus)
                    .on_key_down(cx.listener(Self::on_project_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.project_focus, cx);
                        }),
                    )
                    .px_1()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(DARK))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(format!("{}▌", self.project_input)),
            )
            .child(
                btn("open-project", "Open project", ACCENT)
                    .on_click(cx.listener(|this, _, _, cx| this.open_project(cx))),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .mt_2()
                    .child(
                        btn("new-session", "New session", GREEN)
                            .on_click(cx.listener(|this, _, _, cx| this.new_session(cx))),
                    )
                    .child(
                        btn("refresh-files", "Refresh", YELLOW)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.refresh_files();
                                this.refresh_inventory();
                                this.host.rescan_inventory();
                                cx.notify();
                            })),
                    ),
            )
            .child(label("MODEL", MUTED).mt_2())
            .child(
                div().id("model-input").track_focus(&self.model_focus)
                    .on_key_down(cx.listener(Self::on_model_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.model_focus, cx); }))
                    .px_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                    .child(format!("{}▌", self.model_input)),
            )
            .child(label("BASE URL", MUTED))
            .child(
                div().id("base-input").track_focus(&self.base_focus)
                    .on_key_down(cx.listener(Self::on_base_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.base_focus, cx); }))
                    .px_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                    .child(format!("{}▌", self.base_input)),
            )
            .child(label("API KEY", MUTED))
            .child(
                div().id("key-input").track_focus(&self.key_focus)
                    .on_key_down(cx.listener(Self::on_key_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { window.focus(&this.key_focus, cx); }))
                    .px_1().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                    .child(format!("{}▌", if self.key_input.is_empty() { "" } else { "••••••••" })),
            )
            .child(btn("save-settings", "Save settings", GREEN)
                .on_click(cx.listener(|this, _, _, cx| this.save_settings(cx))))
            .child(label("SESSIONS", MUTED).mt_2())
            .child(div().id("scroll-list").flex().flex_col().flex_1().overflow_y_scroll().child(list))
            .child(
                div().flex().flex_col().gap_1().mt_2().text_color(rgb(MUTED))
                    .child(format!("tools: {}  host: {}", self.tools.len(), self.host.inventory.len()))
                    .child(format!("tokens: in {} / out {}", self.usage_total.input_tokens, self.usage_total.output_tokens))
                    .child(format!("status: {}", self.status)),
            )
    }

    fn render_transcript_item(&self, item: &Item) -> Div {
        match item {
            Item::User(t) => div().flex().flex_col().gap_1().p_2().rounded_md().bg(rgb(PANEL))
                .child(label("YOU", ACCENT))
                .child(lines(t, 200)),
            Item::Assistant { text, streaming } => div().flex().flex_col().gap_1().p_2().rounded_md().bg(rgb(PANEL2))
                .child(label(if *streaming { "RAMBO …" } else { "RAMBO" }, GREEN))
                .child(lines(text, 200)),
            Item::Tool { name, args, output, running, error, .. } => {
                let state = if *running { "running…" } else if *error { "error" } else { "done" };
                let color = if *error { RED } else { YELLOW };
                div().flex().flex_col().gap_1().p_2().rounded_md().bg(rgb(DARK))
                    .border_1().border_color(rgb(BORDER))
                    .child(
                        div().flex().flex_row().gap_2()
                            .child(label("TOOL", color))
                            .child(SharedString::from(name.clone()))
                            .child(div().text_color(rgb(MUTED)).child(state)),
                    )
                    .child(div().text_color(rgb(MUTED)).child(truncate(&args, 300)))
                    .child(lines(output, 25))
            }
            Item::Info(t) => div().p_2().rounded_md().bg(rgb(PANEL)).text_color(rgb(YELLOW)).child(t.clone()),
        }
    }

    fn render_overlays(&mut self, cx: &mut Context<Self>) -> Vec<Div> {
        let mut out = Vec::new();
        if let Some(p) = self.pending_permissions.front() {
            let title = format!("Permission: {}  {}", p.tool, truncate(&p.args.to_string(), 220));
            out.push(
                div().flex().flex_col().gap_2().p_2().rounded_md().bg(rgb(0x2a2418))
                    .border_1().border_color(rgb(YELLOW))
                    .child(label("PERMISSION REQUIRED", YELLOW))
                    .child(title)
                    .child(
                        div().flex().flex_row().gap_2()
                            .child(btn("perm-allow", "Allow", GREEN).on_click(cx.listener(|this, _, _, cx| {
                                this.answer_permission(Decision::Allow, cx)
                            })))
                            .child(btn("perm-deny", "Deny", RED).on_click(cx.listener(|this, _, _, cx| {
                                this.answer_permission(Decision::Deny, cx)
                            }))),
                    ),
            );
        }
        if let Some(p) = self.install_queue.front() {
            let tool = p.request.tool.clone();
            let cmd = p.request.command.clone();
            out.push(
                div().flex().flex_col().gap_2().p_2().rounded_md().bg(rgb(0x16242a))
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
        let mut tlist = div().flex().flex_col().gap_2().p_2();
        if items.is_empty() {
            tlist = tlist.child(
                div().text_color(rgb(MUTED)).child(
                    "Ask Rambo to code, inspect your machine, run tools…  Bundled: rg, fd, jq, yq, curl, aria2c, ffmpeg, sqlite3, zstd, bat, pandoc, python3",
                ),
            );
        }
        for item in items.iter().rev().take(150).collect::<Vec<_>>().into_iter().rev() {
            tlist = tlist.child(self.render_transcript_item(item));
        }
        let mut col = div().flex().flex_col().flex_1().h_full().gap_2().p_2();
        for o in self.render_overlays(cx) {
            col = col.child(o);
        }
        col.child(div().id("scroll-chat").flex().flex_col().flex_1().overflow_y_scroll().child(tlist))
            .child(
                div().flex().flex_col().gap_1()
                    .child(div().text_color(rgb(MUTED)).child(if self.running {
                        "Working… (Enter to steer/queue next instruction · Shift+Enter newline)"
                    } else {
                        "Enter to send · Shift+Enter newline"
                    }))
                    .child(
                        div()
                            .id("chat-input")
                            .track_focus(&self.chat_focus)
                            .on_key_down(cx.listener(Self::on_chat_key))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                window.focus(&this.chat_focus, cx);
                            }))
                            .p_2().rounded_md().bg(rgb(DARK)).border_1().border_color(rgb(BORDER))
                            .min_h(px(46.))
                            .child(lines(&format!("{}▌", self.chat_input), 9)),
                    ),
            )
    }

    fn render_files(&mut self, cx: &mut Context<Self>) -> Div {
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
        div().flex().flex_col().gap_2().p_2().flex_1().h_full()
            .child(div().flex().flex_row().gap_2()
                .child(label("FILES", ACCENT))
                .child(div().text_color(rgb(MUTED)).child(format!("{} in {}", self.files.len(), self.project.display()))))
            .child(div().id("scroll-list").flex().flex_col().flex_1().overflow_y_scroll().child(list))
    }

    fn render_editor(&mut self, cx: &mut Context<Self>) -> Div {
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

    fn render_terminal(&mut self, cx: &mut Context<Self>) -> Div {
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
                .child(lines(&out, 500)))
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

    fn render_changes(&mut self, cx: &mut Context<Self>) -> Div {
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

    fn render_system(&mut self) -> Div {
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

    fn render_tools(&mut self, cx: &mut Context<Self>) -> Div {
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

    fn render_right(&mut self, cx: &mut Context<Self>) -> Div {
        let panel = self.panel;
        let tabs = div().flex().flex_row().gap_1().p_2().border_b_1().border_color(rgb(BORDER))
            .child(tab_btn("tab-files", "Files", panel == Panel::Files).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::Files; cx.notify(); })))
            .child(tab_btn("tab-editor", "Editor", panel == Panel::Editor).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::Editor; cx.notify(); })))
            .child(tab_btn("tab-terminal", "Terminal", panel == Panel::Terminal).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::Terminal; cx.notify(); })))
            .child(tab_btn("tab-changes", "Changes", panel == Panel::Changes).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::Changes; this.refresh_changes(); cx.notify(); })))
            .child(tab_btn("tab-system", "System", panel == Panel::System).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::System; cx.notify(); })))
            .child(tab_btn("tab-tools", "Tools", panel == Panel::Tools).on_click(cx.listener(|this, _, _, cx| { this.panel = Panel::Tools; this.host.rescan_inventory(); cx.notify(); })));
        let content = match panel {
            Panel::Files => self.render_files(cx),
            Panel::Editor => self.render_editor(cx),
            Panel::Terminal => self.render_terminal(cx),
            Panel::Changes => self.render_changes(cx),
            Panel::System => self.render_system(),
            Panel::Tools => self.render_tools(cx),
        };
        div().flex().flex_col().w(px(540.)).h_full().bg(rgb(PANEL)).border_l_1().border_color(rgb(BORDER))
            .child(tabs).child(content)
    }
}

impl Render for RamboApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        manager(self, cx)
    }
}

fn manager(this: &mut RamboApp, cx: &mut Context<RamboApp>) -> Div {
    let sidebar = this.render_sidebar(cx);
    let chat = this.render_chat(cx);
    let right = this.render_right(cx);
    div()
        .flex()
        .flex_row()
        .size_full()
        .bg(rgb(BG))
        .text_color(rgb(TEXT))
        .text_sm()
        .child(sidebar)
        .child(chat)
        .child(right)
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let t: String = s.chars().take(max).collect();
    format!("{t}…")
}

#[allow(dead_code)]
fn _unused(_r: &mut dyn Read) {}
