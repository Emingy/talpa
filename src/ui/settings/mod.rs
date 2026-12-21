mod constants;
mod theme;
mod types;
mod utils;

use super::live::Message;
use eframe::egui;
use std::io::BufRead;
use types::Editor;

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        utils::receive(self, ctx);
        let panel =
            egui::Frame::central_panel(&ctx.style()).inner_margin(egui::Margin::symmetric(18, 14));
        egui::TopBottomPanel::bottom("actions")
            .frame(panel)
            .show(ctx, |ui| utils::footer(ui, self));
        egui::CentralPanel::default().frame(panel).show(ctx, |ui| {
            ui.style_mut().visuals.collapsing_header_frame = true;
            egui::ScrollArea::vertical().show(ui, |ui| {
                if let Some(text) = &self.report {
                    ui.monospace(text);
                } else {
                    if !self.disabled.is_empty() {
                        ui.small(format!(
                            "{} · {}",
                            constants::DISABLED,
                            self.disabled.join(", ")
                        ));
                    }
                    ui.add_enabled_ui(!self.saving && self.alternative.is_none(), |ui| {
                        utils::draw(ui, "", &mut self.fields, &self.error)
                    });
                }
            });
        });
    }
}

pub fn run() -> anyhow::Result<()> {
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let mut editor = Editor::default();
    match serde_json::from_str(&line)? {
        Message::Settings(fields, disabled) => utils::synchronize(&mut editor, fields, disabled),
        Message::Report(text) => editor.report = Some(text),
        _ => return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into()),
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([680., 640.])
            .with_min_inner_size([480., 360.]),
        ..Default::default()
    };
    let title = if editor.report.is_some() {
        "Talpa"
    } else {
        constants::TITLE
    };
    eframe::run_native(
        title,
        options,
        Box::new(move |cc| {
            theme::apply(&cc.egui_ctx);
            let (sender, inbox) = std::sync::mpsc::sync_channel(4);
            editor.inbox = Some(inbox);
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                    let Ok(message) = serde_json::from_str(&line) else {
                        break;
                    };
                    if sender.send(message).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
                drop(sender);
                ctx.request_repaint();
            });
            Ok(Box::new(editor))
        }),
    )
    .map_err(|e| anyhow::Error::msg(e.to_string()))
}

#[cfg(test)]
mod tests;
