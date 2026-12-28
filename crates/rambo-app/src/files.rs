//! Files page: project tree on the left, source editor on the right.

use crate::RamboApp;
use crate::icons::*;
use crate::theme::*;
use gpui::prelude::*;
use gpui::{Context, Div, ElementId, FontWeight, InteractiveElement, MouseButton, SharedString, Window, div, px, rgb};
use std::collections::BTreeMap;

#[derive(Default)]
struct DirNode {
    dirs: BTreeMap<String, DirNode>,
    files: Vec<String>,
}

fn build_tree(files: &[String]) -> DirNode {
    let mut root = DirNode::default();
    for rel in files {
        let mut node = &mut root;
        let parts: Vec<&str> = rel.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            node = node.dirs.entry((*part).to_string()).or_default();
        }
        if let Some(name) = parts.last() {
            node.files.push((*name).to_string());
        }
    }
    root
}

impl RamboApp {
    pub(crate) fn render_files_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_row()
            .flex_1()
            .h_full()
            .child(self.render_files(window, cx))
            .child(self.render_editor(window, cx))
    }

    pub(crate) fn render_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let selected_rel = self
            .editor_path
            .as_ref()
            .and_then(|p| p.strip_prefix(&self.project).ok())
            .map(|r| r.to_string_lossy().into_owned());

        let mut root = div()
            .flex()
            .flex_col()
            .w(px(300.))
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
                    .py_3()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .items_center()
                            .child(page_title("Files"))
                            .child(div().text_xs().text_color(rgb(MUTED)).child(format!("{} files", self.files.len())))
                            .child(div().flex_1())
                            .child(
                                btn("new-file", "New file", ACCENT).on_click(cx.listener(|this, _, window, cx| {
                                    this.show_new_file = true;
                                    window.focus(&this.new_file_focus, cx);
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(truncate(&self.project.display().to_string(), 40)),
                    ),
            );

        if self.show_new_file {
            root = root.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .mx_2()
                    .mt_2()
                    .p_2()
                    .rounded_md()
                    .bg(rgb(PANEL2))
                    .border_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .id("new-file-input")
                            .track_focus(&self.new_file_focus)
                            .on_key_down(cx.listener(Self::on_new_file_key))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                window.focus(&this.new_file_focus, cx);
                            }))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(DARK))
                            .border_1()
                            .border_color(rgb(if self.new_file_focus.is_focused(window) { ACCENT } else { BORDER }))
                            .text_xs()
                            .child(if self.new_file_input.is_empty() {
                                div().text_color(rgb(MUTED)).child("path/to/new-file.txt")
                            } else {
                                div().child(cursor_text(&self.new_file_input, self.new_file_cursor))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap_2()
                            .justify_end()
                            .child(btn("create-file-cancel", "Cancel", PANEL2).on_click(cx.listener(|this, _, _, cx| {
                                this.show_new_file = false;
                                this.new_file_input.clear();
                                this.new_file_cursor = 0;
                                cx.notify();
                            })))
                            .child(btn("create-file-confirm", "Create", ACCENT).on_click(cx.listener(|this, _, _, cx| this.create_file(cx)))),
                    ),
            );
        }

        let tree = build_tree(&self.files);
        let list = if self.files.is_empty() {
            div()
                .px_3()
                .py_4()
                .text_xs()
                .text_color(rgb(MUTED))
                .child("No files found in this project yet.")
        } else {
            self.render_tree_node(&tree, "", 0., selected_rel.as_deref(), cx)
        };
        root.child(
            div()
                .id("scroll-list")
                .flex()
                .flex_col()
                .flex_1()
                .overflow_y_scroll()
                .px_2()
                .py_2()
                .child(list),
        )
    }

    fn render_tree_node(
        &mut self,
        node: &DirNode,
        parent: &str,
        depth: f32,
        selected_rel: Option<&str>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut list = div().flex().flex_col().gap(px(1.));
        let indent = px(8. + depth * 12.);
        for (name, child) in &node.dirs {
            let path = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
            let collapsed = self.collapsed_dirs.contains(&path);
            let toggle_path = path.clone();
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("dir-{path}"))))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .gap_1()
                    .items_center()
                    .h(px(26.))
                    .pl(indent)
                    .pr_2()
                    .rounded_md()
                    .hover(|s| s.bg(rgb(PANEL2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.collapsed_dirs.remove(&toggle_path) {
                            this.collapsed_dirs.insert(toggle_path.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon(
                        if collapsed { ICON_CHEVRON_RIGHT } else { ICON_CHEVRON_DOWN },
                        MUTED,
                        12.,
                    ))
                    .child(icon(ICON_FOLDER, MUTED, 13.))
                    .child(div().text_sm().text_color(rgb(MUTED)).child(SharedString::from(name.clone()))),
            );
            if !collapsed {
                list = list.child(self.render_tree_node(child, &path, depth + 1., selected_rel, cx));
            }
        }
        for name in &node.files {
            let rel = if parent.is_empty() { name.clone() } else { format!("{parent}/{name}") };
            let selected = selected_rel == Some(rel.as_str());
            let open_rel = rel.clone();
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("file-{rel}"))))
                    .cursor_pointer()
                    .flex()
                    .flex_row()
                    .items_center()
                    .h(px(26.))
                    .pl(indent)
                    .pr_2()
                    .rounded_md()
                    .border_l_2()
                    .border_color(rgb(if selected { ACCENT } else { PANEL }))
                    .bg(rgb(if selected { PANEL2 } else { PANEL }))
                    .hover(|s| s.bg(rgb(PANEL2)))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(&open_rel, cx)))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(if selected { TEXT } else { 0xb8c0cf }))
                            .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                            .child(SharedString::from(name.clone())),
                    ),
            );
        }
        list
    }

    pub(crate) fn render_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rel_path = self
            .editor_path
            .as_ref()
            .map(|p| {
                p.strip_prefix(&self.project)
                    .map(|r| r.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| p.to_string_lossy().into_owned())
            });
        let (title_dir, title_file) = match rel_path.as_deref() {
            Some(p) => match p.rsplit_once('/') {
                Some((d, n)) => (format!("{d}/"), n.to_string()),
                None => (String::new(), p.to_string()),
            },
            None => (String::new(), String::new()),
        };
        let line_count = self.editor_content.lines().count().max(if self.editor_content.is_empty() { 0 } else { 1 });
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
                    .flex()
                    .flex_row()
                    .gap(px(1.))
                    .items_center()
                    .min_w_0()
                    .child(if title_file.is_empty() {
                        div().text_color(rgb(MUTED)).child("No file open")
                    } else {
                        div().flex().flex_row().items_center()
                            .child(if title_dir.is_empty() {
                                div()
                            } else {
                                div().text_color(rgb(MUTED)).child(title_dir)
                            })
                            .child(div().font_weight(FontWeight::MEDIUM).child(title_file))
                            .when(self.editor_dirty, |d| {
                                d.child(div().ml_2().text_xs().text_color(rgb(ACCENT)).child("● unsaved"))
                            })
                    }),
            )
            .child(div().flex_1())
            .child(if self.editor_path.is_some() {
                div()
                    .text_xs()
                    .text_color(rgb(MUTED))
                    .child(format!("{line_count} lines"))
            } else {
                div()
            })
            .child(
                div().when(self.editor_path.is_some(), |d| {
                    d.child(
                        btn("save-editor", "Save", if self.editor_dirty { ACCENT } else { PANEL2 })
                            .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx))),
                    )
                }),
            );

        let focused = self.editor_focus.is_focused(window);
        let body = if self.editor_path.is_none() && self.editor_content.is_empty() {
            div()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .flex_1()
                .w_full()
                .child(div().text_color(rgb(MUTED)).child("Select a file to start editing"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("Pick a file from the tree, or create a new one. Ctrl+S saves."),
                )
        } else {
            let mut col = div().flex().flex_col().py_2();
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
                    div()
                        .flex()
                        .flex_row()
                        .min_h(px(20.))
                        .child(
                            div()
                                .w(px(52.))
                                .pr_3()
                                .text_right()
                                .text_color(rgb(BORDER_HI))
                                .child(format!("{}", i + 1)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .child(gpui::StyledText::new(hl.text).with_default_highlights(&style, ranges)),
                        ),
                );
            }
            div().flex().flex_col().flex_1().child(col)
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(header)
            .child(
                div()
                    .id("editor-input")
                    .track_focus(&self.editor_focus)
                    .on_key_down(cx.listener(Self::on_editor_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.editor_focus, cx);
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .flex_1()
                    .w_full()
                    .overflow_y_scroll()
                    .bg(rgb(DARK))
                    .when(focused && self.editor_path.is_some(), |d| {
                        d.border_color(rgb(BORDER_HI))
                    })
                    .child(body),
            )
    }
}
