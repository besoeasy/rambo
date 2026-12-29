//! Global keyboard layer: Ctrl+K command palette (pages, sessions,
//! files, actions), Ctrl+P file mode, Ctrl+1..7 page jumps, Esc overlay
//! close. Actions are declared here and bound in main.rs; the root view
//! receives them via `on_action`.

use crate::actions::{key_edit, paste_from_clipboard};
use crate::theme::*;
use crate::{Page, RamboApp};
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, InteractiveElement, KeyDownEvent, MouseButton, SharedString, Window,
    actions, div, px, rgb,
};
use rambo_session::list_sessions;

actions!(
    rambo,
    [
        SwitchChat,
        SwitchFiles,
        SwitchTerminal,
        SwitchChanges,
        SwitchSystem,
        SwitchTools,
        SwitchSettings,
        OpenPalette,
        OpenFilesPalette,
        CloseOverlay
    ]
);

#[derive(Clone)]
pub(crate) enum PaletteItem {
    Page(Page),
    File(String),
    Session(std::path::PathBuf, String),
    Action(PaletteAction),
}

#[derive(Clone, Copy)]
pub(crate) enum PaletteAction {
    NewSession,
    OpenFolder,
    ChangeModel,
    StopRun,
    RescanTools,
    Settings,
}

impl PaletteItem {
    fn label(&self) -> String {
        match self {
            PaletteItem::Page(p) => format!("Go to {}", page_label(*p)),
            PaletteItem::File(f) => f.clone(),
            PaletteItem::Session(_, name) => format!("Open {name}"),
            PaletteItem::Action(a) => match a {
                PaletteAction::NewSession => "New session".into(),
                PaletteAction::OpenFolder => "Open folder…".into(),
                PaletteAction::ChangeModel => "Change model…".into(),
                PaletteAction::StopRun => "Stop running agent".into(),
                PaletteAction::RescanTools => "Rescan host tools".into(),
                PaletteAction::Settings => "Open Settings (model, prompt, project)".into(),
            },
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            PaletteItem::Page(_) => "page",
            PaletteItem::File(_) => "file",
            PaletteItem::Session(_, _) => "session",
            PaletteItem::Action(_) => "action",
        }
    }
}

fn page_label(p: Page) -> &'static str {
    match p {
        Page::Chat => "Chat",
        Page::Files => "Files",
        Page::Terminal => "Terminal",
        Page::Changes => "Changes",
        Page::System => "System",
        Page::Tools => "Tools",
        Page::Settings => "Settings",
    }
}

pub(crate) const PAGES: [(Page, &str); 7] = [
    (Page::Chat, "Chat"),
    (Page::Files, "Files"),
    (Page::Terminal, "Terminal"),
    (Page::Changes, "Changes"),
    (Page::System, "System"),
    (Page::Tools, "Tools"),
    (Page::Settings, "Settings"),
];

fn matches(query: &str, label: &str) -> bool {
    if query.trim().is_empty() {
        return true;
    }
    let lower = label.to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|w| lower.contains(w))
}

impl RamboApp {
    pub(crate) fn palette_items(&self) -> Vec<PaletteItem> {
        let q = self.palette_query.clone();
        let mut out = Vec::new();
        if !self.palette_files_only {
            for (p, name) in PAGES {
                let label = format!("Go to {name}");
                if matches(&q, &label) {
                    out.push(PaletteItem::Page(p));
                }
            }
            let actions = [
                PaletteAction::NewSession,
                PaletteAction::OpenFolder,
                PaletteAction::ChangeModel,
                PaletteAction::Settings,
                PaletteAction::RescanTools,
            ];
            for a in actions {
                let item = PaletteItem::Action(a);
                if matches(&q, &item.label()) {
                    out.push(item);
                }
            }
            if self.running {
                out.push(PaletteItem::Action(PaletteAction::StopRun));
            }
            for s in list_sessions(&self.host.paths.root, &self.project).into_iter().take(25) {
                let raw = s.file_name().unwrap_or_default().to_string_lossy().into_owned();
                let short = raw
                    .strip_prefix("20")
                    .unwrap_or(&raw)
                    .to_string();
                let item = PaletteItem::Session(s, format!("session {short}"));
                if matches(&q, &item.label()) {
                    out.push(item);
                }
            }
        }
        let mut files = 0;
        for f in &self.files {
            if matches(&q, f) {
                out.push(PaletteItem::File(f.clone()));
                files += 1;
                if files >= 40 {
                    break;
                }
            }
        }
        out
    }

    pub(crate) fn focus_page_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Chat => {
                use gpui::Focusable as _;
                let h = self.chat_state.read(cx).focus_handle(cx).clone();
                window.focus(&h, cx);
            }
            Page::Files => window.focus(&self.editor_focus, cx),
            Page::Terminal => window.focus(&self.terminal_focus, cx),
            _ => {}
        }
    }

    pub(crate) fn goto_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        if page == Page::Changes {
            self.refresh_changes();
        }
        if page == Page::Tools {
            self.host.rescan_inventory();
        }
        self.focus_page_input(window, cx);
        cx.notify();
    }

    pub(crate) fn open_palette(&mut self, files_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.show_palette = true;
        self.palette_files_only = files_only;
        self.palette_query.clear();
        self.palette_cursor = 0;
        self.palette_sel = 0;
        window.focus(&self.palette_focus, cx);
        cx.notify();
    }

    pub(crate) fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_palette = false;
        self.focus_page_input(window, cx);
        cx.notify();
    }

    pub(crate) fn close_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_models {
            self.close_model_picker(window, cx);
        } else if self.show_palette {
            self.close_palette(window, cx);
        } else if self.show_sessions {
            self.show_sessions = false;
            cx.notify();
        } else if self.running {
            self.stop_run(cx);
        }
    }

    pub(crate) fn on_palette_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        if ks.key == "escape" {
            self.close_palette(window, cx);
            return;
        }
        let items = self.palette_items();
        if items.is_empty() {
            self.palette_sel = 0;
        } else if self.palette_sel >= items.len() {
            self.palette_sel = items.len() - 1;
        }
        if ks.key == "down" {
            if !items.is_empty() {
                self.palette_sel = (self.palette_sel + 1) % items.len();
            }
            cx.notify();
            return;
        }
        if ks.key == "up" {
            if !items.is_empty() {
                self.palette_sel = if self.palette_sel == 0 { items.len() - 1 } else { self.palette_sel - 1 };
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            if let Some(item) = items.get(self.palette_sel).cloned() {
                self.show_palette = false;
                self.execute_palette_item(item, window, cx);
            } else {
                self.close_palette(window, cx);
            }
            return;
        }
        if is_paste(ks) {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace("\r\n", "\n").replace(['\r', '\n'], " ");
                crate::actions::insert_at(&mut self.palette_query, &mut self.palette_cursor, &text);
            }
        } else {
            key_edit(&mut self.palette_query, &mut self.palette_cursor, ev, false);
        }
        self.palette_sel = 0;
        cx.notify();
    }

    pub(crate) fn execute_palette_item(&mut self, item: PaletteItem, window: &mut Window, cx: &mut Context<Self>) {
        match item {
            PaletteItem::Page(p) => self.goto_page(p, window, cx),
            PaletteItem::File(rel) => self.open_file(&rel, cx),
            PaletteItem::Session(path, _) => self.open_session(path, cx),
            PaletteItem::Action(a) => match a {
                PaletteAction::NewSession => {
                    self.new_session(cx);
                    self.goto_page(Page::Chat, window, cx);
                }
                PaletteAction::OpenFolder => self.browse_project(cx),
                PaletteAction::ChangeModel => self.open_model_picker(window, cx),
                PaletteAction::StopRun => self.stop_run(cx),
                PaletteAction::RescanTools => {
                    self.host.rescan_inventory();
                    self.status = "Host tools rescanned".into();
                    cx.notify();
                }
                PaletteAction::Settings => {
                    self.page = Page::Settings;
                    cx.notify();
                }
            },
        }
        // Keep the keyboard path alive: land focus on the target page's
        // primary input after any palette action.
        self.focus_page_input(window, cx);
    }

    pub(crate) fn render_palette(&mut self, cx: &mut Context<Self>) -> Div {
        let items = self.palette_items();
        let selected = if items.is_empty() { 0 } else { self.palette_sel.min(items.len() - 1) };
        let mut list = div().id("palette-list").flex().flex_col().gap(px(2.)).max_h(px(380.)).overflow_y_scroll();
        if items.is_empty() {
            list = list.child(div().px_2().py_6().text_center().text_xs().text_color(rgb(MUTED)).child("No matches"));
        }
        for (i, item) in items.iter().enumerate() {
            let is_sel = i == selected;
            let label = item.label();
            let kind = item.kind();
            let click_item = item.clone();
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("pal-{i}"))))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(if is_sel { HOVER } else { PANEL }))
                    .hover(|s| s.bg(rgb(HOVER)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.show_palette = false;
                        this.execute_palette_item(click_item.clone(), window, cx);
                    }))
                    .child(div().flex_1().text_color(rgb(TEXT)).child(label))
                    .child(div().text_xs().text_color(rgb(if is_sel { ACCENT } else { MUTED })).child(kind)),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .w(px(620.))
            .rounded(px(12.))
            .bg(rgb(POPOVER))
            .border_1()
            .border_color(rgb(BORDER_HI))
            .shadow(shadow_popover())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px_1()
                    .child(div().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(MUTED)).child(if self.palette_files_only {
                        "Jump to file"
                    } else {
                        "Command palette"
                    }))
                    .child(div().flex_1())
                    .child(div().text_xs().text_color(rgb(MUTED)).child(if self.palette_files_only { "Ctrl+P" } else { "Ctrl+K" })),
            )
            .child(
                div()
                    .id("palette-input")
                    .track_focus(&self.palette_focus)
                    .on_key_down(cx.listener(Self::on_palette_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.palette_focus, cx);
                    }))
                    .px_3()
                    .py_2()
                    .rounded(px(9.))
                    .bg(rgb(DARK))
                    .border_1()
                    .border_color(rgb(BORDER_HI))
                    .child(if self.palette_query.is_empty() {
                        div().text_color(rgb(MUTED)).child(if self.palette_files_only {
                            "Search files…"
                        } else {
                            "Go to page, file, session or action…"
                        })
                    } else {
                        div().child(cursor_text(&self.palette_query, self.palette_cursor))
                    }),
            )
            .child(list)
            .child(div().text_xs().text_color(rgb(MUTED)).child("↑↓ navigate · Enter run · Esc close · Ctrl+K palette · Ctrl+P files"))
    }
}

fn is_paste(ks: &gpui::Keystroke) -> bool {
    (ks.modifiers.control && ks.key.eq_ignore_ascii_case("v"))
        || (ks.modifiers.shift && ks.key.eq_ignore_ascii_case("insert"))
        || (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v"))
}


