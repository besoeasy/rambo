use crate::theme::*;
use gpui::prelude::*;
use gpui::{Div, FontWeight, SharedString, div, px, rgb};

pub(crate) fn page_scaffold(title: &'static str, subtitle: impl Into<String>, actions: Div) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap_3()
        .h(px(52.))
        .px_5()
        .border_b_1()
        .border_color(rgb(BORDER))
        .child(
            div().flex().flex_col().gap(px(2.))
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child(title))
                .child(div().text_xs().text_color(rgb(MUTED)).child(subtitle.into())),
        )
        .child(div().flex_1())
        .child(actions)
}

pub(crate) fn section_card(title: impl Into<String>, description: impl Into<String>, body: Div) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .p_4()
        .rounded(px(12.))
        .bg(rgb(PANEL))
        .border_1()
        .border_color(rgb(BORDER))
        .shadow(shadow_raised())
        .child(
            div().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child(title.into()))
                .child(div().text_xs().text_color(rgb(MUTED)).child(description.into())),
        )
        .child(body)
}

pub(crate) fn empty_state(title: impl Into<String>, detail: impl Into<String>) -> Div {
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
        .child(div().text_color(rgb(TEXT)).font_weight(FontWeight::MEDIUM).child(title.into()))
        .child(div().text_xs().text_color(rgb(MUTED)).child(detail.into()))
}

pub(crate) fn meta_chip(text: impl Into<String>) -> Div {
    div()
        .px_2()
        .py_1()
        .rounded(px(6.))
        .bg(rgb(PANEL2))
        .border_1()
        .border_color(rgb(BORDER))
        .text_xs()
        .text_color(rgb(MUTED))
        .child(text.into())
}

pub(crate) fn kv_row(label: impl Into<String>, value: impl Into<String>, mono: bool) -> Div {
    div()
        .flex()
        .flex_row()
        .gap_3()
        .items_start()
        .py_2()
        .border_b_1()
        .border_color(rgb(PANEL2))
        .child(div().w(px(150.)).text_xs().text_color(rgb(MUTED)).child(label.into()))
        .child(div().flex_1().when(mono, |d| d.font_family(MONO).text_xs()).text_color(rgb(TEXT)).child(value.into()))
}
