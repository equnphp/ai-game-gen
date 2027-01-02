//! Android 主对话画板。用可交互控件画真实工程，不嵌入整页图或示例会话。
use super::{Action, Editor};
use crate::project_dialogue::{Change, Client};
use crate::{map_copy::Copy as CopyBook, project::AuthoringMode, shell::Place};
use egui::{
    self, Align2, Color32, FontFamily, FontId, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder,
    pos2, vec2,
};
use std::collections::HashMap;
use uuid::Uuid;
#[path = "phone_context.rs"]
mod context;
#[path = "phone_flow_copy.rs"]
mod flow_copy;
#[path = "phone_local.rs"]
mod local;
#[path = "phone_pair_copy.rs"]
mod pair_copy;
#[path = "phone_runtime_copy.rs"]
mod runtime_copy;
fn rt(c: CopyBook, key: usize) -> &'static str {
    runtime_copy::RUNTIME[key][c.locale()]
}
#[path = "phone_pair.rs"]
mod pair_ui;
fn pc(c: CopyBook, key: usize) -> &'static str {
    pair_copy::PAIR[key][c.locale()]
}
fn flow(c: CopyBook, k: usize) -> &'static str {
    flow_copy::FLOW[k][c.locale()]
}

#[path = "phone_delivery_copy.rs"]
mod delivery_copy;
#[path = "phone_deliveries.rs"]
mod deliveries;
#[path = "phone_dialogue_copy.rs"]
mod copy;
#[path = "phone_sheet_copy.rs"]
mod sheet_copy;
fn sheet_text(c: CopyBook, key: usize) -> &'static str {
    sheet_copy::SHEET[key][c.locale()]
}
#[path = "play_recovery.rs"]
mod play_recovery;
#[path = "playroom.rs"]
pub(crate) mod playroom;
#[path = "phone_template.rs"]
mod template;
#[path = "phone_projects.rs"]
mod projects;
#[path = "phone_timeline.rs"]
mod timeline;

pub(super) const INK: Color32 = Color32::from_rgb(23, 43, 77);
const MUTED: Color32 = Color32::from_rgb(83, 105, 132);
const LINE: Color32 = Color32::from_rgb(226, 233, 242);
const BORDER: Color32 = Color32::from_rgb(212, 224, 238);
const BLUE: Color32 = Color32::from_rgb(34, 95, 210);
const LINK: Color32 = Color32::from_rgb(32, 90, 205);
const BG: Color32 = Color32::from_rgb(245, 247, 251);
const PALE: Color32 = Color32::from_rgb(234, 241, 255);
const GREEN: Color32 = Color32::from_rgb(19, 112, 94);
const AMBER: Color32 = Color32::from_rgb(135, 84, 16);
const WHITE: Color32 = Color32::WHITE;
const OFF: Color32 = Color32::from_rgb(238, 242, 247);

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Sheet {
    #[default]
    None,
    Menu,
    Templates,
    Privacy,
    Deliverables,
    Question,
    Confirm,
    Detail,
    History,
    Answer,
    Plan,
    Conflict,
}

#[derive(Default)]
pub(super) struct Phone {
    playroom: playroom::State,
    pub(super) composing: bool,
    pub(super) opening: bool,
    sheet: Sheet,
    delivery_filter: usize,
    delivery_read_failed: bool,
    // 跨页定位与主对话滚动独立，防止翻页时消费另一页的定位。
    history_target: Option<(crate::project_dialogue::history::Query, Uuid)>,
    // 以项目和原始请求号定位，列表变动不按行号滚到另一条消息。
    return_to_turn: Option<(Uuid, Uuid)>,
    mode: AuthoringMode,
    first: String,
    creating: bool,
    start_error: bool,
    storage: Option<Client>,
    pair: pair_ui::UiState,
    pub(super) local_project: Option<Uuid>,
    // 未获提交回执前的输入必须保留，与已经确认的投影分开。
    creating_local: bool,
    template_genre: Option<u8>,
    // 只在用户明确选择本地模板后，将本次首句草稿转为本地建档请求。
    creating_template: bool,
    first_changed: bool,
    edited: Option<Uuid>,
    // 缓存已提交的列表投影。远端请求与候选仍由原有宿主管理。
    drafts: HashMap<String, String>,
    // 列表只显示本进程实际见过的回复摘要，不从文件名推断项目内容。
    summaries: HashMap<String, String>,
    expanded: bool,
    pub(super) from_conversation: bool,
    changes: Option<context::Changes>,
    latest: Option<(Uuid, Uuid, Uuid, String)>,
    record_pending: bool,
    current: Option<String>,
    input: String,
    pending_text: Option<String>,
}
impl Phone {
    // 系统返回、下拉收起与暂不发送共用一个恢复路径，不能吞掉建项首句。
    fn dismiss_sheet(&mut self) {
        self.delivery_filter = 0;
        self.history_target = None;
        if self.sheet == Sheet::Confirm
            && let Some(msg) = self.pending_text.take()
        {
            if !crate::gameplay::resident_chat::requested(&msg) {
                self.input = msg;
            }
        }
        self.pair.target = None;
        self.pair.grant = None;
        self.pair.error = None;
        self.sheet = Sheet::None;
        self.expanded = false;
    }
    pub(super) fn back(&mut self) -> bool {
        if self.sheet == Sheet::None && self.playroom.back() {
            return true;
        }
        if self.sheet != Sheet::None {
            self.dismiss_sheet();
            return true;
        }
        if self.local_project.is_some() {
            if self.can_leave() {
                self.edited = None;
                self.local_project = None;
                self.pair = Default::default();
                self.input.clear();
            }
            return true;
        }
        if self.creating_local {
            return true;
        }
        if self.composing && !self.creating {
            self.composing = false;
            return true;
        }
        false
    }
    pub(super) fn observe(&mut self, a: &crate::project::Snapshot, b: &crate::project::Snapshot) {
        // 只有同项目、分支和场景的两次 Core 回读可比较，不把版本变化说成用户手改。
        if a.project_id.is_none()
            || a.project_id != b.project_id
            || a.branch_id.is_none()
            || a.branch_id != b.branch_id
        {
            self.playroom = Default::default();
            self.history_target = None;
            self.return_to_turn = None;
            self.delivery_filter = 0;
            if a.project_id != b.project_id {
                self.latest = None;
                self.record_pending = false;
            }
            self.changes = None;
            return;
        }
        if a.head == b.head {
            return;
        }
        self.changes = a
            .selected
            .as_ref()
            .zip(b.selected.as_ref())
            .and_then(|(before, after)| {
                let key = before["id"]
                    .as_str()
                    .or_else(|| before["documentId"].as_str())?;
                if after["id"]
                    .as_str()
                    .or_else(|| after["documentId"].as_str())
                    != Some(key)
                {
                    return None;
                }
                context::compare(&before["body"], &after["body"])
                    .ok()
                    .filter(|v| v.total > 0)
            });
    }
    // 原号查询已核验后才允许展示和保存。查询号本身不能作为一个新轮次。
    pub(in crate::window) fn readback(
        &mut self,
        project: Uuid,
        request: Uuid,
        local: Uuid,
        hash: String,
    ) {
        self.latest = Some((project, request, local, hash));
        self.record_pending = true;
    }
    pub(in crate::window) fn submitting(&mut self) {
        // 仍可查看上一份已校验的试玩。新请求失败或取消不能撤掉候选，切工程由 observe 清场。
        self.latest = None;
        self.record_pending = false;
    }
    pub(super) fn received(&mut self, ok: bool, id: Option<&str>) {
        if self.creating {
            self.creating = false;
            self.start_error = !ok || id.is_none();
            if !self.start_error {
                self.composing = false;
                self.opening = true;
                self.pending_text = Some(std::mem::take(&mut self.first));
                self.sheet = Sheet::Confirm;
            }
        }
        if !ok {
            self.opening = false
        }
        if self.current.as_deref() != id {
            if let Some(old) = self.current.take() {
                self.dismiss_sheet();
                self.from_conversation = false;
                if !self.input.trim().is_empty() {
                    self.drafts.insert(old, std::mem::take(&mut self.input));
                }
                self.pending_text = None;
                self.sheet = Sheet::None;
            }
            // 前一个工程尚未保存的标记不能给后一个工程排写入。
            self.edited = None;
            self.pair = Default::default();
            self.current = id.map(str::to_owned);
            self.input = id
                .and_then(|key| self.drafts.remove(key))
                .unwrap_or_default();
        }
    }
}
fn t(c: CopyBook, key: usize) -> &'static str {
    copy::COPY[key][c.locale()]
}
fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}
fn fill(ui: &Ui, r: Rect, radius: u8, color: Color32) {
    ui.painter().rect_filled(r, radius, color);
}
fn card(ui: &Ui, r: Rect, radius: u8, border: Color32) {
    ui.painter().rect(
        r,
        radius,
        WHITE,
        Stroke::new(1., border),
        egui::StrokeKind::Middle,
    );
}
fn path(ui: &Ui, origin: Pos2, points: &[[f32; 2]], width: f32, color: Color32) {
    ui.painter().add(Shape::line(
        points.iter().map(|v| origin + vec2(v[0], v[1])).collect(),
        Stroke::new(width, color),
    ));
}
fn rule(ui: &Ui, r: Rect) {
    ui.painter()
        .line_segment([r.min, r.max], Stroke::new(1., LINE));
}
fn font(size: f32, bold: bool) -> FontId {
    FontId::new(
        size,
        FontFamily::Name(if bold {
            "phone-bold".into()
        } else {
            "phone-body".into()
        }),
    )
}
fn label(ui: &Ui, r: Rect, s: &str, sz: f32, bold: bool, color: Color32, align: Align2) {
    let p = ui.painter().with_clip_rect(r.expand(1.));
    let mut id = font(sz, bold);
    let mut g = p.layout_no_wrap(s.to_owned(), id.clone(), color);
    if g.size().x > r.width() {
        id.size = (sz * r.width() / g.size().x).clamp(sz.min(11.), sz);
        g = p.layout_no_wrap(s.to_owned(), id.clone(), color);
        if g.size().x > r.width() {
            let mut a = egui::text::LayoutJob::simple_singleline(s.to_owned(), id, color);
            a.wrap.max_rows = 1;
            a.wrap.max_width = r.width();
            a.wrap.break_anywhere = true;
            g = p.layout_job(a);
        }
    }
    p.galley(align.align_size_within_rect(g.size(), r).min, g, color);
}
fn text(ui: &Ui, r: Rect, s: &str, sz: f32, bold: bool, color: Color32) {
    label(ui, r, s, sz, bold, color, Align2::LEFT_CENTER);
}
fn center(ui: &Ui, r: Rect, s: &str, sz: f32, bold: bool, color: Color32) {
    label(ui, r, s, sz, bold, color, Align2::CENTER_CENTER);
}
fn hit(
    ui: &Ui,
    r: Rect,
    key: impl std::hash::Hash + std::fmt::Debug,
    s: &str,
    enabled: bool,
) -> bool {
    let response = ui.interact(
        r,
        ui.make_persistent_id(key),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, s));
    enabled && response.clicked()
}
fn button(ui: &Ui, r: Rect, id: &str, s: &str, primary: bool, enabled: bool) -> bool {
    if !enabled {
        fill(ui, r, 10, OFF)
    } else if primary {
        fill(ui, r, 10, BLUE)
    } else {
        card(ui, r, 10, BORDER)
    }
    center(
        ui,
        r,
        s,
        14.,
        primary,
        if !enabled {
            MUTED
        } else if primary {
            WHITE
        } else {
            LINK
        },
    );
    hit(ui, r, id, s, enabled)
}
fn tile(ui: &Ui, r: Rect, k: usize) {
    let (bg, fg) = [
        (PALE, BLUE),
        (Color32::from_rgb(232, 247, 243), GREEN),
        (
            Color32::from_rgb(242, 238, 255),
            Color32::from_rgb(105, 82, 188),
        ),
        (OFF, MUTED),
    ][k % 4];
    fill(ui, r, 11, bg);
    let p = r.center();
    match k % 4 {
        0 => cube(ui, p, 11., fg),
        1 => layers(ui, p, 12., fg),
        2 => {
            path(
                ui,
                p,
                &[
                    [-10., -5.],
                    [-2., -10.],
                    [10., -5.],
                    [10., 8.],
                    [-2., 3.],
                    [-10., 8.],
                    [-10., -5.],
                ],
                1.7,
                fg,
            );
            path(ui, p, &[[-2., -10.], [-2., 3.]], 1.7, fg);
        }
        _ => {
            path(
                ui,
                p,
                &[
                    [-11., -7.],
                    [-3., -7.],
                    [0., -4.],
                    [11., -4.],
                    [11., 9.],
                    [-11., 9.],
                    [-11., -7.],
                ],
                1.7,
                fg,
            );
            path(ui, p, &[[-11., -1.], [11., -1.]], 1.7, fg);
        }
    }
}
fn cube(ui: &Ui, p: Pos2, d: f32, fg: Color32) {
    let a = d * 0.55;
    path(
        ui,
        p,
        &[
            [-d, -a],
            [0., -d],
            [d, -a],
            [d, a],
            [0., d],
            [-d, a],
            [-d, -a],
            [0., 0.],
            [d, -a],
        ],
        1.65,
        fg,
    );
    path(ui, p, &[[0., 0.], [0., d]], 1.65, fg);
}
fn layers(ui: &Ui, p: Pos2, d: f32, c: Color32) {
    let a = d / 2.;
    path(
        ui,
        p,
        &[[-d, -a], [0., -d], [d, -a], [0., 0.], [-d, -a]],
        1.6,
        c,
    );
    for y in [0., a] {
        path(ui, p, &[[-d, y], [0., y + a], [d, y]], 1.6, c);
    }
}
fn logo(ui: &Ui, r: Rect) {
    fill(ui, r, (r.width() * 0.3) as u8, BLUE);
    cube(ui, r.center(), r.width() * 0.30, WHITE);
}
fn lock(ui: &Ui, p: Pos2) {
    let l = (0..=12)
        .map(|i| {
            let a = (i as f32) * std::f32::consts::PI / 12.;
            p + vec2(-4.6 * a.cos(), -2. - 4.6 * a.sin())
        })
        .collect();
    ui.painter().add(Shape::line(l, Stroke::new(1.5, MUTED)));
    ui.painter().rect_stroke(
        rect(p.x - 6., p.y - 2., 12., 9.),
        1,
        Stroke::new(1.45, MUTED),
        egui::StrokeKind::Middle,
    );
}
fn back(ui: &Ui, r: Rect, c: CopyBook) -> bool {
    path(ui, r.center(), &[[4., -9.], [-5., 0.], [4., 9.]], 2., INK);
    hit(ui, r, "back", t(c, 53), true)
}
fn input(
    ui: &mut Ui,
    r: Rect,
    id: &'static str,
    value: &mut String,
    hint: &str,
    multi: bool,
) -> egui::Response {
    let mut u = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    u.shrink_clip_rect(r);
    // 编辑、光标命中和绘制采用同一行高。首句限定阅读宽度，软换行不写入原文。
    let mut layouter = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
        let width = if r.height() > 60. {
            width.min(277.)
        } else {
            width
        };
        let mut job =
            egui::text::LayoutJob::simple(text.as_str().to_owned(), font(15., false), INK, width);
        if let Some(run) = job.sections.first_mut() {
            run.format.line_height = Some(27.);
        }
        ui.fonts_mut(|f| f.layout_job(job))
    };
    let ed = if multi {
        egui::TextEdit::multiline(value).layouter(&mut layouter)
    } else {
        egui::TextEdit::singleline(value)
    };
    // 即使全部输入四字节字符也不超出对话库单条 64 KiB 上限。
    let ed = ed
        .char_limit(16_384)
        .desired_width(r.width())
        .font(font(if multi { 15. } else { 13. }, false))
        .desired_rows(1)
        .frame(egui::Frame::NONE)
        .margin(egui::Margin::ZERO)
        .text_color(INK)
        .hint_text(egui::RichText::new(hint).color(MUTED));
    if multi {
        egui::ScrollArea::vertical()
            .id_salt(id)
            .max_height(r.height())
            .auto_shrink([false, false])
            .show(&mut u, |ui| {
                ui.add_sized(r.size(), crate::editor_text::field(ed, true))
            })
            .inner
    } else {
        u.add_sized(r.size(), crate::editor_text::field(ed, false))
    }
}
fn composer(
    ui: &mut Ui,
    r: Rect,
    c: CopyBook,
    draft: &mut String,
    new: bool,
    enabled: bool,
    queue: bool,
    editable: bool,
) -> (bool, bool) {
    card(ui, r, 16, BORDER);
    let line = r.bottom() - 71.;
    let field = rect(
        r.left() + 16.,
        r.top() + if new { 16. } else { 19. },
        r.width() - 32.,
        (line - r.top() - if new { 20. } else { 21. }).max(27.),
    );
    let output = ui
        .add_enabled_ui(editable, |ui| {
            input(
                ui,
                field,
                "message",
                draft,
                t(c, if new { 10 } else { 20 }),
                true,
            )
        })
        .inner;
    if output.has_focus() || !draft.is_empty() {
        ui.painter().rect_stroke(
            r,
            16,
            Stroke::new(1.6, Color32::from_rgb(140, 178, 243)),
            egui::StrokeKind::Middle,
        );
    }
    if new {
        rule(ui, rect(field.left(), line, field.width(), 0.));
    }
    let p = pos2(r.left() + if new { 36. } else { 33. }, line + 34.);
    ui.painter().circle_stroke(p, 12., Stroke::new(1.6, MUTED));
    path(ui, p, &[[-7., 0.], [7., 0.]], 1.6, MUTED);
    path(ui, p, &[[0., -7.], [0., 7.]], 1.6, MUTED);
    let can = enabled && !draft.trim().is_empty();
    let compact = !new && !can;
    let caption = if queue { flow(c, 0) } else { t(c, 18) };
    let sw = if queue {
        114.
    } else if compact {
        80.
    } else {
        97.
    };
    let send = rect(r.right() - 16. - sw, line + 12., sw, 44.);
    let privacy = rect(
        r.left() + 14.,
        line + 12.,
        send.left() - r.left() - 24.,
        44.,
    );
    text(
        ui,
        rect(
            privacy.left() + if new { 54. } else { 50. },
            privacy.top(),
            privacy.width() - 70.,
            44.,
        ),
        t(c, 17),
        13.,
        false,
        MUTED,
    );
    let dx = (ui
        .painter()
        .layout_no_wrap(t(c, 17).to_string(), font(13., false), MUTED)
        .size()
        .x
        + 64.)
        .min(privacy.width() - 12.);
    path(
        ui,
        pos2(privacy.left() + dx, privacy.center().y),
        &[[0., -2.], [5., 3.], [10., -2.]],
        1.4,
        MUTED,
    );
    if queue {
        return (
            hit(ui, privacy, "privacy", t(c, 17), true),
            button(ui, send, "queue", caption, true, can),
        );
    }
    if compact {
        fill(ui, send, 9, Color32::from_rgb(237, 241, 246));
        center(
            ui,
            send,
            caption,
            14.,
            false,
            Color32::from_rgb(99, 116, 139),
        );
        return (hit(ui, privacy, "privacy", t(c, 17), true), false);
    }
    fill(ui, send, 10, if can { BLUE } else { OFF });
    let tint = if can { WHITE } else { MUTED };
    center(
        ui,
        send.shrink2(vec2(7., 0.)).translate(vec2(
            if matches!(c.locale(), 1 | 2) {
                -18.5
            } else {
                -10.
            },
            0.,
        )),
        caption,
        14.,
        true,
        tint,
    );
    let p = pos2(send.right() - 26., send.center().y);
    path(ui, p, &[[0., 8.], [0., -8.]], 2., tint);
    path(ui, p, &[[-7., -1.], [0., -8.], [7., -1.]], 2., tint);
    (
        hit(ui, privacy, "privacy", t(c, 17), true),
        hit(ui, send, "send", caption, can),
    )
}

#[cfg(test)]
#[path = "phone_dialogue_tests.rs"]
mod tests;
