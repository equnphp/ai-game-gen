//! 关卡属性中的本地名册。这里只发工作流编辑命令，不打开存档、不发送模型请求。
use super::*;
use gameplay::{
    flow::Member,
    guide::{Guide, MAX_CAST, MAX_SHIFTS, Topic},
};
use std::collections::BTreeSet;

type Words = [&'static str; 7];
fn t7(i: usize, labels: Words) -> &'static str {
    labels.get(i).copied().unwrap_or(labels[0])
}
const ROSTER: Words = [
    "Roster",
    "具名居民",
    "具名居民",
    "住人名簿",
    "주민 명단",
    "Lista",
    "Registre",
];
const NAME: Words = ["Name", "姓名", "姓名", "名前", "이름", "Nombre", "Nom"];
const FACTION: Words = ["Faction", "阵营", "陣營", "陣営", "진영", "Bando", "Camp"];
const GREETING: Words = [
    "Greeting", "问候", "問候", "挨拶", "인사", "Saludo", "Accueil",
];
const TOPIC: Words = ["Topic", "话题", "話題", "話題", "주제", "Tema", "Sujet"];
const REPLY: Words = [
    "Reply",
    "回答",
    "回答",
    "返事",
    "답변",
    "Respuesta",
    "Réponse",
];
const ADD: Words = ["Add", "新增", "新增", "追加", "추가", "Añadir", "Ajouter"];
const FILL: Words = [
    "Fill locally",
    "本地补齐",
    "本機補齊",
    "自動補充",
    "자동 채우기",
    "Completar",
    "Compléter",
];
const APPLY: Words = [
    "Update draft",
    "写入草稿",
    "寫入草稿",
    "下書きに反映",
    "초안에 적용",
    "Al borrador",
    "Au brouillon",
];
const CANCEL: Words = [
    "Cancel",
    "取消",
    "取消",
    "キャンセル",
    "취소",
    "Cancelar",
    "Annuler",
];
const DROP: Words = [
    "Remove shift",
    "移除该班",
    "移除此班",
    "当番を外す",
    "당번 삭제",
    "Quitar turno",
    "Retirer le tour",
];
const CONFIRM: Words = [
    "Confirm removal",
    "确认移除",
    "確認移除",
    "削除を確定",
    "삭제 확인",
    "Confirmar baja",
    "Confirmer le retrait",
];
const ENABLE: Words = [
    "Set up the guide first",
    "先编辑主向导并设置职业",
    "先編輯主嚮導並設定職業",
    "先に案内人の職業を設定",
    "먼저 안내자의 직업을 설정하세요",
    "Define el oficio de la guía",
    "Définir le métier du guide",
];
const DUPLICATE: Words = [
    "Name in use here",
    "本关已有此姓名",
    "本關已有此姓名",
    "同名の住人がいます",
    "이미 사용 중인 이름",
    "Nombre repetido",
    "Nom déjà pris",
];
const ROSTER_HELP: Words = [
    "One resident per shift. Update the draft before replay.",
    "每班一人。写入草稿后再重新试玩。",
    "每班一人。寫入草稿後再重新試玩。",
    "各当番は一人。下書きに反映して再プレイ。",
    "한 번에 한 명씩 교대합니다. 초안에 적용 후 다시 플레이하세요.",
    "Un residente por turno. Aplica al borrador antes de jugar.",
    "Un résident par tour. Appliquer au brouillon avant de rejouer.",
];

// 生成的是可修改的本机初稿。八组名字各自配八个不同后缀，先排除工程里已有姓名。
fn name(i: usize, n: usize) -> String {
    let (first, last) = match i {
        1 => ("林江沈季方周程唐", "舟星澄岚川泉夏安"),
        2 => ("林江沈季方周程唐", "舟星澄嵐川泉夏安"),
        3 => ("森原林岸谷西東浦", "空凛光葵春渚悠優"),
        4 => ("김이박최정한윤서", "솔준율봄진린민별"),
        _ => {
            let a = ["Ad", "Cor", "El", "Jul", "Kel", "Mar", "Nor", "Val"];
            let b = ["a", "ia", "in", "io", "an", "en", "is", "on"];
            return format!("{}{}", a[n / 8], b[n % 8]);
        }
    };
    format!(
        "{}{}",
        first.chars().nth(n / 8).unwrap(),
        last.chars().nth(n % 8).unwrap()
    )
}

fn factions(graph: &Program, chapter: usize, i: usize) -> (&str, &str) {
    let lead = graph.node(chapter).and_then(|node| node.guide.as_ref());
    let side = lead
        .and_then(|g| g.life.as_ref())
        .or_else(|| graph.cast().find_map(|g| g.life.as_ref()));
    side.map(|l| (l.faction.as_str(), l.rival.as_str()))
        .unwrap_or((
            t7(
                i,
                ["Harbor", "港湾", "港灣", "港", "항구", "Puerto", "Port"],
            ),
            t7(
                i,
                ["Ridge", "山岭", "山嶺", "峠", "고개", "Sierra", "Crête"],
            ),
        ))
}
fn defaults(graph: &Program, chapter: usize, i: usize, amount: usize) -> Vec<Member> {
    let (team, rival) = factions(graph, chapter, i);
    let jobs: [Words; 8] = [
        ["Guide", "向导", "嚮導", "案内人", "안내자", "Guía", "Guide"],
        ["Medic", "医师", "醫師", "医師", "의사", "Médico", "Médecin"],
        [
            "Courier",
            "信使",
            "信使",
            "配達人",
            "전령",
            "Correo",
            "Coursier",
        ],
        ["Guard", "巡守", "巡守", "番人", "경비", "Guardia", "Garde"],
        [
            "Fisher", "渔夫", "漁夫", "漁師", "어부", "Pescador", "Pêcheur",
        ],
        [
            "Weaver", "织工", "織工", "織工", "직공", "Tejedor", "Tisseur",
        ],
        [
            "Smith",
            "铁匠",
            "鐵匠",
            "鍛冶屋",
            "대장장이",
            "Herrero",
            "Forgeron",
        ],
        [
            "Miller",
            "磨坊主",
            "磨坊主",
            "粉屋",
            "방앗간지기",
            "Molinero",
            "Meunier",
        ],
    ];
    let used: BTreeSet<_> = graph.cast().map(|g| g.speaker.as_str()).collect();
    (0..MAX_CAST)
        .filter_map(|n| {
            let speaker = name(i, n);
            if used.contains(speaker.as_str()) {
                return None;
            }
            let job = t7(i, jobs[n % jobs.len()]);
            let hello = t7(
                i,
                [
                    "Welcome, traveler!",
                    "旅人，欢迎你！",
                    "旅人，歡迎你！",
                    "旅人さん、ようこそ！",
                    "여행자님, 어서 오세요!",
                    "¡Bienvenido, viajero!",
                    "Bienvenue, voyageur !",
                ],
            );
            let topic = t7(
                i,
                [
                    "Tip",
                    "提示",
                    "提示",
                    "ヒント",
                    "힌트",
                    "Consejo",
                    "Conseil",
                ],
            );
            let reply = t7(
                i,
                [
                    "We take turns here.",
                    "我们轮流值班。",
                    "我們輪流值班。",
                    "当番は交代制です。",
                    "우리는 교대로 일해요.",
                    "Aquí trabajamos por turnos.",
                    "Nous travaillons à tour de rôle.",
                ],
            );
            Some(Member {
                greeting: hello.into(),
                speaker,
                job: job.into(),
                faction: team.into(),
                rival: rival.into(),
                topics: vec![Topic {
                    label: topic.into(),
                    reply: reply.into(),
                }],
            })
        })
        .take(amount)
        .collect()
}

#[derive(Clone)]
struct Form {
    pos: Option<usize>,
    row: Member,
    before: Option<Guide>,
    opened: u64,
    last: u64,
    deleting: bool,
}

fn existing(g: &Guide, graph: &Program, chapter: usize, i: usize) -> Member {
    let (job, faction, rival) = if let Some(life) = &g.life {
        (life.job.clone(), life.faction.clone(), life.rival.clone())
    } else {
        let (a, b) = factions(graph, chapter, i);
        (
            t7(
                i,
                ["Guide", "向导", "嚮導", "案内人", "안내자", "Guía", "Guide"],
            )
            .into(),
            a.into(),
            b.into(),
        )
    };
    Member {
        speaker: g.speaker.clone(),
        job,
        faction,
        rival,
        greeting: g.greeting.clone(),
        topics: g.topics.clone(),
    }
}

fn row_rect(u: &mut Ui) -> Rect {
    u.allocate_space(vec2((u.available_width() - 4.).max(1.), 50.))
        .1
        .shrink2(vec2(0., 3.))
}

pub(super) fn field(u: &mut Ui, key: &'static str, label: &str, value: &mut String, max: usize) -> bool {
    let n = value.chars().count();
    let valid = n > 0 && n <= max && value.trim() == value.as_str();
    timeline::paragraph(
        u,
        &format!("{label}   {n}/{max}"),
        13.,
        if valid { MUTED } else { AMBER },
    );
    let r = row_rect(u);
    card(u, r, 10, BORDER);
    if input(u, r.shrink2(vec2(9., 9.)), key, value, label, false).gained_focus() {
        u.scroll_to_rect(r, Some(egui::Align::Center));
    }
    valid
}

fn editor(sheet: &mut super::Sheet, ui: &mut Ui, i: usize, form: &mut Form) -> bool {
    let number = form
        .pos
        .map_or_else(|| t7(i, ADD).to_string(), |p| format!("#{}", p + 1));
    timeline::paragraph(ui, &format!("{} · {number}", tr(i, "edit")), 14., LINK);
    let row = &mut form.row;
    let mut valid = field(ui, "cast-name", t7(i, NAME), &mut row.speaker, 8);
    if form
        .before
        .iter()
        .flat_map(|g| g.members())
        .enumerate()
        .any(|(p, g)| Some(p) != form.pos && row.speaker == g.speaker)
    {
        timeline::paragraph(ui, t7(i, DUPLICATE), 13., AMBER);
        valid = false;
    }
    valid &= field(ui, "cast-job", tr(i, "role"), &mut row.job, 8);
    valid &= field(ui, "cast-greeting", t7(i, GREETING), &mut row.greeting, 40);
    valid &= field(ui, "cast-faction", t7(i, FACTION), &mut row.faction, 8);
    valid &= field(
        ui,
        "cast-rival",
        gameplay::social_copy::tr(i, "rival"),
        &mut row.rival,
        8,
    );
    valid &= row.faction != row.rival;
    for (n, topic) in row.topics.iter_mut().enumerate() {
        valid &= field(
            ui,
            ["cast-topic-1", "cast-topic-2"][n],
            t7(i, TOPIC),
            &mut topic.label,
            8,
        );
        valid &= field(
            ui,
            ["cast-reply-1", "cast-reply-2"][n],
            t7(i, REPLY),
            &mut topic.reply,
            40,
        );
    }
    // 第一个话题是必填内容，第二个话题只能在表单草稿内明确添加或移除。
    let second = row.topics.len() == 2;
    if second && row.topics[0].label == row.topics[1].label {
        valid = false;
    }
    let r = row_rect(ui);
    if button(
        ui,
        r,
        "cast-topic-more",
        &format!("{} {} 2", if second { "−" } else { "+" }, t7(i, TOPIC)),
        false,
        true,
    ) {
        if second {
            row.topics.pop();
        } else {
            row.topics.push(Topic {
                label: String::new(),
                reply: String::new(),
            });
        }
        ui.ctx().request_repaint();
    }
    if !valid || sheet.last_error.is_some() {
        timeline::paragraph(ui, tr(i, "blocked"), 13., AMBER);
    }
    let changed = form
        .pos
        .and_then(|pos| form.before.as_ref()?.members().nth(pos))
        .is_none_or(|old| old.life.is_none() || existing(old, &sheet.graph, sheet.node, i) != *row);
    let r = row_rect(ui);
    if button(ui, r, "cast-apply", t7(i, APPLY), true, valid && changed) {
        let edit = match form.pos {
            Some(pos) => Edit::ReviseMember(pos, Box::new(row.clone())),
            None => Edit::AppendMembers(vec![row.clone()]),
        };
        sheet.edit(edit);
        if sheet.last_error.is_none() {
            return false;
        }
    }
    if let Some(index) = form.pos.and_then(|pos| pos.checked_sub(1)) {
        let r = row_rect(ui);
        if button(
            ui,
            r,
            if form.deleting {
                "cast-confirm"
            } else {
                "cast-remove"
            },
            t7(i, if form.deleting { CONFIRM } else { DROP }),
            false,
            true,
        ) {
            if form.deleting {
                sheet.edit(Edit::DropShift(index));
                if sheet.last_error.is_none() {
                    return false;
                }
            }
            form.deleting = true;
        }
    }
    let r = row_rect(ui);
    if button(ui, r, "cast-cancel", t7(i, CANCEL), false, true) {
        sheet.last_error = None;
        return false;
    }
    true
}

pub(super) fn draw(sheet: &mut super::Sheet, ui: &mut Ui, i: usize, enabled: bool) {
    let chapter = sheet.node;
    let Some(node) = sheet.graph.node(chapter) else {
        return;
    };
    if !matches!(node.level.genre, 4 | 5 | 15) {
        return;
    }
    let before = node.guide.clone();
    let n = before.as_ref().map_or(0, |g| 1 + g.shifts.len());
    let total = sheet.graph.cast().count();
    let remaining = (MAX_CAST - total).min(MAX_SHIFTS - n);
    ui.add_space(8.);
    let y = ui.cursor().min;
    timeline::paragraph(
        ui,
        &format!("{}   {n}/{MAX_SHIFTS} · {total}/{MAX_CAST}", t7(i, ROSTER)),
        15.,
        INK,
    );
    timeline::paragraph(ui, t7(i, ROSTER_HELP), 13., MUTED);
    // 只有连续绘制且作者名单仍一致时才接收字段。切项目、重开、撤销或切关都不能复用旧的输入。
    let key = ui.id().with(("cast-form", chapter));
    let pass = ui.ctx().cumulative_pass_nr();
    let old = ui.ctx().data_mut(|d| {
        let previous = d.get_temp::<Form>(key);
        d.remove::<Form>(key);
        previous
    });
    if let Some(mut form) =
        old.filter(|f| enabled && f.before == before && f.last.checked_add(1) == Some(pass))
    {
        form.last = pass;
        let keep = ui
            .push_id(("cast-input", form.opened), |u| {
                editor(sheet, u, i, &mut form)
            })
            .inner;
        if keep {
            ui.ctx().data_mut(|d| d.insert_temp(key, form));
        } else {
            ui.ctx().request_repaint();
        }
        return;
    }
    let mut open = None;
    for (pos, g) in before.iter().flat_map(|g| g.members()).enumerate() {
        let r = row_rect(ui);
        if button(
            ui,
            r,
            &format!("cast-edit-{pos}"),
            &format!("#{}   {}  ·  {}", pos + 1, g.speaker, tr(i, "edit")),
            false,
            enabled,
        ) {
            open = Some((Some(pos), existing(g, &sheet.graph, chapter, i)));
        }
    }
    let ready = before.as_ref().is_none_or(|g| g.life.is_some());
    if !ready {
        timeline::paragraph(ui, t7(i, ENABLE), 13., MUTED);
    }
    let can_add = enabled && ready && remaining > 0;
    let r = row_rect(ui);
    if button(ui, r, "cast-new", t7(i, ADD), true, can_add) {
        open = defaults(&sheet.graph, chapter, i, 1)
            .pop()
            .map(|m| (None, m));
    }
    let r = row_rect(ui);
    if button(
        ui,
        r,
        "cast-local",
        &format!("{}  +{remaining}", t7(i, FILL)),
        false,
        can_add,
    ) {
        let rows = defaults(&sheet.graph, chapter, i, remaining);
        sheet.edit(Edit::AppendMembers(rows));
        ui.ctx().request_repaint();
    }
    if let Some((pos, row)) = open {
        sheet.last_error = None;
        ui.ctx().data_mut(|d| {
            d.insert_temp(
                key,
                Form {
                    pos,
                    row,
                    before,
                    opened: pass,
                    last: pass,
                    deleting: false,
                },
            )
        });
        ui.scroll_to_rect(Rect::from_min_size(y, vec2(1., 1.)), Some(egui::Align::Min));
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stages(n: usize) -> Spec {
        let stage = serde_json::json!({"title":"山路","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2});
        let mut all = stage.clone();
        all["chapters"] = serde_json::json!(vec![stage; n - 1]);
        blueprint::parse(&all.to_string()).unwrap()
    }
    #[test]
    fn each_locale_can_fill_sixty_four_people_without_a_model_request() {
        let original = stages(9);
        for i in 0..7 {
            let mut graph = Program::read(&original).unwrap();
            for chapter in 1..=8 {
                let rows = defaults(&graph, chapter, i, 8);
                assert_eq!(rows.len(), 8);
                graph.edit(chapter, Edit::AppendMembers(rows)).unwrap();
            }
            assert_eq!(
                graph
                    .cast()
                    .map(|g| &g.speaker)
                    .collect::<BTreeSet<_>>()
                    .len(),
                64
            );
            assert!(defaults(&graph, 9, i, 1).is_empty());
            let old = graph.clone();
            let overflow = existing(graph.cast().next().unwrap(), &graph, 1, i);
            assert!(graph.edit(9, Edit::AppendMembers(vec![overflow])).is_err());
            assert_eq!(graph, old);
            let encoded = serde_json::to_string(&graph.spec()).unwrap();
            assert!(encoded.len() > 4096);
            let roundtrip: Spec = serde_json::from_str(&encoded).unwrap();
            assert_eq!(Program::read(&roundtrip).unwrap(), graph);
            roundtrip
                .game(Uuid::new_v4(), Uuid::new_v4())
                .unwrap()
                .start(Uuid::new_v4())
                .unwrap();
        }
    }
    #[test]
    fn local_edit_respects_existing_person_density_and_other_shifts() {
        let mut sheet = super::super::Sheet::open(&stages(2), 1).unwrap();
        let rows = defaults(&sheet.graph, 1, 1, 4);
        sheet.edit(Edit::AppendMembers(rows));
        sheet.edit(Edit::Density(100));
        sheet.edit(Edit::ShiftPace(1, 41));
        let graph = &sheet.graph;
        let before = graph.node(1).unwrap().guide.clone().unwrap();
        let mut edited = existing(&before.shifts[1], graph, 1, 1);
        edited.speaker = "小帆".into();
        edited.job = "药师".into();
        edited.greeting = "早安。".into();
        sheet.edit(Edit::ReviseMember(2, Box::new(edited.clone())));
        assert_eq!(sheet.last_error, None);
        let now = sheet.graph.node(1).unwrap().guide.as_ref().unwrap();
        assert_eq!(now.life, before.life);
        assert_eq!(now.shifts[0], before.shifts[0]);
        assert_eq!(now.shifts[2], before.shifts[2]);
        assert_eq!(now.shifts[1].life.as_ref().unwrap().pace, 41);
        assert_eq!(existing(&now.shifts[1], &sheet.graph, 1, 1), edited);
        let changed = sheet.graph.clone();
        edited.speaker = before.speaker;
        sheet.edit(Edit::ReviseMember(2, Box::new(edited)));
        assert!(sheet.last_error.is_some());
        assert_eq!(sheet.graph, changed);
        sheet.edit(Edit::DropShift(0));
        let compacted = sheet.graph.node(1).unwrap().guide.as_ref().unwrap();
        assert_eq!(compacted.shifts[0].chapter, 33);
        assert_eq!(compacted.shifts[0].speaker, "小帆");
        assert_eq!(compacted.life.as_ref().unwrap().residents, 100);
        assert_eq!(sheet.undo.pop().unwrap(), changed);
        assert_eq!(sheet.original.cast().count(), 0);
    }
}
