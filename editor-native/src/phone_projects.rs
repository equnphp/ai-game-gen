//! 项目列表与首句。打开旧项目时只读 Core 提供的名称、版本和时间，不臆造对话或许可。
use super::*;

fn modified_label(c: CopyBook, m: std::time::SystemTime) -> Option<String> {
    fn local(t: std::time::SystemTime) -> Option<libc::tm> {
        let seconds: libc::time_t = t
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs()
            .try_into()
            .ok()?;
        let mut result = std::mem::MaybeUninit::uninit();
        // localtime_r 写入调用者的 tm；失败时不读取未初始化内存。
        unsafe {
            if libc::localtime_r(&seconds, result.as_mut_ptr()).is_null() {
                return None;
            }
            Some(result.assume_init())
        }
    }
    let t = local(m)?;
    let now = local(std::time::SystemTime::now())?;
    if (t.tm_year, t.tm_yday) == (now.tm_year, now.tm_yday) {
        return Some(format!("{:02}:{:02}", t.tm_hour, t.tm_min));
    }
    let previous = t.tm_year == now.tm_year && t.tm_yday + 1 == now.tm_yday
        || t.tm_year + 1 == now.tm_year && now.tm_yday == 0 && t.tm_mon == 11 && t.tm_mday == 31;
    if previous {
        Some(sheet_text(c, 17).into())
    } else {
        Some(format!("{:02}/{:02}", t.tm_mon + 1, t.tm_mday))
    }
}

fn intro(ui: &Ui, at: Pos2) {
    let p = ui.painter();
    p.circle_filled(at, 59., Color32::from_rgb(233, 241, 255));
    p.circle_filled(at, 48., Color32::from_rgb(220, 234, 255));
    fill(
        ui,
        Rect::from_min_size(at - vec2(28., 21.), vec2(55., 38.)),
        6,
        BLUE,
    );
    p.add(Shape::convex_polygon(
        vec![
            at + vec2(-12., 15.),
            at + vec2(-12., 27.),
            at + vec2(4., 15.),
        ],
        BLUE,
        Stroke::NONE,
    ));
    path(ui, at, &[[-14., -7.], [12., -7.]], 3.2, WHITE);
    path(ui, at, &[[-14., 3.], [3., 3.]], 3.2, WHITE);
    for (x, y) in [(-14., -7.), (12., -7.), (-14., 3.), (3., 3.)] {
        p.circle_filled(at + vec2(x, y), 1.6, WHITE);
    }
    p.circle_filled(at + vec2(-44., -22.), 3., Color32::from_rgb(145, 182, 255));
    p.circle_filled(at + vec2(38., 30.), 4., Color32::from_rgb(148, 182, 251));
    let star = at + vec2(30., -29.5);
    let points = [
        [0., -13.5],
        [3.5, -3.5],
        [13.5, 0.],
        [3.5, 3.5],
        [0., 13.5],
        [-3.5, 3.5],
        [-13.5, 0.],
        [-3.5, -3.5],
        [0., -13.5],
    ];
    // 凹形星芒用三角扇填充，四个尖角共用外描边。
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(star, Color32::from_rgb(81, 135, 239));
    for [x, y] in &points[..8] {
        mesh.colored_vertex(star + vec2(*x, *y), Color32::from_rgb(81, 135, 239));
    }
    for i in 0..8 {
        mesh.add_triangle(0, i + 1, (i + 1) % 8 + 1);
    }
    p.add(Shape::mesh(mesh));
    path(ui, star, &points, 2., BG);
}
pub(super) fn project_name(prompt: &str, default: &str) -> String {
    let raw = prompt
        .split_once('《')
        .and_then(|(_, s)| s.split_once('》'))
        .map_or(prompt, |(s, _)| s);
    let name = raw
        .trim()
        .chars()
        .take_while(|ch| !ch.is_control() && !"<>:/\\|?*\"，。".contains(*ch))
        .take(24)
        .collect::<String>();
    if name.trim().is_empty() {
        default.to_string()
    } else {
        name.trim().to_string()
    }
}
pub(super) fn initial_mode(prompt: &str) -> Option<AuthoringMode> {
    let p = prompt.to_ascii_lowercase();
    if p.contains("2.5d") || p.contains("等距") {
        Some(AuthoringMode::Isometric)
    } else if p.contains("三维") || p.contains("3d") || p.contains("fps") {
        Some(AuthoringMode::ThreeDimensional)
    } else if p.contains("2d") || p.contains("二维") {
        Some(AuthoringMode::Flat)
    } else {
        None
    }
}

impl Editor {
    pub(in crate::window) fn phone_projects(&mut self, ui: &mut Ui) {
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(BG))
            .show(ui, |ui| {
                let r = ui.max_rect();
                if self.phone.composing {
                    self.first_message(ui, r);
                } else {
                    self.project_rows(ui, r);
                }
                self.phone_sheet(ui);
            });
    }
    fn project_rows(&mut self, ui: &mut Ui, r: Rect) {
        let c = self.map_copy;
        let w = r.width();
        let x = r.left();
        let y = r.top();
        fill(ui, rect(x, y, w, 64.), 0, WHITE);
        logo(ui, rect(x + 16., y + 14., 33., 33.));
        let bw = if matches!(c.locale(), 1 | 2) {
            104.
        } else {
            (w * 0.4).min(174.)
        };
        text(
            ui,
            rect(x + 59., y + 10., w - bw - 80., 40.),
            "GameGen",
            21.,
            true,
            INK,
        );
        let create = rect(r.right() - 16. - bw, y + 8., bw, 44.);
        fill(ui, create, 10, BLUE);
        let plus = pos2(create.left() + 24., create.center().y);
        path(ui, plus, &[[-7., 0.], [7., 0.]], 2., WHITE);
        path(ui, plus, &[[0., -7.], [0., 7.]], 2., WHITE);
        center(
            ui,
            rect(create.left() + 36., create.top(), bw - 44., 44.),
            t(c, 0),
            14.,
            true,
            WHITE,
        );
        if hit(ui, create, "new", t(c, 0), !self.busy) {
            self.phone.composing = true;
            self.phone.start_error = false;
        }
        if hit(
            ui,
            rect(x + 8., y + 4., w - bw - 30., 52.),
            "options",
            c.t("pPreferences"),
            true,
        ) {
            self.phone.sheet = Sheet::Menu;
        }
        rule(ui, rect(x, y + 64., w, 0.));
        let search = rect(x + 12., y + 78., w - 24., 44.);
        card(ui, search, 10, BORDER);
        ui.painter()
            .circle_stroke(pos2(x + 35., y + 98.), 7., Stroke::new(1.6, MUTED));
        path(ui, search.min, &[[28., 25.], [34., 31.]], 1.6, MUTED);
        input(
            ui,
            rect(x + 58., y + 91., w - 86., 22.),
            "search",
            &mut self.search_projects,
            t(c, 1),
            false,
        );
        text(
            ui,
            rect(x + 18., y + 143., w * 0.42, 30.),
            t(c, 2),
            19.,
            true,
            INK,
        );
        let more = rect(x + w * 0.47, y + 136., w * 0.53 - 21., 44.);
        label(ui, more, t(c, 3), 13., false, LINK, Align2::RIGHT_CENTER);
        if hit(ui, more, "older", t(c, 3), !self.busy) {
            self.home_details = true;
        }
        let query = self.search_projects.trim().to_lowercase();
        let mut all = self.view.projects.clone();
        if let Some(client) = &self.phone.storage {
            for item in client.index.items.values() {
                let id = item.project.to_string();
                let modified = std::time::UNIX_EPOCH
                    .checked_add(std::time::Duration::from_millis(item.modified.max(0) as u64));
                if let Some(row) = all
                    .iter_mut()
                    .find(|v| v.project_id.as_deref() == Some(&id))
                {
                    if item.shell
                        && (item.pair.intent.is_none()
                            || row.directory != format!("{id}.ggproject"))
                    {
                        row.issue = Some("DIALOGUE_SCOPE".into());
                    }
                    if !item.draft.is_empty()
                        || !item.recent.is_empty()
                        || item.pair.pending.is_some()
                        || !item.queue.is_empty()
                    {
                        row.modified = row.modified.max(modified);
                    }
                } else if item.shell {
                    all.push(crate::project::ProjectCard {
                        project_id: Some(id),
                        title: item.name.clone(),
                        directory: String::new(),
                        revision: None,
                        issue: None,
                        modified,
                    });
                }
            }
        }
        let mut rows: Vec<_> = all
            .iter()
            .filter(|p| query.is_empty() || p.title.to_lowercase().contains(&query))
            .collect();
        rows.sort_by(|a, b| b.modified.cmp(&a.modified).then(a.title.cmp(&b.title)));
        let mut selected = None;
        let mut local = None;
        let mut more_projects = false;
        let room = r.height() > 340.;
        let panel = rect(
            x,
            y + 180.,
            w,
            (r.height() - 180. - if room { 68. } else { 0. }).max(1.),
        );
        let mut body = ui.new_child(UiBuilder::new().max_rect(panel));
        body.shrink_clip_rect(panel);
        body.spacing_mut().item_spacing.y = 0.;
        egui::ScrollArea::vertical()
            .id_salt(("project-list", &query))
            .show(&mut body, |ui| {
                ui.set_width(w);
                ui.add_space(10.);
                if rows.is_empty() {
                    let msg = if !self.available {
                        c.t("pService")
                    } else if query.is_empty() {
                        t(c, 10)
                    } else {
                        t(c, 9)
                    };
                    let (box_r, _) = ui.allocate_exact_size(vec2(w, 92.), Sense::hover());
                    center(ui, box_r.shrink(10.), msg, 15., false, MUTED);
                }
                for (i, row) in rows.iter().enumerate() {
                    if i == 2 {
                        let (head, _) = ui.allocate_exact_size(vec2(w, 53.), Sense::hover());
                        text(ui, head.shrink2(vec2(18., 0.)), t(c, 8), 13., true, MUTED);
                    }
                    let id = row.project_id.as_deref();
                    let draft = id.and_then(|id| self.phone.drafts.get(id));
                    let summary = id.and_then(|id| self.phone.summaries.get(id));
                    let question = id
                        .and_then(|s| Uuid::parse_str(s).ok())
                        .and_then(|key| self.pair_item(key))
                        .is_some_and(|v| v.pair.has_questions() && v.pair.pending.is_none());
                    let h = if i == 0 && (draft.is_some() || question) {
                        120.
                    } else if i < 2 {
                        96.
                    } else {
                        92.
                    };
                    let (area, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
                    let box_r = area.shrink2(vec2(12., 0.));
                    if !ui.is_rect_visible(area) {
                        if i == 0 {
                            ui.add_space(12.)
                        }
                        continue;
                    }
                    let tint = if i == 0 {
                        Color32::from_rgb(189, 206, 237)
                    } else {
                        LINE
                    };
                    if i < 2 {
                        card(ui, box_r, 13, tint)
                    } else {
                        let mut corners = egui::CornerRadius::same(13);
                        if i != 2 {
                            corners.nw = 0;
                            corners.ne = 0;
                        }
                        if i != rows.len() - 1 {
                            corners.sw = 0;
                            corners.se = 0;
                        }
                        ui.painter().rect(
                            box_r,
                            corners,
                            WHITE,
                            Stroke::new(1., LINE),
                            egui::StrokeKind::Middle,
                        );
                        if i > 2 {
                            fill(ui, rect(x + 13., area.top() - 1., 67., 2.), 0, WHITE);
                        }
                    }
                    let top = area.top();
                    tile(ui, rect(x + 26., top + 17., 42., 42.), i);
                    let rev = if row.directory.is_empty() {
                        t(c, 5).to_owned()
                    } else {
                        row.revision
                            .as_deref()
                            .map(|n| format!("{} v{n}", t(c, 6)))
                            .unwrap_or_else(|| t(c, 47).to_owned())
                    };
                    let a = x + 81.;
                    let title = ui
                        .painter()
                        .layout_no_wrap(row.title.clone(), font(16., true), INK)
                        .size()
                        .x;
                    let tw = title.min((w - 214.).max(72.));
                    text(
                        ui,
                        rect(a, top + 15., tw + 2., 27.),
                        &row.title,
                        16.,
                        true,
                        INK,
                    );
                    text(
                        ui,
                        rect(a + tw + 19., top + 15., (w - 175. - tw).max(36.), 27.),
                        &rev,
                        12.,
                        false,
                        MUTED,
                    );
                    if let Some(time) = row.modified.and_then(|m| modified_label(c, m)) {
                        label(
                            ui,
                            rect(r.right() - 74., top + 14., 44., 27.),
                            &time,
                            12.,
                            false,
                            MUTED,
                            Align2::RIGHT_CENTER,
                        );
                    }
                    let note = row
                        .issue
                        .as_deref()
                        .or(draft.map(String::as_str))
                        .or(summary.map(String::as_str))
                        .unwrap_or(t(c, 46));
                    let first = note.lines().next().unwrap_or_default();
                    let mut left = a;
                    if row.issue.is_none() && draft.is_some() && i != 0 {
                        let prefix = sheet_text(c, 16);
                        let width = ui
                            .painter()
                            .layout_no_wrap(prefix.into(), font(13., false), LINK)
                            .size()
                            .x
                            .min(85.);
                        text(
                            ui,
                            rect(a, top + 46., width + 1., 26.),
                            prefix,
                            13.,
                            false,
                            LINK,
                        );
                        left += width + 7.;
                    }
                    let line = rect(
                        left,
                        top + if h > 100. { 40. } else { 46. },
                        r.right() - left - 32.,
                        26.,
                    );
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        first.chars().take(150).collect(),
                        font(13., false),
                        if row.issue.is_some() { AMBER } else { MUTED },
                    );
                    job.wrap.max_width = line.width().max(10.);
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    let g = ui.painter().layout_job(job);
                    ui.painter().galley(
                        Align2::LEFT_CENTER
                            .align_size_within_rect(g.size(), line)
                            .min,
                        g,
                        MUTED,
                    );
                    if h > 100. {
                        let tag = rect(a, top + 72., 86., 29.);
                        fill(ui, tag, 8, Color32::from_rgb(255, 243, 218));
                        ui.painter().circle_filled(
                            pos2(a + 14., tag.center().y),
                            3.5,
                            Color32::from_rgb(176, 114, 22),
                        );
                        text(
                            ui,
                            rect(a + 23., tag.top(), 63., 29.),
                            if question { t(c, 42) } else { t(c, 63) },
                            12.,
                            false,
                            AMBER,
                        );
                        text(
                            ui,
                            rect(a + 99., tag.top(), w - 228., 29.),
                            if question { pc(c, 65) } else { t(c, 62) },
                            12.,
                            false,
                            MUTED,
                        );
                        path(
                            ui,
                            pos2(r.right() - 39., tag.center().y),
                            &[[0., -5.], [5., 0.], [0., 5.]],
                            1.7,
                            MUTED,
                        );
                    }
                    if hit(
                        ui,
                        box_r,
                        ("project", &row.directory, &row.project_id),
                        &row.title,
                        !self.busy && self.available,
                    ) {
                        if row.directory.is_empty() {
                            local = id.and_then(|s| Uuid::parse_str(s).ok());
                        } else {
                            selected = Some((row.directory.clone(), row.issue.is_some()));
                        }
                    }
                    if i == 0 {
                        ui.add_space(12.);
                    }
                }
                if self.view.more_projects {
                    ui.add_space(10.);
                    let (more, _) = ui.allocate_exact_size(vec2(w, 46.), Sense::hover());
                    more_projects = button(
                        ui,
                        more.shrink2(vec2(12., 0.)),
                        "more-projects",
                        c.t("pMore"),
                        false,
                        !self.busy,
                    );
                }
            });
        if let Some(id) = local {
            self.phone.select_local(id);
        }
        if more_projects {
            self.send(Action::MoreProjects);
        }
        if let Some((dir, issue)) = selected {
            self.project_choice = dir.clone();
            if issue {
                self.home_details = true;
            } else {
                self.phone.opening = true;
                self.open_project(dir, self.read_only);
            }
        }
        if room {
            let group = (ui
                .painter()
                .layout_no_wrap(t(c, 4).to_owned(), font(12., false), MUTED)
                .size()
                .x
                + 23.)
                .min(w - 22.);
            let p = pos2(r.center().x - group / 2., r.bottom() - 41.);
            lock(ui, p + vec2(8., 0.));
            text(
                ui,
                rect(p.x + 22., p.y - 14., group - 20., 28.),
                t(c, 4),
                12.,
                false,
                MUTED,
            );
        }
    }
    fn first_message(&mut self, ui: &mut Ui, r: Rect) {
        let c = self.map_copy;
        let x = r.left();
        let y = r.top();
        let w = r.width();
        fill(ui, rect(x, y, w, 58.), 0, WHITE);
        if back(ui, rect(x + 2., y + 7., 44., 44.), c) {
            self.phone.composing = false;
        }
        text(
            ui,
            rect(x + 47.5, y + 6., w * 0.47, 44.),
            t(c, 0),
            18.,
            true,
            INK,
        );
        let adv = rect(r.right() - w * 0.4, y + 7., w * 0.4 - 20., 44.);
        label(ui, adv, t(c, 13), 13., false, LINK, Align2::RIGHT_CENTER);
        if hit(ui, adv, "advanced", t(c, 13), true) {
            self.phone.sheet = Sheet::Menu
        }
        rule(ui, rect(x, y + 58., w, 0.));
        let bh = if r.height() < 420. { 126. } else { 171. };
        let form = rect(x + 12., (r.bottom() - 9. - bh).max(y + 65.), w - 24., bh);
        let top = rect(x, y + 59., w, (form.top() - y - 115.).max(1.));
        let mut u = ui.new_child(UiBuilder::new().max_rect(top));
        u.shrink_clip_rect(top);
        let mut adv_create = false;
        egui::ScrollArea::vertical()
            .id_salt("first-body")
            .show(&mut u, |u| {
                let (body, _) = u.allocate_exact_size(vec2(w, 413.), Sense::hover());
                let p = pos2(body.center().x, body.top() + 130.);
                intro(u, p);
                for (key, offset, sz) in [(10, 93.5, 24.), (11, 130., 15.), (12, 157., 14.)] {
                    center(
                        u,
                        rect(x + 12., p.y + offset - 16., w - 24., 32.),
                        t(c, key),
                        sz,
                        key == 10,
                        if key == 10 { INK } else { MUTED },
                    );
                }
                let bw = if matches!(c.locale(), 1 | 2) {
                    132.
                } else {
                    ((w - 42.) / 2.).min(195.)
                };
                for (j, k) in [14, 15].into_iter().enumerate() {
                    let a = rect(
                        p.x + if j == 0 { -bw - 5. } else { 5. },
                        p.y + 216.,
                        bw,
                        44.,
                    );
                    card(u, a, 10, BORDER);
                    let g = pos2(a.left() + 27. + j as f32, a.center().y + 1.);
                    let count = if j == 0 { 2 } else { 1 };
                    for ix in 0..count {
                        for iy in 0..count {
                            let side = if j == 0 { 6. } else { 15. };
                            u.painter().rect_stroke(
                                rect(
                                    g.x - 8. + ix as f32 * 10.,
                                    g.y - 8. + iy as f32 * 10.,
                                    side,
                                    side,
                                ),
                                0,
                                Stroke::new(1.5, MUTED),
                                egui::StrokeKind::Middle,
                            );
                        }
                    }
                    center(
                        u,
                        rect(
                            a.left() + 39.,
                            a.top() + 0.5,
                            bw - if j == 0 { 47. } else { 62. },
                            44.,
                        ),
                        t(c, k),
                        14.,
                        false,
                        INK,
                    );
                    if hit(u, a, k, t(c, k), !self.busy) {
                        if j == 0 {
                            self.phone.mode = initial_mode(&self.phone.first).unwrap_or_default();
                            self.phone.template_genre = None;
                            self.phone.sheet = Sheet::Templates;
                            continue;
                        }
                        adv_create = true;
                        self.project_create.suggestion = initial_mode(&self.phone.first);
                    }
                }
            });
        if adv_create {
            self.show_project_create = true;
            self.phone.composing = false;
        }
        if form.top() > y + 100. {
            let info = rect(x + 12., form.top() - 47., w - 24., 35.);
            let s = t(
                c,
                if self.phone.start_error
                    || self
                        .phone
                        .storage
                        .as_ref()
                        .is_some_and(|s| s.error.is_some())
                {
                    44
                } else if self.phone.creating || self.phone.creating_local {
                    45
                } else {
                    16
                },
            );
            let tw = ui
                .painter()
                .layout_no_wrap(s.to_owned(), font(13., false), MUTED)
                .size()
                .x
                .min(w - 63.);
            let px =
                if matches!(c.locale(), 1 | 2) && !self.phone.start_error && !self.phone.creating {
                    x + 43.
                } else {
                    info.center().x - (tw + 25.) / 2.
                };
            lock(ui, pos2(px + 7., info.center().y));
            text(
                ui,
                rect(px + 24., info.top(), tw + 3., 35.),
                s,
                13.,
                false,
                if self.phone.start_error { AMBER } else { MUTED },
            );
        }
        let before = self.phone.first.clone();
        let (privacy, send) = composer(
            ui,
            form,
            c,
            &mut self.phone.first,
            true,
            !self.busy
                && self.available
                && !self.phone.creating_local
                && self
                    .phone
                    .storage
                    .as_ref()
                    .is_none_or(|s| s.loaded && s.error.is_none()),
            false,
            !self.phone.creating_local && self.phone.storage.as_ref().is_none_or(|s| s.loaded),
        );
        if before != self.phone.first {
            self.phone.first_changed = true;
            ui.ctx().request_repaint();
        }
        if privacy {
            self.phone.sheet = Sheet::Privacy;
        }
        if send {
            // 先确认首句已落库，再以相同修订创建唯一的本机项目，绝不猜测场景类型。
            self.phone.creating_template = false;
            self.phone.creating_local = true;
            self.phone.start_error = false;
            self.phone.first_changed = true;
            ui.ctx().request_repaint();
        }
    }
    pub(super) fn phone_can_create(&self, m: AuthoringMode) -> bool {
        self.available
            && !self.busy
            && self
                .view
                .create_modes
                .as_ref()
                .map_or(m == AuthoringMode::Flat, |v| v[m.index()].available)
    }
    pub(super) fn create_from_message(&mut self) {
        let name = project_name(&self.phone.first, t(self.map_copy, 0));
        self.start_create(name, self.phone.mode);
        self.phone.creating = self.busy;
        self.phone.start_error = !self.busy;
        self.phone.sheet = Sheet::None;
    }
}
