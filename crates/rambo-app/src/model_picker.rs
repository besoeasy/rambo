//! Provider model discovery + composer model picker.
//! `refresh_models` calls OpenAI-compatible `GET {base_url}/models` with
//! the configured key and caches the ids in `~/.rambo/models.json`;
//! the picker filters cached ids and writes the chosen model to settings.

use crate::actions::{insert_at, key_edit, paste_from_clipboard};
use crate::rt;
use crate::theme::*;
use crate::RamboApp;
use gpui::prelude::*;
use gpui::{
    Context, Div, ElementId, InteractiveElement, KeyDownEvent, MouseButton, SharedString, Window,
    div, px, rgb,
};
use rambo_ai::{OpenAiProvider, Provider};
use rambo_host::models::{
    cached_models, load_models_cache, save_models_cache, store_models,
};
use tokio::sync::mpsc;

impl RamboApp {
    pub(crate) fn load_cached_models(&mut self) {
        let cache = load_models_cache(&self.host.paths.root);
        self.models = cached_models(&cache, &self.host.settings.resolve_base_url());
    }

    pub(crate) fn refresh_models(&mut self, cx: &mut Context<Self>) {
        if self.models_loading {
            return;
        }
        self.models_loading = true;
        self.models_error = None;
        self.status = "Fetching models…".into();
        let provider = OpenAiProvider::new(
            self.host.settings.resolve_base_url(),
            self.host.settings.resolve_api_key(&self.host.paths),
        );
        let (tx, mut rx) = mpsc::unbounded_channel::<Result<Vec<rambo_ai::ModelInfo>, String>>();
        rt().spawn(async move {
            let res = provider.list_models().await.map_err(|e| e.to_string());
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            if let Some(res) = rx.recv().await {
                let _ = this.update(cx, |app, cx| {
                    app.on_models_result(res, cx);
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn on_models_result(&mut self, res: Result<Vec<rambo_ai::ModelInfo>, String>, cx: &mut Context<Self>) {
        self.models_loading = false;
        match res {
            Ok(list) => {
                let ids: Vec<String> = list.into_iter().map(|m| m.id).collect();
                let base = self.host.settings.resolve_base_url();
                let mut cache = load_models_cache(&self.host.paths.root);
                store_models(&mut cache, &base, &ids);
                let _ = save_models_cache(&self.host.paths.root, &cache);
                self.models = cached_models(&cache, &base);
                self.models_error = None;
                self.status = if self.models.is_empty() {
                    "Provider returned no models".into()
                } else {
                    format!("Models: {} available", self.models.len())
                };
                if self.models.is_empty() && !self.models_loading {
                    // keep current model selectable at least
                }
            }
            Err(e) => {
                self.models_error = Some(e.clone());
                self.status = format!("Model fetch failed: {e}");
            }
        }
        cx.notify();
    }

    pub(crate) fn open_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_models = true;
        self.model_query.clear();
        self.model_picker_cursor = 0;
        self.model_sel = 0;
        window.focus(&self.model_picker_focus, cx);
        if self.models.is_empty() && !self.models_loading {
            self.refresh_models(cx);
        }
        cx.notify();
    }

    pub(crate) fn close_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_models = false;
        self.focus_page_input(window, cx);
        cx.notify();
    }

    fn filtered_models(&self) -> Vec<String> {
        let q = self.model_query.trim().to_lowercase();
        self.models
            .iter()
            .filter(|id| q.is_empty() || id.to_lowercase().contains(&q))
            .cloned()
            .collect()
    }

    pub(crate) fn select_model(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.host.settings.model = id.clone();
        let primary_idx = self
            .host
            .settings
            .providers
            .iter()
            .enumerate()
            .filter(|(_, p)| p.enabled && !p.base_url.trim().is_empty() && !p.model.trim().is_empty())
            .max_by_key(|(_, p)| p.effective_priority())
            .map(|(i, _)| i);
        if let Some(idx) = primary_idx {
            self.host.settings.providers[idx].model = id.clone();
            if let Some(d) = self.provider_drafts.get_mut(idx) {
                d.model = id.clone();
                d.model_cursor = id.len();
            }
        }
        match self.host.settings.save(&self.host.paths) {
            Ok(_) => self.status = format!("Model: {id}"),
            Err(e) => self.status = format!("Model saved in memory; settings write failed: {e}"),
        }
        let _ = self.session.append(rambo_session::EntryKind::ModelChange {
            provider: self.host.settings.resolve_base_url(),
            model_id: id,
        });
        self.show_models = false;
        self.focus_page_input(window, cx);
        cx.notify();
    }

    pub(crate) fn on_model_picker_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &ev.keystroke;
        if ks.key == "escape" {
            self.close_model_picker(window, cx);
            return;
        }
        if ks.modifiers.control && ks.key.eq_ignore_ascii_case("r") {
            self.refresh_models(cx);
            return;
        }
        let items = self.filtered_models();
        if items.is_empty() {
            self.model_sel = 0;
        } else if self.model_sel >= items.len() {
            self.model_sel = items.len() - 1;
        }
        if ks.key == "down" {
            if !items.is_empty() {
                self.model_sel = (self.model_sel + 1) % items.len();
            }
            cx.notify();
            return;
        }
        if ks.key == "up" {
            if !items.is_empty() {
                self.model_sel = if self.model_sel == 0 { items.len() - 1 } else { self.model_sel - 1 };
            }
            cx.notify();
            return;
        }
        if ks.key == "enter" {
            if let Some(id) = items.get(self.model_sel).cloned() {
                self.select_model(id, window, cx);
            }
            return;
        }
        if (ks.modifiers.control && ks.key.eq_ignore_ascii_case("v"))
            || (ks.modifiers.shift && ks.key.eq_ignore_ascii_case("insert"))
            || (ks.modifiers.platform && ks.key.eq_ignore_ascii_case("v"))
        {
            if let Some(text) = paste_from_clipboard(cx) {
                let text = text.replace(['\r', '\n'], " ");
                insert_at(&mut self.model_query, &mut self.model_picker_cursor, &text);
            }
        } else {
            key_edit(&mut self.model_query, &mut self.model_picker_cursor, ev, false);
        }
        self.model_sel = 0;
        cx.notify();
    }

    pub(crate) fn render_model_picker(&mut self, cx: &mut Context<Self>) -> Div {
        let items = self.filtered_models();
        let selected = if items.is_empty() { 0 } else { self.model_sel.min(items.len() - 1) };
        let mut list = div().id("model-list").flex().flex_col().gap(px(2.)).max_h(px(380.)).overflow_y_scroll();
        if self.models_loading {
            list = list.child(div().px_2().py_6().text_center().text_xs().text_color(rgb(MUTED)).child("Fetching models from provider…"));
        } else if items.is_empty() {
            list = list.child(
                div().px_2().py_6().text_center().text_xs().text_color(rgb(MUTED)).child(if self.models.is_empty() {
                    "No cached models — Ctrl+R refreshes from the provider."
                } else {
                    "No matching models."
                }),
            );
        }
        for (i, id) in items.iter().enumerate() {
            let is_sel = i == selected;
            let is_current = *id == self.host.settings.model;
            let click_id = id.clone();
            list = list.child(
                div()
                    .id(ElementId::from(SharedString::from(format!("model-{i}"))))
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
                        this.select_model(click_id.clone(), window, cx);
                    }))
                    .child(div().w(px(10.)).text_color(rgb(ACCENT)).child(if is_current { "●" } else { "" }))
                    .child(div().flex_1().font_family(MONO).text_xs().text_color(rgb(if is_sel || is_current { TEXT } else { MUTED })).child(id.clone()))
                    .child({
                        let key = format!("{}|{}", self.host.settings.resolve_base_url(), id);
                        let note = self.provider_speed.get(&key).map(|(tps, _)| format!("{:.0} tok/s {}", tps, self.speed_rating_for(*tps))).unwrap_or_default();
                        div().text_xs().text_color(rgb(MUTED)).child(note)
                    })
                    .child(div().text_xs().text_color(rgb(ACCENT)).child(if is_current { "current" } else { "" })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .w(px(580.))
            .rounded(px(12.))
            .bg(rgb(POPOVER))
            .border_1()
            .border_color(rgb(BORDER_HI))
            .shadow(shadow_popover())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .items_center()
                    .child(div().font_weight(gpui::FontWeight::SEMIBOLD).text_color(rgb(TEXT)).child("Models"))
                    .child(div().text_xs().text_color(rgb(MUTED)).child(truncate(&self.host.settings.resolve_base_url(), 44)))
                    .child(div().flex_1())
                    .child(btn("model-refresh", if self.models_loading { "Refreshing…" } else { "Refresh" }, PANEL2)
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_models(cx)))),
            )
            .child(
                div()
                    .id("model-input-picker")
                    .track_focus(&self.model_picker_focus)
                    .on_key_down(cx.listener(Self::on_model_picker_key))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        window.focus(&this.model_picker_focus, cx);
                    }))
                    .px_3()
                    .py_2()
                    .rounded(px(9.))
                    .bg(rgb(DARK))
                    .border_1()
                    .border_color(rgb(BORDER_HI))
                    .child(if self.model_query.is_empty() {
                        div().text_color(rgb(MUTED)).child(format!("Filter models… (current: {})", self.host.settings.model))
                    } else {
                        div().child(cursor_text(&self.model_query, self.model_picker_cursor))
                    }),
            )
            .child(list)
            .child(
                div().flex().flex_row().gap_2().items_center()
                    .child(div().flex_1().text_xs().text_color(rgb(MUTED)).child("↑↓ navigate · Enter select · Ctrl+R refresh · Esc close"))
                    .child(if let Some(e) = &self.models_error {
                        div().text_xs().text_color(rgb(RED)).child(truncate(e, 46))
                    } else {
                        div()
                    }),
            )
    }
}
