//! 组件设置读取用户选择的本机归档，在工作线程校验固定的上游内容。
use crate::map_copy::Copy;
use eframe::egui::{self, Color32, RichText};
use gamegen_editor_native::opencode_archive::{self, ArchiveReceipt};
use std::{path::PathBuf, sync::mpsc};
#[cfg(all(windows, target_arch = "x86_64"))]
#[path = "component_install_panel.rs"]
mod installation;

#[derive(Default)]
pub struct Panel {
    #[cfg(all(windows, target_arch = "x86_64"))]
    install: installation::Panel,
    path: String,
    job: Option<mpsc::Receiver<Result<ArchiveReceipt, String>>>,
    result: Option<Result<ArchiveReceipt, String>>,
}
impl Panel {
    pub fn show(&mut self, ui: &mut egui::Ui, c: Copy, _projects: &std::path::Path) -> bool {
        if let Some(worker) = &self.job {
            match worker.try_recv() {
                Ok(result) => {
                    self.result = Some(result);
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.result = Some(Err("FILE_UNAVAILABLE".into()));
                    self.job = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            back = ui.button(c.t("aBack")).clicked();
            ui.separator();
            ui.strong(c.t("sComponents"));
        });
        ui.add_space(20.);
        ui.label(
            RichText::new("OpenCode")
                .size(23.)
                .strong()
                .color(Color32::from_rgb(23, 43, 77)),
        );
        ui.label(c.t("sDescription"));
        ui.add_space(12.);
        if self.job.is_none() {
            // 拖入归档只选择输入，校验由用户确认后启动。
            if let Some(path) =
                ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()))
            {
                self.path = path.display().to_string();
                self.result = None;
            }
        }
        egui::Frame::new()
            .fill(Color32::WHITE)
            .inner_margin(16)
            .corner_radius(12)
            .stroke(egui::Stroke::new(1., Color32::from_rgb(226, 233, 242)))
            .show(ui, |ui| {
                ui.label(c.t("sArchive"));
                ui.weak(format!(
                    "1.3.14 · {}",
                    gamegen_editor_native::core_host::TARGET
                ));
                if ui
                    .add_enabled(
                        self.job.is_none(),
                        crate::editor_text::field(
                            egui::TextEdit::singleline(&mut self.path).desired_width(560.),
                            false,
                        ),
                    )
                    .changed()
                {
                    self.result = None;
                }
                let path = PathBuf::from(&self.path);
                if ui
                    .add_enabled(
                        self.job.is_none() && path.is_absolute(),
                        egui::Button::new(c.t("sInspect")),
                    )
                    .clicked()
                {
                    self.result = None;
                    let (tx, rx) = mpsc::channel();
                    self.job = Some(rx);
                    let ctx = ui.ctx().clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(opencode_archive::preflight(&path));
                        ctx.request_repaint();
                    });
                }
                if self.job.is_some() {
                    ui.spinner();
                }
                if let Some(result) = &self.result {
                    match result {
                        Ok(receipt) => {
                            ui.add_space(8.);
                            ui.colored_label(Color32::from_rgb(22, 129, 107), c.t("sMatched"));
                            ui.label(receipt.archive_name);
                            ui.label(format!("{} · {} B", receipt.platform, receipt.bytes));
                            ui.monospace(receipt.sha256);
                            ui.label(&receipt.source);
                        }
                        Err(code) => {
                            ui.colored_label(
                                ui.visuals().error_fg_color,
                                c.t(match code.as_str() {
                                    "OPENCODE_ARCHIVE_HASH_MISMATCH" => "sHash",
                                    "OPENCODE_ARCHIVE_SIZE_MISMATCH" => "sSize",
                                    "OPENCODE_ARCHIVE_CHANGED" => "sChanged",
                                    "OPENCODE_ARCHIVE_PLATFORM_UNSUPPORTED" => "sUnsupported",
                                    _ => "sUnreadable",
                                }),
                            );
                            ui.weak(code);
                        }
                    }
                }
            });
        #[cfg(all(windows, target_arch = "x86_64"))]
        if let Some(root) = _projects.parent() {
            self.install.show(
                ui,
                c,
                root,
                &self.path,
                self.result.as_ref().is_some_and(|r| r.is_ok()),
            );
        }
        back
    }
}
