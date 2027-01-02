//! 交付物与对话共用已回读的数据。方案、可玩预览、已采用版本的凭据不能互相替代。
use super::*;
use delivery_copy::{label as tr, round};

fn in_category(filter: usize, current: bool) -> bool {
    matches!((filter, current), (0, _) | (1, true) | (3, false))
}

impl Editor {
    fn pending_scene(&mut self) -> Option<bool> {
        if self.phone.local_project.is_some() {
            return None;
        }
        if let Some(m) = &mut self.model_candidate {
            return Some(!m.saved(&self.view));
        }
        self.range_candidate.as_ref().and_then(|r| {
            if r.present(&self.view) {
                Some(false)
            } else {
                r.current(&self.view).then_some(true)
            }
        })
    }

    pub(super) fn delivery_header(&mut self, ui: &mut Ui, panel: Rect) {
        let c = self.map_copy;
        let i = c.locale();
        let (x, y, w) = (panel.left(), panel.top(), panel.width());
        let id = self.active_pair_id();
        let item = id.and_then(|p| self.pair_item(p));
        let name = item.map_or(self.view.name.as_str(), |v| v.name.as_str());
        let saved = if self.phone.local_project.is_some() {
            format!("{}　/　{}", name, pc(c, 58))
        } else {
            format!(
                "{}　/　{}",
                name,
                self.play_versions()
                    .unwrap_or_else(|| format!("{} v{}", t(c, 6), self.view.head))
            )
        };
        let count = item.map_or(0, |v| {
            deliveries::plans(v).iter().filter(|r| r.current).count()
        }) + usize::from(
            self.phone.local_project.is_none()
                && id.is_some_and(|p| self.delivery_candidate(p).is_some()),
        ) + usize::from(self.pending_scene() == Some(true));
        fill(ui, rect(x, y, w, 130.), 0, WHITE);
        text(
            ui,
            rect(x + 48., y + 6., w - 166., 30.),
            t(c, 19),
            18.,
            true,
            INK,
        );
        text(
            ui,
            rect(x + 48., y + 33., w - 166., 24.),
            &saved,
            12.,
            false,
            MUTED,
        );
        let home = rect(x + w - 116., y + 8., 94., 48.);
        label(ui, home, tr(i, 7), 14., false, LINK, Align2::RIGHT_CENTER);
        if back(ui, rect(x + 2., y + 8., 44., 48.), c)
            || hit(ui, home, "delivery-home", tr(i, 7), true)
        {
            self.phone.dismiss_sheet();
        }
        let scale = (w - 28.) / 362.;
        for (index, (offset, width)) in [(0., 73.), (76., 100.), (179., 82.), (264., 94.)]
            .into_iter()
            .enumerate()
        {
            let tab = rect(x + 14. + offset * scale, y + 73., width * scale, 44.);
            let selected = self.phone.delivery_filter == index;
            if selected {
                fill(ui, tab, 9, Color32::from_rgb(234, 241, 255));
            }
            let name = if index == 1 && count > 0 {
                format!("{} {count}", tr(i, 1))
            } else {
                tr(i, index).to_owned()
            };
            center(
                ui,
                tab,
                &name,
                14.,
                selected,
                if selected { LINK } else { MUTED },
            );
            if hit(ui, tab, ("delivery-tab", index), &name, true) {
                self.phone.delivery_filter = index;
            }
        }
    }

    fn jump_to_request(&mut self, ui: &Ui, project: Uuid, request: Uuid) {
        if let Some(key) = self.pair_item(project).and_then(|v| {
            v.pair
                .play_page(request)
                .filter(|p| p.offset > 0 && p.matches(v))
        }) {
            // 只读取已核对原号所在的固定历史页，不重发请求或替换输入草稿。
            if self
                .phone
                .storage
                .as_mut()
                .is_some_and(|client| client.read_page(key))
            {
                self.phone.history_target = Some((key, request));
                self.phone.delivery_read_failed = false;
                self.phone.sheet = Sheet::History;
            } else {
                // 不吞掉忙碌或通道关闭的回执，保留当前列表和可重试入口。
                self.phone.delivery_read_failed = true;
            }
            ui.ctx().request_repaint();
            return;
        }
        self.phone.dismiss_sheet();
        // 下一帧以项目和原请求号定位，滚动位置不依赖语言、行高或历史记录的数组下标。
        self.phone.return_to_turn = Some((project, request));
        ui.ctx().request_repaint();
    }

    pub(super) fn delivery_list(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        let i = c.locale();
        let filter = self.phone.delivery_filter;
        let Some(id) = self.active_pair_id() else {
            paragraph(ui, tr(i, 10), 14., MUTED);
            return;
        };
        let links = if self.phone.local_project.is_some() {
            [None, None]
        } else {
            self.delivery_origins(id)
        };
        let item = self.pair_item(id);
        let rows = item.map(deliveries::plans).unwrap_or_default();
        let older = item.is_some_and(|v| v.pair.completed_turns > v.recent.len());
        let history = item.is_some_and(|v| !v.recent.is_empty());
        let origins = links.map(|request| {
            item.and_then(|v| {
                let req = request?;
                let local = v
                    .pair
                    .template
                    .as_ref()
                    .is_some_and(|t| t.project == id && t.intent.origin == req);
                (local || v.pair.play_page(req).is_some_and(|key| key.matches(v)))
                    .then_some((req, local))
            })
        });
        let mut shown = false;
        ui.spacing_mut().item_spacing.y = 12.;
        if self.phone.delivery_read_failed {
            paragraph(ui, flow(c, 22), 14., AMBER);
        }
        if self.phone.local_project.is_none() {
            // 候选与正式版分卡，回到原轮、试玩和工作流均以各自提案为准。
            for (index, origin) in origins.into_iter().enumerate() {
                let category = index + 1;
                if filter != 0 && filter != category {
                    continue;
                }
                let pending = index == 0;
                if (pending && self.delivery_candidate(id).is_none())
                    || (!pending && self.play_versions().is_none())
                {
                    continue;
                }
                shown = true;
                ui.push_id(("play-delivery", category), |ui| {
                    egui::Frame::NONE
                        .fill(WHITE)
                        .corner_radius(13)
                        .stroke(Stroke::new(
                            1.,
                            if pending {
                                Color32::from_rgb(184, 206, 246)
                            } else {
                                BORDER
                            },
                        ))
                        .inner_margin(16)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if pending {
                                let name = self.delivery_candidate(id).unwrap_or_default();
                                text_row(ui, &format!("{} · {}", name, tr(i, 8)), 16., true);
                            }
                            if !pending {
                                text_row(
                                    ui,
                                    &format!(
                                        "{} · {}",
                                        tr(i, 2),
                                        self.play_versions().unwrap_or_default()
                                    ),
                                    15.,
                                    true,
                                );
                            }
                            self.play_card_filtered(ui, id, category);
                            if let Some((req, local)) = origin {
                                if local {
                                    paragraph(ui, tr(i, 12), 13., MUTED);
                                }
                                if button_row(ui, "preview-original", tr(i, 4), false, true) {
                                    self.jump_to_request(ui, id, req);
                                }
                            }
                        });
                });
            }
            if let Some(pending) = self.pending_scene()
                && (filter == 0 || filter == if pending { 1 } else { 2 })
            {
                shown = true;
                if button_row(
                    ui,
                    "delivery-review",
                    t(c, if pending { 51 } else { 41 }),
                    true,
                    !self.busy,
                ) {
                    self.phone.dismiss_sheet();
                    self.phone_review(ui);
                }
            }
        }
        if older {
            paragraph(ui, tr(i, 13), 13., MUTED);
        }
        for row in rows.iter().filter(|r| in_category(filter, r.current)) {
            shown = true;
            ui.push_id(row.request, |ui| {
                let active = row.current;
                let height = if active { 182. } else { 130. };
                let (area, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                card(
                    ui,
                    area,
                    13,
                    if active {
                        Color32::from_rgb(184, 206, 246)
                    } else {
                        BORDER
                    },
                );
                let (x, y, w) = (area.left() + 17., area.top(), area.width() - 34.);
                text(
                    ui,
                    rect(x, y + 10., w - 90., 32.),
                    &row.title,
                    16.,
                    true,
                    INK,
                );
                label(
                    ui,
                    rect(x + w - 90., y + 10., 90., 32.),
                    tr(i, if active { 1 } else { 9 }),
                    13.,
                    false,
                    if active { AMBER } else { MUTED },
                    Align2::RIGHT_CENTER,
                );
                let meta = if active {
                    round(i, row.round)
                } else {
                    format!("{} · {}", round(i, row.round), row.summary)
                };
                text(ui, rect(x, y + 39., w, 30.), &meta, 13., false, MUTED);
                if active {
                    text(ui, rect(x, y + 71., w, 32.), &row.summary, 14., false, INK);
                }
                let width = 151_f32.min(w / 2.);
                let previous = rect(x, y + height - 62., w - width - 4., 46.);
                let review = rect(x + w - width, y + height - 62., width, 46.);
                text(ui, previous, &format!("{}　›", tr(i, 4)), 14., false, LINK);
                if hit(ui, previous, "return", tr(i, 4), true) {
                    self.jump_to_request(ui, id, row.request);
                }
                let inspect = if active {
                    button(ui, review, "review", tr(i, 5), true, true)
                } else {
                    label(
                        ui,
                        review,
                        &format!("{}　›", tr(i, 6)),
                        14.,
                        false,
                        LINK,
                        Align2::RIGHT_CENTER,
                    );
                    hit(ui, review, "inspect", tr(i, 6), true)
                };
                if inspect {
                    self.phone.pair.review = Some(row.request);
                    self.phone.sheet = Sheet::Plan;
                }
            });
        }
        if !shown {
            paragraph(ui, tr(i, 10), 14., MUTED);
        }
        if history && button_row(ui, "context", pc(c, 40), false, true) {
            self.phone.sheet = Sheet::Detail;
        }
        self.history_link(ui);
        if self.phone.local_project.is_none()
            && button_row(ui, "history", c.t("hTitle"), false, !self.busy)
        {
            self.open_versions();
            ui.close();
        }
    }
}

#[test]
fn a_plan_does_not_prove_adoption() {
    for current in [false, true] {
        assert!(in_category(0, current));
        assert_eq!(in_category(1, current), current);
        assert!(!in_category(2, current));
        assert_eq!(in_category(3, current), !current);
    }
}
