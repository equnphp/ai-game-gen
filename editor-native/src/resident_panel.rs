//! 游戏内的自由问答使用手机现有的单轮确认和原号回读。只在本局、本幕、同一对话位置提交台词。
use super::*;
use gameplay::{
    Frame,
    guide::Guide,
    resident::Life,
    social::{self, Status},
    social_copy::tr,
};

#[derive(Default)]
pub(super) struct Conversation {
    draft: String,
    pub(super) pending: Option<(Uuid, gameplay::Cursor)>,
    failed: bool,
}

pub(super) fn hud(ui: &Ui, scene: Rect, session: &Session, i: usize) {
    let Some((g, _, _)) = session.local_guide() else {
        return;
    };
    let Some(life) = &g.life else { return };
    let (Frame::Story(s), Frame::Platform(p)) = (session.frame(), session.active().1) else {
        return;
    };
    if scene.height() < 160. {
        return;
    }
    let top = scene.top() + 76.;
    let rep = s.social.as_ref().map_or(0, |v| v.reputation(&life.faction));
    let bond = s.social.as_ref().map_or(0, |v| v.affinity(g.chapter - 1));
    let duty = tr(i, social::phase(life, s.resident_tick(p.tick)));
    let line = if s.guide_open {
        format!(
            "{} · {} · {} {:+} · {} {:+}",
            life.faction,
            tr(i, social::standing(rep)),
            tr(i, "affinity"),
            bond,
            tr(i, "reputation"),
            rep
        )
    } else {
        if g.home() == s.scene {
            format!("{} · {} · {}", g.speaker, life.job, duty)
        } else {
            format!(
                "{} · {} · {}",
                g.speaker,
                life.job,
                gameplay::flow_copy::tr(i, "visiting")
            )
        }
    };
    let r = rect(scene.left() + 10., top, scene.width() - 20., 24.);
    card(ui, r, 8, LINE);
    center(ui, r.shrink(2.), &line, 12., true, LINK);
    if let Some(task) = session.resident_task()
        && (s.guide_open || task.status != Status::Offered)
    {
        let r = r.translate(vec2(0., 27.));
        card(ui, r, 8, LINE);
        let color = if task.status == Status::Done {
            GREEN
        } else {
            INK
        };
        center(ui, r.shrink(2.), &task.description(i), 12., true, color);
    }
}
pub(super) fn choices(
    ui: &Ui,
    scene: Rect,
    ctrl: Rect,
    session: &Session,
    g: &Guide,
    life: &Life,
    s: &gameplay::story::State,
    i: usize,
) -> (Pad, bool) {
    let line = s
        .guide_topic
        .and_then(|id| g.topics.get(usize::from(id)))
        .map_or(g.greeting.as_str(), |t| t.reply.as_str());
    speech(
        ui,
        scene,
        &format!(
            "{} · {} · {} {}",
            g.speaker,
            life.job,
            tr(i, "rival"),
            life.rival
        ),
        line,
    );
    let mut pad = Pad::default();
    let n = g.topics.len();
    let half = (ctrl.height() - 4.) * 0.5;
    let cell = |row: usize, col: usize, count: usize| {
        let step = (ctrl.width() + 6.) / count as f32;
        rect(
            ctrl.left() + col as f32 * step,
            ctrl.top() + row as f32 * (half + 4.),
            step - 6.,
            half,
        )
    };
    let seen = s
        .guide_read
        .get(&(g.chapter - 1))
        .copied()
        .unwrap_or_default();
    for (k, t) in g.topics.iter().enumerate() {
        let area = cell(0, k, n + 1);
        let title = if seen & (1 << k) != 0 {
            format!("✓ {}", t.label)
        } else {
            t.label.clone()
        };
        card(ui, area, 12, BORDER);
        center(
            ui,
            area.shrink(4.),
            &title,
            13.,
            true,
            if s.guide_topic == Some(k as u8) {
                GREEN
            } else {
                LINK
            },
        );
        if hit(ui, area, ("npc-topic", s.scene, k), &title, true) {
            pad.press = Some(k)
        }
    }
    let chat = button(ui, cell(0, n, n + 1), "npc-chat", tr(i, "chat"), true, true);
    let offer = session
        .resident_task()
        .is_some_and(|t| t.status == Status::Offered);
    if offer {
        if button(ui, cell(1, 0, 3), "npc-accept", tr(i, "accept"), true, true) {
            pad.press = Some(n + 1);
        }
        if button(
            ui,
            cell(1, 1, 3),
            "npc-decline",
            tr(i, "decline"),
            false,
            true,
        ) {
            pad.press = Some(n + 2);
        }
    }
    if button(
        ui,
        if offer { cell(1, 2, 3) } else { cell(1, 0, 1) },
        "npc-leave",
        gameplay::guide_copy::leave(i),
        false,
        true,
    ) {
        pad.press = Some(n)
    }
    if chat {
        (Pad::default(), true)
    } else {
        (pad, false)
    }
}

impl Editor {
    pub(in crate::window) fn resident_scope(&self, msg: &str) -> bool {
        let Some(p) = self.phone.playroom.panel.as_ref() else {
            return false;
        };
        let Some(c) = &p.conversation else {
            return false;
        };
        let Some(project) = self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
        else {
            return false;
        };
        if !self
            .view
            .branch_id
            .as_deref()
            .is_some_and(|b| p.book.matches_scope(project, b))
        {
            return false;
        }
        if let Some(v) = &p.preview
            && (self.view.branch_id.as_ref() != Some(&v.branch)
                || self
                    .view
                    .range_context
                    .as_ref()
                    .is_none_or(|t| t.0 != v.source)
                || project != v.project)
        {
            return false;
        }
        p.session.resident_prompt(c.draft.trim()).as_deref() == Some(msg)
    }
    pub(in crate::window) fn bind_resident_turn(&mut self, msg: &str, id: Uuid) {
        if self.resident_scope(msg)
            && let Some(p) = &mut self.phone.playroom.panel
            && let Some(c) = &mut p.conversation
        {
            c.pending = Some((id, p.session.cursor()));
            c.failed = false;
        }
    }
    pub(in crate::window) fn receive_resident(&mut self, id: Uuid, msg: &str, raw: &str) {
        if !self.resident_scope(msg) {
            return;
        }
        let Some(p) = &mut self.phone.playroom.panel else {
            return;
        };
        let Some(c) = &mut p.conversation else { return };
        let Some((original, expected)) = c.pending else {
            return;
        };
        if original != id || p.session.cursor() != expected {
            return;
        }
        let Frame::Story(s) = p.session.frame() else {
            return;
        };
        let action = gameplay::story::Action::Chat {
            scene: s.scene,
            question: c.draft.trim().to_owned(),
            answer: raw.trim().to_owned(),
        };
        c.failed = p
            .session
            .advance(&gameplay::Request {
                expected,
                action: gameplay::Action::Story(action),
            })
            .is_err();
        c.pending = None;
        if !c.failed {
            c.draft.clear();
        }
    }
    pub(super) fn show_resident_chat(&mut self, ui: &mut Ui) -> bool {
        let i = self.map_copy.locale();
        let Some(panel) = self.phone.playroom.panel.as_mut() else {
            return false;
        };
        let Some(c) = panel.conversation.as_mut() else {
            return false;
        };
        let Some((g, _, true)) = panel.session.local_guide() else {
            panel.conversation = None;
            return false;
        };
        let Frame::Story(s) = panel.session.frame() else {
            return false;
        };
        let busy = self.opencode_pending.is_some();
        let unknown = self.opencode_unconfirmed.is_some();
        let sheet = self.phone.sheet == Sheet::Confirm;
        if busy {
            ui.ctx().request_repaint_after(Duration::from_millis(100))
        } else if !unknown && c.pending.take().is_some() {
            c.failed = true;
        }
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(16.);
        let header = rect(a.left(), a.top(), a.width() - 84., 44.);
        text(
            ui,
            header,
            &format!("{}  ·  {}", g.speaker, tr(i, "chat")),
            17.,
            true,
            INK,
        );
        if button(
            ui,
            rect(a.right() - 80., a.top(), 80., 44.),
            "npc-back",
            tr(i, "back"),
            false,
            !sheet && !busy && c.pending.is_none(),
        ) {
            panel.conversation = None;
            ui.ctx().request_repaint();
            return true;
        }
        // 结果未知只能核对原号或显式结束。不释放本轮草稿、游标和请求标识，不自动重发。
        if unknown && !busy && c.pending.is_some() {
            let copy = self.map_copy;
            let r = rect(a.left(), a.top() + 64., a.width(), 38.);
            text(ui, r, t(copy, 24), 16., true, AMBER);
            text(ui, r.translate(vec2(0., 40.)), &c.draft, 14., false, INK);
            let query = button(
                ui,
                r.translate(vec2(0., 84.)),
                "npc-lookup",
                t(copy, 25),
                true,
                true,
            );
            text(
                ui,
                r.translate(vec2(0., 126.)),
                rt(copy, 13),
                13.,
                false,
                MUTED,
            );
            let close = button(
                ui,
                r.translate(vec2(0., 168.)),
                "npc-close",
                rt(copy, 12),
                false,
                true,
            );
            if query {
                self.check_original()
            } else if close {
                self.query_original(true)
            }
            return true;
        }
        let bottom = rect(a.left(), a.bottom() - 56., (a.width() - 86.).max(40.), 52.);
        // 聊天台词不决定玩法，固定显示引擎给出的真实目标和进度。
        let mut y = a.top() + 52.;
        if let Some(task) = panel.session.resident_task() {
            let bar = rect(a.left(), y, a.width(), 32.);
            card(ui, bar, 9, LINE);
            center(ui, bar.shrink(4.), &task.description(i), 14., true, LINK);
            y += 44.;
        }
        let history = rect(a.left(), y, a.width(), (bottom.top() - y - 38.).max(24.));
        let mut column = ui.new_child(
            UiBuilder::new()
                .max_rect(history)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        column.shrink_clip_rect(history);
        egui::ScrollArea::vertical()
            .id_salt(("npc-history", s.scene, g.chapter))
            .stick_to_bottom(true)
            .show(&mut column, |u| {
                u.set_width(history.width() - 8.);
                timeline::paragraph(u, &g.greeting, 15., INK);
                if let Some(social) = &s.social {
                    for (q, a) in social.memory(g.chapter - 1) {
                        u.add_space(12.);
                        timeline::bubble(u, q);
                        u.add_space(8.);
                        timeline::paragraph(u, a, 15., INK);
                    }
                }
            });
        let inactive = busy || unknown || sheet;
        card(ui, bottom, 12, BORDER);
        if !inactive {
            input(
                ui,
                bottom.shrink2(vec2(10., 12.)),
                "resident-input",
                &mut c.draft,
                tr(i, "hint"),
                false,
            );
        } else {
            text(ui, bottom.shrink(8.), &c.draft, 14., false, MUTED);
        }
        // 更正、遗忘和回放回执都只进入当前会话，不进入创作模型请求。
        let local = panel.session.resident_memory_request(c.draft.trim(),i);
        let prompt = panel.session.resident_prompt(c.draft.trim());
        let status = if busy {
            tr(i, "waiting")
        } else if unknown || c.failed {
            tr(i, "failed")
        } else if prompt.is_none() && local.is_none() && !c.draft.trim().is_empty() {
            label("暂不可用", i)
        } else {
            ""
        };
        let line = format!("{}   {}/120", status, c.draft.trim().chars().count());
        text(
            ui,
            rect(a.left(), bottom.top() - 32., a.width(), 26.),
            &line,
            13.,
            false,
            if c.failed || unknown { AMBER } else { MUTED },
        );
        let send = button(
            ui,
            rect(bottom.right() + 6., bottom.top(), 80., 52.),
            "npc-send",
            tr(i, if unknown { "retry" } else { "ask" }),
            true,
            !busy && !sheet && (unknown || local.is_some() || prompt.is_some()),
        );
        if send {
            c.failed = false;
        }
        if sheet {
            self.phone_sheet(ui);
        } else if send && unknown {
            self.check_original();
        } else if send && let Some(request)=local {
            c.failed=panel.session.advance(&request).is_err();
            if !c.failed { c.draft.clear(); }
            ui.ctx().request_repaint();
        } else if send
            && let Some(prompt) = prompt
            && let Some(id) = self.active_pair_id()
        {
            self.prepare_playable(id, prompt);
            ui.ctx().request_repaint();
        }
        true
    }
}
