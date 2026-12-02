//! 在 APK 目标页管理设备的开发签名，项目表单只显示证书的公开指纹。
use crate::{android_entry, map_copy::Copy};
use eframe::egui;
use serde::Deserialize;
use std::time::{Duration, Instant};

#[derive(Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
enum Status {
    Absent,
    Pending,
    Ready {
        #[serde(rename = "certificateSha256")]
        fingerprint: String,
    },
    Error {
        code: String,
    },
}

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    confirming: bool,
    status: Option<Status>,
    poll: Option<Instant>,
}

impl Panel {
    pub(super) fn dismiss(&mut self) -> bool {
        if self.confirming {
            self.confirming = false;
        } else if self.open {
            *self = Self::default();
        } else {
            return false;
        }
        true
    }

    fn request(&mut self, create: bool) {
        // Java 在独立执行器查询或生成密钥。轮询只读取同一身份，绝不重发创建。
        let reply = android_entry::signing_identity(create)
            .ok()
            .filter(|s| s.len() <= 1024)
            .and_then(|s| serde_json::from_str::<Status>(&s).ok());
        self.status = Some(match reply {
            Some(Status::Ready { fingerprint })
                if fingerprint.strip_prefix("sha256:").is_some_and(|hex| {
                    hex.len() == 64
                        && hex
                            .bytes()
                            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                }) =>
            {
                Status::Ready { fingerprint }
            }
            Some(Status::Error { code })
                if !code.is_empty()
                    && code.len() <= 96
                    && code
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_') =>
            {
                Status::Error { code }
            }
            Some(s @ (Status::Absent | Status::Pending)) => s,
            _ => Status::Error {
                code: "ANDROID_SIGNING_UNAVAILABLE".into(),
            },
        });
        self.poll = matches!(self.status, Some(Status::Pending))
            .then(|| Instant::now() + Duration::from_millis(300));
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, c: Copy) {
        ui.separator();
        if ui.selectable_label(self.open, c.t("apkIdentity")).clicked() {
            if self.open {
                *self = Self::default();
            } else {
                self.open = true;
                self.request(false);
            }
        }
        if !self.open {
            return;
        }
        if let Some(next) = self.poll {
            if Instant::now() >= next {
                self.request(false);
            }
            if let Some(next) = self.poll {
                ui.ctx()
                    .request_repaint_after(next.saturating_duration_since(Instant::now()));
            }
        }
        match &self.status {
            Some(Status::Absent) => {
                ui.label(c.t("apkNoIdentity"));
                if self.confirming {
                    ui.label(c.t("apkKeyScope"));
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(c.t("apkCreateIdentity")).clicked() {
                            self.confirming = false;
                            self.request(true);
                            ui.ctx().request_repaint();
                        }
                        if ui.button(c.t("aCancel")).clicked() {
                            self.confirming = false;
                        }
                    });
                } else if ui.button(c.t("apkSetUp")).clicked() {
                    self.confirming = true;
                }
            }
            Some(Status::Ready { fingerprint }) => {
                ui.label(c.t("apkCert"));
                ui.add(
                    egui::Label::new(egui::RichText::new(fingerprint).monospace())
                        .wrap()
                        .selectable(true),
                );
            }
            Some(Status::Error { code }) => {
                ui.colored_label(ui.visuals().error_fg_color, c.t("apkKeyError"));
                ui.monospace(code);
                if ui.button(c.t("aReload")).clicked() {
                    self.request(false);
                    ui.ctx().request_repaint();
                }
            }
            _ => {
                ui.spinner();
            }
        }
    }
}
