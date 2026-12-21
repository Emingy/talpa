use super::super::live::Message;
use super::{constants::*, types::Editor};
use crate::{
    config::{Config, Profile},
    core::routing,
};
use eframe::egui::{self, Ui};
use serde_json::Value;
use std::io::Write;

fn list(ui: &mut Ui, key: &str, items: &mut Vec<Value>, error: &str) {
    let mut remove = None;
    for (index, item) in items.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal_top(|ui| {
                if ui.small_button("−").clicked() {
                    remove = Some(index)
                }
                ui.vertical(|ui| draw(ui, "", item, error));
            });
        });
    }
    if let Some(i) = remove {
        items.remove(i);
    }
    if ui.button(ADD).clicked() {
        items.push(if key == "profiles" {
            serde_json::to_value(Profile::default()).unwrap()
        } else {
            Value::String(String::new())
        });
    }
}

pub(super) fn draw(ui: &mut Ui, key: &str, value: &mut Value, error: &str) {
    let label = LABELS
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, l)| *l);
    match value {
        Value::Object(map) => {
            let body = |ui: &mut Ui| {
                for (k, v) in map {
                    ui.push_id(k, |ui| draw(ui, k, v, error));
                }
            };
            if key.is_empty() {
                body(ui)
            } else {
                ui.collapsing(label, body);
            }
        }
        Value::Array(items) => {
            ui.collapsing(label, |ui| list(ui, key, items, error));
        }
        Value::Bool(v) => {
            ui.checkbox(v, label);
        }
        Value::String(v) => {
            ui.horizontal_wrapped(|ui| {
                if !key.is_empty() {
                    ui.label(label);
                }
                ui.add(
                    egui::TextEdit::singleline(v)
                        .desired_width(ui.available_width().clamp(120., 360.)),
                );
                if (!v.is_empty() && error.ends_with(v.as_str()))
                    || (!key.is_empty() && error.ends_with(key))
                {
                    ui.colored_label(ui.visuals().error_fg_color, INVALID);
                }
            });
        }
        Value::Number(v) => {
            let mut n = v.as_u64().unwrap_or_default();
            ui.horizontal(|ui| {
                ui.label(label);
                ui.add(egui::DragValue::new(&mut n));
                if error.ends_with(key) || error.contains(&n.to_string()) {
                    ui.colored_label(ui.visuals().error_fg_color, INVALID);
                }
            });
            *v = n.into();
        }
        _ => {}
    }
}

fn submit(base: &Value, fields: &Value) -> anyhow::Result<()> {
    let cfg: Config = serde_json::from_value(fields.clone())?;
    routing::validate(&cfg)?;
    let mut out = std::io::stdout().lock();
    serde_json::to_writer(&mut out, &(base, cfg))?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

fn primary_button(ui: &mut Ui) -> bool {
    let accent = ui.visuals().selection.stroke.color;
    let color = egui::Rgba::from(accent);
    let light = 0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b() > 0.179;
    let ink = if light {
        egui::Color32::BLACK
    } else {
        egui::Color32::WHITE
    };
    ui.scope(|ui| {
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = accent;
        widgets.hovered.weak_bg_fill = accent.lerp_to_gamma(ink, 0.07);
        widgets.active.weak_bg_fill = accent.lerp_to_gamma(ink, 0.14);
        ui.button(egui::RichText::new(SAVE).color(ink)).clicked()
    })
    .inner
}

fn actions(ui: &mut Ui, editor: &mut Editor) {
    if editor.report.is_some() {
        if ui.button(CLOSE).clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        return;
    }
    if editor.inbox.is_none() {
        if ui.button(CLOSE).clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
        return;
    }
    if editor.saving {
        ui.label(SAVING);
        return;
    }
    if editor.alternative.is_some() {
        if ui.button(MINE).clicked() {
            editor.alternative = None;
        }
        if ui.button(THEIRS).clicked()
            && let Some(other) = editor.alternative.take()
        {
            editor.fields = other;
        }
        return;
    }
    let (save, cancel) = if cfg!(windows) {
        let cancel = ui.button(CANCEL).clicked();
        (primary_button(ui), cancel)
    } else {
        (primary_button(ui), ui.button(CANCEL).clicked())
    };
    if cancel {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
    } else if save {
        match submit(&editor.base, &editor.fields) {
            Ok(()) => editor.saving = true,
            Err(e) => editor.error = e.to_string(),
        }
    }
}

pub(super) fn footer(ui: &mut Ui, editor: &mut Editor) {
    if editor.report.is_none() {
        ui.small(if editor.alternative.is_some() {
            CONFLICT
        } else {
            WARNING
        });
        if !editor.error.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &editor.error);
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        actions(ui, editor)
    });
}

fn same_profiles(old: &[Value], draft: &[Value], new: &[Value]) -> bool {
    old.len() == draft.len()
        && old.len() == new.len()
        && old.iter().enumerate().all(|(i, p)| {
            p.get("name").is_some() && p["name"] == draft[i]["name"] && p["name"] == new[i]["name"]
        })
}

pub(super) fn merge(old: &Value, draft: &mut Value, new: &Value, prefer_new: bool) {
    if old == new || draft == new {
        return;
    }
    if draft == old {
        *draft = new.clone();
        return;
    }
    match (old, draft, new) {
        (Value::Object(a), Value::Object(b), Value::Object(c)) => {
            for (key, value) in b {
                merge(&a[key], value, &c[key], prefer_new);
            }
        }
        (Value::Array(a), Value::Array(b), Value::Array(c)) if same_profiles(a, b, c) => {
            for (index, value) in b.iter_mut().enumerate() {
                merge(&a[index], value, &c[index], prefer_new);
            }
        }
        (_, field, _) if prefer_new => *field = new.clone(),
        _ => {}
    }
}

pub(super) fn synchronize(editor: &mut Editor, fields: Value, disabled: Vec<String>) {
    editor.disabled = disabled;
    if fields == editor.base {
        return;
    }
    let mut other = editor
        .alternative
        .take()
        .unwrap_or_else(|| editor.fields.clone());
    merge(&editor.base, &mut editor.fields, &fields, false);
    merge(&editor.base, &mut other, &fields, true);
    editor.alternative = (other != editor.fields).then_some(other);
    editor.base = fields;
}

pub(super) fn receive(editor: &mut Editor, ctx: &egui::Context) {
    use std::sync::mpsc::TryRecvError;
    while let Some(inbox) = &editor.inbox {
        match inbox.try_recv() {
            Ok(Message::Settings(fields, disabled)) => synchronize(editor, fields, disabled),
            Ok(Message::Report(text)) => editor.report = Some(text),
            Ok(Message::Saved) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                return;
            }
            Ok(Message::Rejected(error)) => {
                editor.error = error;
                editor.saving = false;
            }
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                editor.inbox = None;
                if editor.report.is_some() || editor.fields == editor.base {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    editor.saving = false;
                    editor.error = DISCONNECTED.into();
                }
            }
        }
    }
}
