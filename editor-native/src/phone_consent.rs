//! 发送前只读核对范围，不认领任务，不触发外发。真正发送仍走原宿主的授权检查。
use super::*;

pub(super) fn consent_lock(ui: &Ui, p: Pos2) {
    let points = (0..=16)
        .map(|i| {
            let a = i as f32 * std::f32::consts::PI / 16.;
            p + vec2(-7. * a.cos(), -7. * a.sin() - 6.)
        })
        .collect();
    let stroke = Stroke::new(1.9, LINK);
    ui.painter().add(Shape::line(points, stroke));
    for x in [-7., 7.] {
        path(ui, p, &[[x, -6.], [x, 0.]], 1.9, LINK);
    }
    ui.painter().rect_stroke(
        rect(p.x - 9., p.y, 18., 14.),
        0,
        stroke,
        egui::StrokeKind::Middle,
    );
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Route {
    Embedded,
    Invalid,
    Unconfirmed,
}

impl Editor {
    fn consent_route(&self, message: &str) -> Route {
        if message.trim().is_empty() {
            return Route::Unconfirmed;
        }
        if crate::opencode_agent::android::check_prompt(message).is_ok() {
            Route::Embedded
        } else {
            Route::Invalid
        }
    }

    pub(super) fn consent_body(&mut self, ui: &mut Ui, confirm: bool) {
        let c = self.map_copy;
        let s = |i| sheet_text(c, i);
        let message = self
            .phone
            .pending_text
            .as_deref()
            .unwrap_or_else(|| {
                if self.phone.composing {
                    &self.phone.first
                } else {
                    &self.phone.input
                }
            })
            .trim();
        let is_pair = self.phone.pair.target.is_some();
        let route = if is_pair {
            if self.phone.pair.grant.is_some() {
                Route::Embedded
            } else {
                Route::Unconfirmed
            }
        } else {
            self.consent_route(message)
        };
        let embedded = route == Route::Embedded;
        if confirm {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
        }
        let w = ui.available_width();
        let (intro, _) = ui.allocate_exact_size(vec2(w, 40.), Sense::hover());
        text(
            ui,
            rect(intro.left(), intro.top(), w, 22.),
            s(12),
            14.,
            false,
            INK,
        );
        let (panel, _) = ui.allocate_exact_size(vec2(w, 250.), Sense::hover());
        let r = panel.expand2(vec2(2., 0.));
        ui.painter().rect(
            r,
            12,
            Color32::from_rgb(245, 248, 253),
            Stroke::new(1., LINE),
            egui::StrokeKind::Middle,
        );
        let producing = crate::project_dialogue::production::requested(message);
        let resident = crate::gameplay::resident_chat::requested(message);
        let pairs =
            [
                // check_prompt 这里只检验发送范围，不能从内容超限推断模型未配置。
                (
                    s(1),
                    s(if embedded || (!is_pair && producing) {
                        5
                    } else {
                        13
                    }),
                ),
                (
                    s(2),
                    if resident {
                        crate::gameplay::social_copy::tr(c.locale(),"chat")
                    } else if producing {
                        rt(c, 5)
                    } else if is_pair && self.phone.pair.grant.as_ref().is_some_and(|p| !p.first) {
                        pc(c, 68)
                    } else {
                        s(6)
                    },
                ),
                (
                    t(c, 31),
                    if resident {
                        crate::gameplay::social_copy::SCOPE[c.locale()]
                    } else if producing {
                        rt(c, 14)
                    } else if is_pair
                        && self.phone.pair.grant.as_ref().is_some_and(|p| {
                            p.wire["items"].as_array().is_some_and(|a| !a.is_empty())
                        })
                    {
                        pc(
                            c,
                            if self.phone.pair.grant.as_ref().is_some_and(|p| p.earlier) {
                                74
                            } else {
                                55
                            },
                        )
                    } else {
                        s(7)
                    },
                ),
                (
                    s(3),
                    if producing {
                        pc(c, 34)
                    } else if is_pair
                        && self.phone.pair.grant.as_ref().is_some_and(|p| {
                            p.wire["items"].as_array().is_some_and(|a| !a.is_empty())
                        })
                    {
                        pc(c, 34)
                    } else if embedded {
                        s(8)
                    } else {
                        s(14)
                    },
                ),
                // 计费入口继续打开当前供应商的安全输入框，不触发模型请求。
                (s(4), if embedded {
                    ["Pay per use", "按量计费", "按量計費", "従量課金", "사용량별 과금", "Por uso", "À l’usage"][c.locale()]
                } else { s(14) }),
            ];
        for (i, (k, v)) in pairs.into_iter().enumerate() {
            let top = r.top() + if i == 4 { 194. } else { 2. + 45. * i as f32 };
            let key_width = if matches!(c.locale(), 1 | 2) {
                75.
            } else {
                102.
            };
            text(
                ui,
                rect(r.left() + 16., top, key_width, 45.),
                k,
                13.,
                false,
                MUTED,
            );
            let cell = rect(
                r.left() + key_width + 22.,
                top,
                r.width() - key_width - 40.,
                45.,
            );
            let sz = match i {
                3 => 13.,
                4 => 16.,
                _ => 14.,
            };
            let model = i == 4 && embedded && confirm;
            let ink = if i == 2 || model { LINK } else { INK };
            let value = if i == 2 || model {
                format!("{v}  ›")
            } else {
                v.to_owned()
            };
            let mut job =
                egui::text::LayoutJob::simple(value, font(sz, i == 0 || i == 4), ink, cell.width());
            job.halign = egui::Align::Max;
            job.wrap.max_rows = 2;
            let g = ui.painter().layout_job(job);
            ui.painter().galley(
                pos2(cell.right(), cell.center().y - g.size().y / 2.),
                g,
                ink,
            );
            if model && hit(ui, cell, "mobile-model", v, true) {
                // 仅打开系统口令输入框。用户仍须单独确认外发，不在设置时发起模型调用。
                crate::android_entry::open_mobile_settings();
            }
            if i == 2 && hit(ui, cell, "scope-text", v, true) {
                self.phone.expanded = !self.phone.expanded;
            }
        }
        rule(
            ui,
            rect(r.left() + 16., r.top() + 188., r.width() - 32., 0.),
        );
        ui.add_space(12.);
        if embedded {
            paragraph(ui, "DeepSeek V4.1 Flash · 261214", 14., INK);
        }
        let warning = match route {
            Route::Embedded => s(9),
            Route::Invalid if producing => pc(c, 29),
            Route::Invalid => s(20),
            Route::Unconfirmed => s(15),
        };
        let warning = if (is_pair || crate::project_dialogue::production::requested(message))
            && let Some(k) = self.phone.pair.error
        {
            pc(c, k)
        } else {
            warning
        };
        for (i, line) in [
            warning,
            t(c, 35),
            if self.phone.storage.as_ref().is_some_and(|s| s.idle()) {
                s(10)
            } else {
                s(22)
            },
        ]
        .into_iter()
        .enumerate()
        {
            let ink = if i > 0 {
                MUTED
            } else if embedded {
                INK
            } else {
                AMBER
            };
            let g = ui
                .painter()
                .layout(line.to_owned(), font(13., false), ink, w);
            let (row, _) =
                ui.allocate_exact_size(vec2(w, (g.size().y + 5.).max(25.)), Sense::hover());
            ui.painter()
                .galley(pos2(row.left(), row.center().y - g.size().y / 2.), g, ink);
        }
        let (more, _) = ui.allocate_exact_size(vec2(w, 49.), Sense::hover());
        let caption = if self.phone.expanded { t(c, 38) } else { s(11) };
        text(ui, more, &format!("{caption}  ›"), 13., false, LINK);
        if hit(ui, more, "expand-scope", caption, true) {
            self.phone.expanded = !self.phone.expanded;
        }
        if is_pair {
            let mut reset = None;
            if let Some(p) = &self.phone.pair.grant {
                if self
                    .pair_item(p.project)
                    .is_some_and(|i| i.recent.iter().any(|r| r.session == i.conversation))
                {
                    if button_row(
                        ui,
                        "toggle-history",
                        pc(c, if p.included { 49 } else { 55 }),
                        false,
                        true,
                    ) {
                        reset = Some((p.project, p.first, !p.included, false));
                    }
                    if p.included
                        && let Some(item) = self.pair_item(p.project)
                    {
                        let previous = crate::project_dialogue::pair::earlier_inputs(item);
                        if !previous.is_empty() {
                            paragraph(ui, rt(c, 7), 15., INK);
                            paragraph(ui, rt(c, 8), 13., MUTED);
                            for text in previous {
                                paragraph(ui, &text, 14., INK);
                            }
                            if button_row(
                                ui,
                                "earlier-inputs",
                                pc(c, if p.earlier { 73 } else { 72 }),
                                false,
                                true,
                            ) {
                                reset = Some((p.project, p.first, true, !p.earlier));
                            }
                        }
                    }
                }
                if self.phone.expanded {
                    paragraph(ui, pc(c, 33), 13., INK);
                    paragraph(
                        ui,
                        &crate::project_dialogue::pair::model_label(),
                        13.,
                        MUTED,
                    );
                    paragraph(ui, p.input(), 14., INK);
                    for item in p.wire["items"].as_array().into_iter().flatten() {
                        ui.separator();
                        paragraph(ui, item["text"].as_str().unwrap_or_default(), 13., MUTED);
                    }
                }
            }
            if let Some((id, first, include, earlier)) = reset {
                self.prepare_pair_scope(id, first, include, earlier);
            }
            return;
        }
        if self.phone.expanded {
            let detail = if embedded {
                s(21)
            } else if producing {
                pc(c, self.phone.pair.error.unwrap_or(29))
            } else {
                s(15)
            };
            paragraph(ui, detail, 13., MUTED);
            if resident {
                // 窄屏和长译文会在表格的两行内省略，详情不裁掉记忆与邻里近况。
                paragraph(ui, crate::gameplay::social_copy::SCOPE[c.locale()], 13., INK);
            }
            if embedded {
                paragraph(ui, &crate::project_dialogue::pair::model_label(), 13., INK);
            }
            if !message.is_empty() {
                ui.add_space(8.);
                bubble(ui, message);
            }
            ui.add_space(12.);
        }
    }
    pub(super) fn consent_actions(&mut self, ui: &mut Ui) {
        let c = self.map_copy;
        let w = ui.available_width();
        let message = self
            .phone
            .pending_text
            .as_deref()
            .unwrap_or_default()
            .trim();
        let is_pair = self.phone.pair.target.is_some();
        let route = if is_pair {
            if self.phone.pair.grant.is_some() {
                Route::Embedded
            } else {
                Route::Unconfirmed
            }
        } else {
            self.consent_route(message)
        };
        let embedded = route == Route::Embedded;
        let (actions, _) = ui.allocate_exact_size(vec2(w, 62.), Sense::hover());
        rule(ui, rect(actions.left() - 20., actions.top(), w + 40., 0.));
        let defer = rect(
            actions.left() - 2.,
            actions.top() + 16.,
            (w + 4.) * 136. / 354.,
            48.,
        );
        let send = rect(
            defer.right() + 10.,
            defer.top(),
            w - defer.width() - 6.,
            48.,
        );
        if is_pair {
            if button(ui, defer, "pair-defer", t(c, 32), false, true) {
                ui.close();
            }
            if button(
                ui,
                send,
                "pair-send",
                t(c, if embedded { 33 } else { 58 }),
                true,
                self.phone.storage.as_ref().is_some_and(Client::idle) && !self.busy,
            ) && self.authorize_pair()
            {
                ui.close();
            }
            return;
        }
        let production = crate::project_dialogue::production::requested(message);
        let enabled = embedded
            && (!production
                || (self.phone.pair.error.is_none()
                    && self.playable_scope(message)
                    && self.view.range_context.is_some()))
            && !self.view.read_only
            && self.phone.storage.as_ref().is_none_or(|s| s.idle())
            && self.view.project_id.is_some()
            && !self.busy
            && !message.is_empty()
            && self.opencode_pending.is_none()
            && self.opencode_unconfirmed.is_none();
        if button(
            ui,
            defer,
            "defer",
            if crate::gameplay::resident_chat::requested(message) {
                crate::gameplay::social_copy::tr(c.locale(),"back")
            } else if production { rt(c, 11) } else { t(c, 32) },
            false,
            true,
        ) {
            ui.close();
        }
        // 未核实授权时不得借确认按钮改走按量直连。
        if button(
            ui,
            send,
            "consent",
            t(c, if embedded { 33 } else { 58 }),
            true,
            enabled,
        ) {
            if let Some(msg) = self.phone.pending_text.take() {
                // 居民问答的草稿由试玩层持有，不能抹掉项目聊天里尚未发送的文字。
                let resident=crate::gameplay::resident_chat::requested(&msg);
                if !resident {self.phone.input.clear();}
                self.start_opencode_turn(msg);
                // 仅对本次已受理的发送清草稿，查旧回执绝不能清除新写的下一轮文字。
                if !resident && self.opencode_pending.is_some()
                    && let Some(id) = self
                        .view
                        .project_id
                        .as_deref()
                        .and_then(|p| Uuid::parse_str(p).ok())
                {
                    self.phone.edited(id, ui.ctx());
                }
            }
            ui.close();
        }
    }
}
