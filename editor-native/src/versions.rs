//! 修订历史与固定快照使用 Core 的两条独立游标。恢复始终产生新的工程修订。
use crate::{
    author_transaction,
    map_copy::Copy,
    project::{Action, Snapshot},
};
use eframe::egui;
use gamegen_editor_native::{core_host::CoreHost, request, request_with_id};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub enum Page {
    First,
    Older,
    MoreSnapshots,
}
#[derive(Clone, Default)]
pub struct History {
    project: String,
    head: String,
    transactions: Vec<Value>,
    snapshots: Vec<Value>,
    before: Option<String>,
    after: Option<String>,
}
impl History {
    pub fn load(&mut self, host: &mut CoreHost, id: &str, page: Page) -> Result<(), String> {
        let read = |host: &mut CoreHost, op: &str, p: Value| request(host, op, Some(id), None, p);
        let info = read(host, "project.read", json!({}))?;
        let head = info["headRevision"].as_str().ok_or("HISTORY_INVALID")?;
        let mut next = if matches!(page, Page::First) {
            Self {
                project: id.into(),
                head: head.into(),
                ..Self::default()
            }
        } else {
            if self.project != id || self.head != head {
                return Err("VERSION_MISMATCH".into());
            }
            self.clone()
        };
        if matches!(page, Page::First | Page::Older) {
            let mut params = json!({"limit":32});
            if let Some(cursor) = &next.before {
                params["beforeRevision"] = json!(cursor)
            } else if matches!(page, Page::Older) {
                return Ok(());
            }
            let data = read(host, "history.read", params)?;
            let rows = data["transactions"].as_array().ok_or("HISTORY_INVALID")?;
            let mut bound = next
                .before
                .as_deref()
                .map(str::parse::<u64>)
                .transpose()
                .map_err(|_| "HISTORY_INVALID")?;
            for row in rows {
                let n = row["revision"]
                    .as_str()
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or("HISTORY_INVALID")?;
                if row["transactionId"]
                    .as_str()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    .is_none()
                    || bound.is_some_and(|b| n >= b)
                {
                    return Err("HISTORY_INVALID".into());
                }
                bound = Some(n);
            }
            next.before = if rows.len() == 32 {
                bound.map(|n| n.to_string())
            } else {
                None
            };
            next.transactions.extend(rows.iter().cloned());
        }
        if matches!(page, Page::First | Page::MoreSnapshots) {
            let mut params = json!({"limit":32});
            if let Some(cursor) = &next.after {
                params["afterId"] = json!(cursor)
            } else if matches!(page, Page::MoreSnapshots) {
                return Ok(());
            }
            let data = read(host, "snapshot.list", params)?;
            let rows = data["snapshots"].as_array().ok_or("HISTORY_INVALID")?;
            let mut bound = next.after.as_deref();
            for row in rows {
                let id = row["snapshotId"].as_str().ok_or("HISTORY_INVALID")?;
                if Uuid::parse_str(id).is_err() || bound.is_some_and(|b| id <= b) {
                    return Err("HISTORY_INVALID".into());
                }
                bound = Some(id);
            }
            if let Some(cursor) = data["nextAfterId"].as_str()
                && (rows.is_empty() || Some(cursor) != bound)
            {
                return Err("HISTORY_INVALID".into());
            }
            next.after = data["nextAfterId"].as_str().map(str::to_owned);
            next.snapshots.extend(rows.iter().cloned());
        }
        if read(host, "project.read", json!({}))?["headRevision"] != head {
            return Err("VERSION_MISMATCH".into());
        }
        *self = next;
        Ok(())
    }
}
pub fn difference(
    host: &mut CoreHost,
    id: &str,
    head: &str,
    document: &str,
    snapshot: &str,
) -> Result<Value, String> {
    let live = request(
        host,
        "document.read",
        Some(id),
        None,
        json!({"documentId":document}),
    )?;
    if live["revision"] != head {
        return Err("VERSION_MISMATCH".into());
    }
    let before = match request(
        host,
        "document.read",
        Some(id),
        None,
        json!({"snapshotId":snapshot,"documentId":document}),
    ) {
        Ok(doc) => Some(doc),
        Err(e) if e == "NOT_FOUND" => None,
        Err(e) => return Err(e),
    };
    let old = before.as_ref().and_then(|d| d["body"].as_object());
    let current = live["body"].as_object().ok_or("HISTORY_INVALID")?;
    let fields: Vec<_> = current
        .keys()
        .chain(old.into_iter().flat_map(|o| o.keys()))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| old.and_then(|o| o.get(*k)) != current.get(*k))
        .collect();
    Ok(
        json!({"documentId":document,"snapshotId":snapshot,"head":head,"previousHash":before.as_ref().map(|d|&d["contentHash"]),"currentHash":live["contentHash"],"changedFields":fields}),
    )
}
pub fn restore(
    host: &mut CoreHost,
    project: &str,
    head: &str,
    snap: &str,
    id: Uuid,
) -> Result<String, String> {
    let op = "snapshot.restore";
    if let Some(revision) = author_transaction::lookup_for(host, project, id, op)? {
        return Ok(revision);
    }
    match request_with_id(
        host,
        id,
        op,
        Some(project),
        Some(head),
        json!({"snapshotId":snap}),
    )
    .and_then(|v| author_transaction::receipt(&v))
    {
        Ok(revision) => Ok(revision),
        Err(error) => author_transaction::lookup_for(host, project, id, op)?.ok_or(error),
    }
}
#[derive(Default)]
pub struct Panel {
    selected: String,
    confirm: bool,
    sent: Option<Uuid>,
    message: String,
    revision: String,
    reload: bool,
}
pub enum Intent {
    Stay,
    Back,
    Run(Action),
}
impl Panel {
    pub fn receive(&mut self, v: &Snapshot, result: &Result<String, String>) {
        if let Err(e) = result {
            self.message = e.clone();
            return;
        }
        self.message.clear();
        if let Some((id, r)) = &v.restore_receipt
            && self.sent == Some(*id)
        {
            self.revision = r.clone();
            self.confirm = false;
            self.sent = None;
            self.reload = true;
        }
    }
    pub fn show(&mut self, ui: &mut egui::Ui, c: Copy, v: &Snapshot, busy: bool) -> Intent {
        let mut intent = Intent::Stay;
        let h = &v.history;
        if self.reload && !busy {
            self.reload = false;
            return Intent::Run(Action::Versions(Page::First));
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!busy, egui::Button::new(c.t("aBack")))
                .clicked()
            {
                intent = Intent::Back;
            }
            ui.heading(c.t("hTitle"));
            if ui
                .add_enabled(!busy, egui::Button::new(c.t("aReload")))
                .clicked()
            {
                self.confirm = false;
                self.sent = None;
                intent = Intent::Run(Action::Versions(Page::First))
            }
        });
        if !self.message.is_empty() {
            ui.colored_label(ui.visuals().error_fg_color, &self.message);
        }
        if !self.revision.is_empty() {
            ui.label(format!("{} {}", c.t("aSaved"), self.revision));
        }
        if busy {
            ui.spinner();
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.strong(c.t("hTransactions"));
            for row in &h.transactions {
                ui.label(format!(
                    "r{}   {}   {}",
                    row["revision"].as_str().unwrap_or("?"),
                    row["kind"].as_str().unwrap_or("?"),
                    row["transactionId"].as_str().unwrap_or("")
                ));
            }
            if h.before.is_some()
                && ui
                    .add_enabled(!busy, egui::Button::new(c.t("hMore")))
                    .clicked()
            {
                intent = Intent::Run(Action::Versions(Page::Older))
            }
            ui.separator();
            ui.strong(c.t("hSnapshots"));
            let mut snapshots = h.snapshots.iter().collect::<Vec<_>>();
            snapshots.sort_by_key(|s| {
                std::cmp::Reverse(
                    s["revision"]
                        .as_str()
                        .and_then(|n| n.parse::<u64>().ok())
                        .unwrap_or(0),
                )
            });
            for row in snapshots {
                let id = row["snapshotId"].as_str().unwrap_or("");
                if ui
                    .add_enabled(
                        !busy,
                        egui::Button::selectable(
                            self.selected == id,
                            format!(
                                "r{}   {}   {id}",
                                row["revision"].as_str().unwrap_or("?"),
                                row["reason"].as_str().unwrap_or("")
                            ),
                        ),
                    )
                    .clicked()
                    && id != self.selected
                {
                    self.selected = id.into();
                    self.sent = None;
                    self.confirm = false;
                }
            }
            if h.after.is_some()
                && ui
                    .add_enabled(!busy, egui::Button::new(c.t("hMore")))
                    .clicked()
            {
                intent = Intent::Run(Action::Versions(Page::MoreSnapshots))
            }
            if !self.selected.is_empty()
                && h.snapshots.iter().any(|r| r["snapshotId"] == self.selected)
            {
                ui.separator();
                if let Some(doc) = v.selected.as_ref().and_then(|v| v["documentId"].as_str()) {
                    if ui
                        .add_enabled(!busy, egui::Button::new(c.t("hCompare")))
                        .clicked()
                    {
                        intent = Intent::Run(Action::CompareVersion {
                            project: h.project.clone(),
                            head: h.head.clone(),
                            document: doc.into(),
                            snapshot: self.selected.clone(),
                        })
                    }
                    if let Some(diff) = v.version_diff.as_ref().filter(|d| {
                        d["snapshotId"] == self.selected
                            && d["documentId"] == doc
                            && d["head"] == v.head
                    }) {
                        ui.weak(doc);
                        let fields = diff["changedFields"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>();
                        if fields.is_empty() {
                            ui.label(c.t("hSame"));
                        } else {
                            ui.label(format!("{}  {}", c.t("hChanged"), fields.join(", ")));
                        }
                        for key in ["previousHash", "currentHash"] {
                            if let Some(hash) = diff[key].as_str() {
                                ui.monospace(hash);
                            }
                        }
                    }
                }
                if ui
                    .add_enabled(
                        !busy && !v.read_only && !self.confirm,
                        egui::Button::new(c.t("hRestore")),
                    )
                    .clicked()
                {
                    self.confirm = true;
                }
                if self.confirm {
                    ui.label(format!(
                        "{}  r{} → {}",
                        c.t("hConfirm"),
                        h.head,
                        self.selected
                    ));
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(!busy && !v.read_only, egui::Button::new(c.t("aConfirm")))
                            .clicked()
                        {
                            intent = Intent::Run(Action::RestoreVersion {
                                project: h.project.clone(),
                                head: h.head.clone(),
                                snapshot: self.selected.clone(),
                                id: *self.sent.get_or_insert_with(Uuid::new_v4),
                            });
                        }
                        if ui
                            .add_enabled(!busy, egui::Button::new(c.t("aCancel")))
                            .clicked()
                        {
                            self.confirm = false;
                            self.sent = None;
                        }
                    });
                }
            }
        });
        intent
    }
}
