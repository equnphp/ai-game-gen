//! 手机对话里的玩法候选、采用与读档。预览只使用内存中的会话，采用后从正式版本重新开局。
use super::*;
use crate::gameplay::{
    self, Pad, Session,
    blueprint::{self, Spec},
    control_copy::label,
};
use crate::motion_snapshot::play_book::{AuthorPreview, Book, Edition};
#[cfg(test)]
#[path = "playroom_recovery_acceptance.rs"]
mod recovery_acceptance;
use gameplay::{arena::walk::Walk, tap_jump::Flight};
use std::time::{Duration, Instant};
#[path = "play_delta.rs"]
mod delta;
#[path = "play_hud.rs"]
mod hud;
#[path = "play_career.rs"]
mod career_ui;
use blueprint::ui_edit::{self, Draft};
#[path = "playfield.rs"]
mod field;
#[path = "play_flow.rs"]
mod flow_panel;
#[cfg(gg_android_fps)]
#[path = "fps_flow.rs"]
mod fps_flow;
#[path = "play_online.rs"]
pub(crate) mod online_panel;
#[path = "resident_panel.rs"]
mod resident_panel;
type Result<T> = std::result::Result<T, &'static str>;
const STALE: &str = "PLAY_SCOPE_CHANGED";
use blueprint::append::{MARK, PRIOR};
fn bind_prompt(text: &str, prior: Option<&Spec>, version: u64, camera: &str) -> String {
    // 暂不发送会将完整确认正文交还草稿。再次确认时重新绑定，避免旧配置无限嵌套。
    let clean = text
        .rsplit_once(MARK)
        .filter(|(_, v)| v.parse::<u64>().is_ok())
        .map_or(text, |(body, _)| {
            body.rsplit_once(PRIOR).map_or(body, |v| v.0)
        });
    let settings = prior
        .map(|s| {
            // 单关的委托也要保留结构化原案，才能验证“只改奖励”没有顺带改地图和敌人。
            if chapter_target(clean).is_some()
                || s.parameters.quest_xp.is_some()
                || s.parameters.quest_chain.is_some()
                || s.parameters.encounters.is_some()
                || s.parameters.guides.is_some()
                || blueprint::resident_edit::mode(clean).is_some()
                || blueprint::guide_edit::mode(clean).is_some()
                || blueprint::encounter_edit::mode(clean).is_some()
                || blueprint::chain_edit::mode(clean).is_some()
                || quest_edit(clean).is_some()
                || blueprint::append::mode(clean).is_some()
            {
                serde_json::to_string(s).expect("validated play spec")
            } else {
                s.describe()
            }
        })
        .unwrap_or_else(|| camera.to_string());
    format!("{clean}{PRIOR}{settings}{MARK}{version}")
}
// 仅缩短聊天列表的显示。授权页、历史详情、原号核对和下轮绑定都保留原始正文。
pub(super) fn chat_request(text: &str) -> &str {
    let Some((body, version)) = text.rsplit_once(MARK) else {
        return text;
    };
    if !version
        .parse::<u64>()
        .is_ok_and(|n| n.to_string() == version)
    {
        return text;
    }
    body.rsplit_once(PRIOR)
        .filter(|(request, data)| blueprint::requested(request) && !data.is_empty())
        .map_or(text, |(request, _)| request)
}
// 仅识别明确限定范围的编辑。一般讨论和同时修改多个玩法的请求仍沿用原有规则。
#[derive(Clone, Copy)]
enum QuestEdit {
    All,
    Kills,
    Letters,
    Reward,
}
fn quest_edit(text: &str) -> Option<QuestEdit> {
    let instruction = text.split_once(['：', ':']).map_or(text, |(_, v)| v).trim();
    let rest = [
        "只修改",
        "仅修改",
        "只调整",
        "仅调整",
        "只改",
        "仅改",
        "只增加",
        "仅增加",
        "只新增",
        "仅新增",
        "只删除",
        "仅删除",
        "只把",
        "仅把",
        "只将",
        "仅将",
    ]
    .into_iter()
    .find_map(|p| instruction.split_once(p).map(|(_, v)| v.trim_start()))?;
    let key = ["跨关委托", "支线委托", "委托"]
        .into_iter()
        .find_map(|p| rest.strip_prefix(p))?
        .trim_start_matches(['的', ' ']);
    Some(if key.starts_with("击倒") {
        QuestEdit::Kills
    } else if key.starts_with("信件") || key.starts_with("收信") {
        QuestEdit::Letters
    } else if key.starts_with("经验") || key.starts_with("奖励") {
        QuestEdit::Reward
    } else {
        QuestEdit::All
    })
}
// 绑定原案与回执校验共用同一组限定语，单关定向修改也必须保留全部手调字段。
fn chapter_target(instruction: &str) -> Option<&str> {
    [
        "只把第",
        "仅把第",
        "只将第",
        "仅将第",
        "仅调整第",
        "仅修改第",
        "只调整第",
        "只修改第",
        "只改第",
        "仅改第",
        "仅第",
        "只第",
    ]
    .into_iter()
    .find_map(|prefix| instruction.split_once(prefix).map(|(_, body)| body))
}
// 直接读发起时确认过的整案。后续回复不能自行缩关，或把“只改第 N 关”扩成整案改写。
fn check_chapter_edit(user: &str, next: &Spec) -> Result<()> {
    let Some((body, _)) = user.rsplit_once(MARK) else {
        return Ok(());
    };
    let Some((request, raw)) = body.rsplit_once(PRIOR) else {
        return Ok(());
    };
    if !raw.starts_with('{') {
        return Ok(());
    }
    let old: Spec = serde_json::from_str(raw).map_err(|_| STALE)?;
    old.validate()?;
    let instruction = request
        .split_once(['：', ':'])
        .map_or(request, |(_, text)| text)
        .trim();
    if let Some(edit) = quest_edit(instruction) {
        let mut allowed = old.clone();
        let p = &mut allowed.parameters;
        let result = &next.parameters;
        if matches!(edit, QuestEdit::Kills | QuestEdit::All) {
            p.quest_kills = result.quest_kills;
        }
        if matches!(edit, QuestEdit::Letters | QuestEdit::All) {
            p.quest_letters = result.quest_letters;
        }
        if matches!(edit, QuestEdit::Reward | QuestEdit::All) {
            p.quest_xp = result.quest_xp;
        }
        if allowed != *next || allowed == old {
            return Err(STALE);
        }
        return next.validate();
    }
    let target = chapter_target(instruction);
    if let Some(text) = target {
        let (ordinal, change) = text.split_once('关').ok_or(STALE)?;
        let n = ordinal
            .trim()
            .parse::<usize>()
            .ok()
            .or_else(|| {
                "一二三四五六七八九十"
                    .chars()
                    .position(|c| ordinal.trim() == c.to_string())
                    .map(|i| i + 1)
            })
            .filter(|&n| n > 0 && n <= old.chapters.len() + 1)
            .ok_or(STALE)?;
        if old.chapters.len() != next.chapters.len() {
            return Err(STALE);
        }
        let mut allowed = old.clone();
        let dst = if n == 1 {
            &mut allowed
        } else {
            &mut allowed.chapters[n - 2]
        };
        let result = next.level(n - 1);
        // 常用的单项编辑只放行明确指定的字段。标题相同也不能改变其余关。
        let key = change.trim_start_matches([' ', '的', '，', '：', ',', ':']);
        if key.starts_with("难度") {
            dst.difficulty = result.difficulty
        } else if key.starts_with("规模") {
            dst.length = result.length
        } else if key.starts_with("视角") {
            dst.view = result.view
        } else if key.starts_with("种子") {
            dst.seed = result.seed
        } else if key.starts_with("名称") || key.starts_with("标题") {
            dst.title = result.title.clone()
        } else {
            // 仅复制用户点名的数值。其余字段须和被确认的有序配置逐项相同。
            let a = &mut dst.parameters;
            let b = &result.parameters;
            // 战场和平台的奖励互斥；用被修改关卡的类别解释同一个中文字段。
            let arena = matches!(result.genre, 6 | 7 | 9 | 10 | 11);
            macro_rules! named {
                ($($f:ident=>[$($name:literal),+]),+) => {
                    $(if [$($name),+].iter().any(|pattern|key.starts_with(pattern)) {a.$f=b.$f;}else)+
                    {return Err(STALE)}
                }
            }
            if arena
                && [
                    "每名守卫经验",
                    "守卫经验",
                    "战场守卫经验",
                    "击倒经验",
                    "击杀经验",
                ]
                .iter()
                .any(|n| key.starts_with(n))
            {
                a.arena_xp = b.arena_xp;
            } else {
                named!(
                    quest_kills=>["委托击倒数","任务击倒数","委托击倒目标"],
                    quest_letters=>["委托信件数","任务信件数","委托收信数"],
                    quest_xp=>["委托经验","任务经验","委托奖励"],
                    squad=>["小队战术","小队策略","协同战术"],
                    guard_xp=>["每名守卫经验","守卫经验","击倒经验","击杀经验"],guard_tactic=>["守卫战术","守卫策略"],combo=>["连击","连招"],
                    guard_count=>["守卫数","守卫数量"],windup=>["攻击前摇","前摇","起手帧"],active_ticks=>["攻击有效帧","有效帧"],
                    knockback=>["击退","后退强度"],protection=>["受击保护","无敌帧"],reach=>["攻击距离","攻击范围"],
                    checkpoint=>["中途复活旗","复活点","复活旗","检查点","中途检查点"],jump_speed=>["跳跃速度","起跳初速","初速","起跳速度","跳跃初速"],
                    pickups=>["信件","收集数","收集品","收集信件"],pendulums=>["摆锤","摆动障碍"],
                    damage=>["伤害","玩家伤害","攻击力"],health=>["血量","生命值","玩家生命","玩家血量"],
                    enemy_health=>["敌人血量","敌方血量","敌人生命"],enemy_damage=>["敌人伤害","敌方伤害"],
                    jump_buffer=>["跳跃缓冲","起跳缓冲"],platform_gap=>["平台净距","初始净距","台间距"],
                    depth_shift=>["前后偏移","纵深偏移"],stamina=>["体力"],seconds=>["时长","比赛时间"],
                    top_speed=>["极速","最高速度"],win_score=>["获胜分","获胜目标"],cooldown=>["冷却","射击间隔"],
                    hold_ticks=>["占点帧","占领时间"],team_health=>["队员生命","我方生命"],
                    team_damage=>["队员伤害","我方伤害"],batch_minutes=>["每件时间","每件分钟","工时"]
                );
            }
        }
        if allowed != *next {
            return Err(STALE);
        }
    } else if next.chapters.len() < old.chapters.len()
        && !["删除", "删掉", "移除", "减少", "保留前", "缩减", "重做"]
            .iter()
            .any(|k| instruction.contains(k))
    {
        return Err(STALE);
    }
    Ok(())
}
#[derive(Clone)]
struct Candidate {
    ui: Option<Draft>,
    project: Uuid,
    branch: String,
    source: String,
    base: u64,
    comparison: Option<delta::Resolved>,
    proposal: Uuid,
    spec: Spec,
}
impl Candidate {
    // 只有核实采用簿为空时才调用。历史按真实制作回执区分，不能把讨论或方案当作玩法替换。
    fn recover_local(
        item: &crate::project_dialogue::Item, project: Uuid, branch: &str,
        source: &str, roots: Option<(Uuid, Uuid)>, head: &str, has_edition: bool,
    ) -> Option<Self> {
        if item.project != project || item.shell || item.pair.pending.is_some()
            || item.pair.intent.is_some() || item.pair.latest_play.is_some()
            || head != "0" || has_edition || source.trim().is_empty() {
            return None;
        }
        Self::from_template(item.pair.template.as_deref()?, project, branch, source, roots)
    }

    fn from_template(t: &crate::project_dialogue::pair::Template, project: Uuid, branch: &str,
        source: &str, roots: Option<(Uuid, Uuid)>) -> Option<Self> {
        if t.project != project || source.is_empty() || t.branch?.to_string() != branch
            || roots? != (t.intent.settings, t.intent.scene) {
            return None;
        }
        Some(Self {
            project, branch: branch.into(), source: source.into(), base: 0,
            proposal: t.intent.origin, spec: t.spec.clone(), comparison: None,
            ui: Some(Draft { joint: true, revision: 0, definition: Some(t.ui.clone()) }),
        })
    }
}
#[derive(Default)]
pub(super) struct State {
    #[cfg(gg_android_fps)]
    fps_flow: Option<fps_flow::Graph>,
    cache: Option<(Uuid, String, Option<Edition>)>,
    // 读失败不等于查无采用记录。只在来源或候选身份变化后重读，避免每帧触碰存储。
    book_failed: bool,
    checked_preview: Option<(Uuid, String, Uuid)>,
    // 只缓存本次打开交付页时的提案与来源关系，不在每一帧读磁盘。
    delivery_links: Option<(Uuid,String,Vec<(Uuid,Uuid)>)>,
    candidate: Option<Candidate>,
    panel: Option<Panel>,
    error: Option<&'static str>,
}
impl State {
    pub(super) fn reset_delivery_links(&mut self) {
        self.delivery_links = None;
    }
    pub(super) fn has_candidate(&self) -> bool {
        self.candidate.is_some()
    }
    pub(super) fn back(&mut self) -> bool {
        if let Some(panel) = &mut self.panel {
            if panel
                .conversation
                .as_ref()
                .is_some_and(|c| c.pending.is_some())
            {
                // 系统返回和页面按钮都不能在原号回读前丢失本次交谈绑定。
                return true;
            }
            // 与社交页的返回按钮一致，等待本次请求结束，避免丢掉回执。
            if let Some(online) = &panel.online {
                if !online.busy() {
                    panel.online = None;
                }
                return true;
            }
            if let Some(s) = panel.sheet.as_mut() {
                if s.back() {
                    panel.sheet = None;
                }
                return true;
            }
            if panel.conversation.take().is_some() {
                return true;
            }
            if panel.career.close() {
                return true;
            }
            if panel.interface.back() {
                panel.pause();
                return true;
            }
            if panel.leave() {
                self.panel = None
            }
            return true;
        }
        false
    }
}
impl Editor {
    fn play_book(&self, id: Uuid) -> Result<Book> {
        if self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            != Some(id)
        {
            return Err(STALE);
        }
        let dir = self.projects_root.parent().ok_or(STALE)?.join("gameplay");
        std::fs::create_dir_all(&dir).map_err(|_| "PLAY_STORE")?;
        Book::open(&dir, id, self.view.branch_id.as_deref().ok_or(STALE)?)
    }
    pub(super) fn bind_play_request(&self, id: Uuid, text: String) -> String {
        if !blueprint::requested(&text) {
            return text;
        }
        let Ok(book) = self.play_book(id) else {
            return text;
        };
        let latest = self.phone.playroom.candidate.as_ref().filter(|p| {
            p.project == id
                && self.view.branch_id.as_deref() == Some(p.branch.as_str())
                && self
                    .view
                    .range_context
                    .as_ref()
                    .is_some_and(|(v, _)| v == &p.source)
                && book.current().map_or(0, |e| e.version) == p.base
        });
        let prior = latest
            .map(|p| &p.spec)
            .or_else(|| book.current().map(|e| &e.spec));
        // 对话可编辑尚未采用的作品。已有作品仅附加 UI 修订号，不更换原玩法快照。
        let clean = chat_request(&text);
        if ui_edit::mode(clean).is_some() || blueprint::structure_edit::mode(clean).is_some() {
            let Some(spec) = prior else {
                return clean.to_owned();
            };
            let draft = match latest {
                Some(p) => match &p.ui {
                    Some(d) => d.clone(),
                    None => match book.read_ui() {
                        Ok((_, definition)) => Draft {
                            revision: 0,
                            joint: true,
                            definition,
                        },
                        Err(_) => return clean.to_owned(),
                    },
                },
                None => match book.read_ui() {
                    Ok((revision, definition)) => Draft {
                        revision,
                        joint: false,
                        definition,
                    },
                    Err(_) => return clean.to_owned(),
                },
            };
            return ui_edit::bind(clean, spec, draft, book.current().map_or(0, |v| v.version));
        }
        let camera = if self.view.isometric {
            "2.5D Isometric"
        } else if self.view.documents.iter().any(|d| d["kind"] == "scene3d") {
            "3D Spatial"
        } else {
            "2D"
        };
        bind_prompt(
            &text,
            prior,
            book.current().map_or(0, |e| e.version),
            camera,
        )
    }
    pub(in crate::window) fn receive_play(
        &mut self,
        proposal: Uuid,
        user: &str,
        answer: &str,
        revision: blueprint::ReceiptSchema,
        branch: Option<&str>,
        source: Option<&str>,
    ) -> Result<String> {
        let project = self
            .view
            .project_id
            .as_deref()
            .and_then(|s| Uuid::parse_str(s).ok())
            .ok_or(STALE)?;
        let branch = branch
            .filter(|s| Some(*s) == self.view.branch_id.as_deref())
            .ok_or(STALE)?
            .to_owned();
        let source = source
            .filter(|s| {
                self.view
                    .range_context
                    .as_ref()
                    .is_some_and(|(v, _)| v == s)
            })
            .ok_or(STALE)?
            .to_owned();
        let (spec, interface) = if matches!(revision, blueprint::ReceiptSchema::Structure(_) | blueprint::ReceiptSchema::EscortStructure(_) | blueprint::ReceiptSchema::BeforeEscortStructure(_))
            || blueprint::structure_edit::mode(user).is_some()
        {
            let (s, u) = blueprint::structure_edit::resolve(user, answer, revision)?;
            (s, u.definition.is_some().then_some(u))
        } else if matches!(revision, blueprint::ReceiptSchema::Ui(_))
            || ui_edit::mode(user).is_some()
        {
            let (s, u) = ui_edit::resolve(user, answer, revision)?;
            (s, Some(u))
        } else {
            (blueprint::append::resolve(user, answer, revision)?, None)
        };
        if matches!(
            revision,
            blueprint::ReceiptSchema::Current
                | blueprint::ReceiptSchema::Escort
                | blueprint::ReceiptSchema::Quest
                | blueprint::ReceiptSchema::Expedition
                | blueprint::ReceiptSchema::Combat
                | blueprint::ReceiptSchema::Chapters
        ) {
            check_chapter_edit(user, &spec)?;
        }
        spec.game(project, proposal)?.start(Uuid::new_v4())?;
        let book = self.play_book(project)?;
        let base = user
            .rsplit_once(MARK)
            .map(|(_, v)| v.parse::<u64>().map_err(|_| STALE))
            .transpose()?
            .unwrap_or(0);
        let adopted = if let Some(d) = &interface
            && !d.joint
        {
            if book
                .current()
                .is_none_or(|e| e.version != base || e.spec != spec)
            {
                return Err(STALE);
            }
            book.ui_committed(proposal, d.revision, &d.definition)?
        } else {
            book.current()
                .is_some_and(|e| e.proposal == proposal && e.spec == spec && e.source == source)
        };
        if !adopted && book.current().map_or(0, |h| h.version) != base {
            return Err(STALE);
        }
        // 仅调整玩法时，保留实际发起所依据的候选界面。不能从其他快照借用页面或静默清空不兼容的绑定。
        let interface = if !adopted && interface.is_none()
            && let Some(c) = self.phone.playroom.candidate.as_ref().filter(|c|
                c.project == project && c.branch == branch && c.source == source && c.base == base)
            && let Some(d) = c.ui.as_ref()
            && user.rsplit_once(MARK).and_then(|(v, _)| v.rsplit_once(PRIOR)).is_some_and(|(_, original)|
                original == c.spec.describe() || serde_json::from_str::<Spec>(original).is_ok_and(|v| v == c.spec))
        {
            if let Some(def) = &d.definition { def.check(&spec)?; }
            Some(Draft { joint: true, revision: 0, definition: d.definition.clone() })
        } else { interface };
        if !adopted {
            // 先核对存储再替换内存，重开只按已归档的制作原号恢复，绝不自动采用。
            let confirmed = self.pair_item(project).and_then(|item|
                item.pair.latest_play.or_else(|| item.pair.template.as_ref().map(|t| t.intent.origin)));
            book.stage_author_preview(confirmed, None, AuthorPreview {
                source: source.clone(), origin: proposal, proposal,
                spec: spec.clone(), ui: interface.clone(),
            })?;
        }
        let lang = self.map_copy.locale();
        let titles = spec
            .levels()
            .map(|c| format!("{} · {}", c.title, gameplay::genre::label(c.genre, lang)))
            .collect::<Vec<_>>()
            .join(" → ");
        let mut msg = format!(
            "{} · {}",
            titles,
            label(if adopted { "已采用" } else { "试玩候选" }, lang)
        );
        if let Some(d) = &interface {
            msg.push_str(" · ");
            msg.push_str(gameplay::hud::copy::tr(
                lang,
                if d.definition.is_some() {
                    "ui"
                } else {
                    "remove"
                },
            ));
            if let Some(view) = &d.definition {
                msg.push_str(&format!(
                    " {} · {} · {}",
                    view.title,
                    view.accent,
                    view.fields.len()
                ));
                // 让作者在候选卡片中核对页面及控件数，实际行为仍需进入试玩验证。
                for page in &view.pages {
                    msg.push_str(&format!(" · {} ({})", page.title, page.widgets.len()));
                }
                if !view.rules.is_empty() {
                    for rule in &view.rules {
                        msg.push_str(&format!(" · {}", rule.text));
                    }
                }
            }
        }
        if let Some(steps) = &spec.parameters.quest_chain {
            msg.push_str(" · ");
            msg.push_str(&gameplay::chain_copy::summary(
                lang,
                steps.len(),
                steps.iter().map(|s| s.xp).sum(),
            ));
        }
        if let Some(rows) = &spec.parameters.guides {
            msg.push_str(" · ");
            msg.push_str(&gameplay::guide_copy::summary(
                lang,
                rows.iter().flat_map(|g| g.members()).count(),
                rows.iter()
                    .flat_map(|g| g.members())
                    .map(|row| row.topics.len())
                    .sum(),
            ));
        }
        for g in spec
            .parameters
            .guides
            .iter()
            .flatten()
            .flat_map(|g| g.members())
        {
            if let Some(life) = &g.life {
                msg.push_str(&format!(
                    " · {} {} · {} ↔ {} ({} mm/t)",
                    g.speaker, life.job, life.faction, life.rival, life.pace
                ));
            }
        }
        if let Some(rows) = &spec.parameters.encounters {
            msg.push_str(" · ");
            msg.push_str(&gameplay::encounter_copy::summary(
                lang,
                rows.len(),
                rows.iter().filter(|r| r.choices.len() > 1).count(),
            ));
        }
        if adopted {
            self.phone.playroom.candidate = None;
        } else {
            let comparison = book
                .current()
                .map(|e| delta::Resolved::new(&e.spec, &spec))
                .transpose()?;
            self.phone.playroom.candidate = Some(Candidate {
                ui: interface,
                comparison,
                project,
                branch,
                source,
                base,
                proposal,
                spec,
            })
        }
        self.phone.playroom.error = None;
        self.phone.playroom.cache = None;
        Ok(msg)
    }
    // 工程修订和本机采用簿分别计数。只显示已读出的当前工程、分支版本。
    pub(super) fn delivery_origins(&mut self, id: Uuid) -> [Option<Uuid>;2] {
        let Some(branch) = self.view.branch_id.as_ref() else {return [None,None]};
        let preview = self.delivery_candidate(id).and_then(|_| self.phone.playroom.candidate.as_ref()).map(|p|p.proposal);
        let edition = self.phone.playroom.cache.as_ref().filter(|(p,b,_)|*p == id && b == branch)
            .and_then(|(_,_,v)| v.as_ref()).map(|e|e.proposal);
        if self.phone.playroom.delivery_links.as_ref().is_none_or(|(p,b,_)|*p!=id || b!=branch) {
            let links = self.play_book(id).and_then(|b| b.preview_links()).unwrap_or_default();
            self.phone.playroom.delivery_links = Some((id,branch.clone(),links));
        }
        let links = &self.phone.playroom.delivery_links.as_ref().unwrap().2;
        [preview,edition].map(|entry|entry.map(|req|links.iter().find(|r|r.0==req).map_or(req,|r|r.1)))
    }
    pub(super) fn delivery_candidate(&self, id: Uuid) -> Option<&str> {
        self.phone.playroom.candidate.as_ref()
            .filter(|p| p.project == id && self.view.branch_id.as_ref() == Some(&p.branch)
                && self.view.range_context.as_ref().is_some_and(|v| v.0 == p.source))
            .map(|p| p.spec.title.as_str())
    }
    pub(super) fn play_versions(&self) -> Option<String> {
        let (id, branch, edition) = self.phone.playroom.cache.as_ref()?;
        if self.view.branch_id.as_ref() != Some(branch)
            || self.view.project_id.as_deref()?.parse::<Uuid>().ok()? != *id
        {
            return None;
        }
        Some(delta::versions(
            self.map_copy.locale(),
            &self.view.head,
            edition.as_ref()?.version,
        ))
    }
    pub(super) fn play_card(&mut self, ui: &mut Ui, id: Uuid) {
        #[cfg(gg_android_fps)]
        self.fps_flow_card(ui);
        self.play_card_filtered(ui, id, 0);
    }
    pub(super) fn play_card_filtered(&mut self, ui: &mut Ui, id: Uuid, filter: usize) {
        let Some(branch) = self.view.branch_id.as_ref() else {
            return;
        };
        if self
            .phone
            .playroom
            .cache
            .as_ref()
            .is_none_or(|(p, b, _)| *p != id || b != branch)
        {
            match self.play_book(id) {
                Ok(book) => {
                    self.phone.playroom.book_failed = false;
                    self.phone.playroom.checked_preview = None;
                    self.phone.playroom.cache = Some((id, branch.clone(), book.current().cloned()));
                    if book.current().is_some() {
                        ui.ctx().request_repaint()
                    }
                }
                Err(e) => {
                    self.phone.playroom.book_failed = true;
                    self.phone.playroom.error = Some(e);
                    self.phone.playroom.cache = Some((id, branch.clone(), None))
                }
            }
        }
        let i = self.map_copy.locale();
        let idle =
            !self.busy && self.opencode_pending.is_none() && self.opencode_unconfirmed.is_none();
        let mut open = None;
        if idle && !self.phone.playroom.book_failed && self.phone.playroom.candidate.is_none()
            && let Some(item) = self.pair_item(id).filter(|v|
                v.project == id && !v.shell && v.pair.pending.is_none() && v.pair.intent.is_none())
            && let Some((source, _)) = &self.view.range_context
        {
            let edition = self.phone.playroom.cache.as_ref().and_then(|v|v.2.as_ref());
            let base = edition.map_or(0,|e|e.version);
            let formal = edition.map(|e|e.proposal);
            let frozen = Candidate::recover_local(item, id, branch, source, self.view.root_identity, &self.view.head, edition.is_some());
            // 模型草稿以对话原号定位，手改正式版则用该版采用号定位；二者均受同一快照与 UI 修订约束。
            if let Some(origin) = item.pair.latest_play.or(formal).or_else(|| frozen.as_ref().map(|t| t.proposal))
                && !self.phone.playroom.checked_preview.as_ref().is_some_and(|(p, s, o)|
                    *p == id && s == source && *o == origin)
            {
                let recovered = self.play_book(id).and_then(|book| {
                    if book.current().map(|e| e.proposal) != formal { return Err(STALE); }
                    let mut preview = book.author_preview(origin, source)?;
                    if preview.is_none() && let Some(other) = formal.filter(|o| *o != origin) {
                        preview = book.author_preview(other, source)?;
                    }
                    preview.map(|saved| {
                        let comparison = book.current().map(|e|delta::Resolved::new(&e.spec,&saved.spec)).transpose()?;
                        Ok(Candidate {
                            project: id, branch: branch.clone(), source: saved.source, base,
                            proposal: saved.proposal, spec: saved.spec, ui: saved.ui, comparison,
                        })
                    }).transpose()
                });
                self.phone.playroom.checked_preview = Some((id, source.clone(), origin));
                match recovered {
                    Ok(saved) => self.phone.playroom.candidate = saved.or(frozen),
                    Err(e) => self.phone.playroom.error = Some(e),
                }
            }
        }
        let candidate = self
            .phone
            .playroom
            .candidate
            .as_ref()
            .filter(|p| filter != 2 && p.project == id && p.branch == *branch
                && self.view.range_context.as_ref().is_some_and(|v| v.0 == p.source));
        if let Some(c) = candidate {
            if let Some(t) = &c.ui {
                let description = t.definition.as_ref().map_or_else(
                    || gameplay::hud::copy::tr(i, "remove").to_owned(),
                    |v| {
                        format!(
                            "{} · {} · {} · {} pt",
                            gameplay::hud::copy::tr(i, "ui"),
                            v.title,
                            v.accent,
                            v.size
                        )
                    },
                );
                timeline::paragraph(ui, &description, 14., INK);
            }
            // 联合候选同时展示界面和玩法差异，避免界面信息遮掉关卡变化。
            if let (Some((_, _, Some(saved))), Some(values)) =
                (&self.phone.playroom.cache, &c.comparison)
                && saved.version == c.base
            {
                timeline::paragraph(ui, &delta::summary(saved, &c.spec, values, i), 13., MUTED);
            }
            if timeline::button_row(
                ui,
                "test-candidate",
                &format!("{} · {}", label("试玩候选", i), c.spec.title),
                true,
                idle,
            ) {
                open = Some(Some(c.clone()))
            }
        }
        if filter != 1 && let Some((_, _, Some(e))) = &self.phone.playroom.cache {
            if timeline::button_row(
                ui,
                "play-saved",
                &format!("{} · {} v{}", label("恢复进度", i), e.spec.title, e.version),
                false,
                idle,
            ) {
                open = Some(None)
            }
        }
        // 直接从对话打开相同的试玩会话与工作流。候选和已采用版本并存时明确标出目标。
        let flow_target = candidate.map(|c| c.spec.title.as_str()).or_else(|| {
            // 待处理栏没有候选时，不能把正式版入口伪装成候选。
            if filter == 1 { return None; }
            self.phone
                .playroom
                .cache
                .as_ref()?
                .2
                .as_ref()
                .map(|e| e.spec.title.as_str())
        });
        let goto_flow = flow_target.is_some_and(|title| {
            let source = if candidate.is_some() {
                "试玩候选"
            } else {
                "已采用"
            };
            let name = format!(
                "{} · {} · {}",
                gameplay::flow_copy::tr(i, "flow"),
                label(source, i),
                title
            );
            timeline::button_row(ui, "open-play-flow", &name, false, idle)
        });
        if goto_flow {
            open = Some(candidate.cloned());
        }
        if let Some(err) = self.phone.playroom.error {
            timeline::paragraph(ui, &format!("{} · {err}", label("暂不可用", i)), 13., AMBER)
        }
        if let Some(preview) = open {
            match self
                .play_book(id)
                .and_then(|book| Panel::new(book, preview))
                .and_then(|mut panel| {
                    if goto_flow {
                        panel.open_flow()?;
                    }
                    Ok(panel)
                }) {
                Ok(p) => {
                    self.phone.sheet = Sheet::None;
                    self.phone.playroom.panel = Some(p);
                    self.phone.playroom.error = None;
                    ui.ctx().request_repaint()
                }
                Err(e) => self.phone.playroom.error = Some(e),
            }
        }
    }
    pub(in crate::window) fn show_playroom(&mut self, ui: &mut Ui) -> bool {
        #[cfg(gg_android_fps)]
        if !self.fps.active() && self.show_fps_flow(ui) {
            return true;
        }
        if self.phone.playroom.panel.is_some() {
            // 试玩占用整帧，窗口末尾的返回处理不会执行。先交给当前子页，避免退出后再误退项目。
            let nav = crate::android_entry::take_back();
            let key =
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack));
            if nav || key {
                self.phone.back();
                ui.ctx().request_repaint();
                return true;
            }
            if self.show_resident_chat(ui) {
                return true;
            }
        }
        let play = &mut self.phone.playroom;
        let Some(panel) = &mut play.panel else {
            return false;
        };
        let valid = panel.preview.as_ref().is_none_or(|p| {
            self.view
                .range_context
                .as_ref()
                .is_some_and(|v| v.0 == p.source)
                && self.view.branch_id.as_deref() == Some(p.branch.as_str())
                && self
                    .view
                    .project_id
                    .as_deref()
                    .and_then(|s| Uuid::parse_str(s).ok())
                    == Some(p.project)
        });
        if let Some(connection) = &mut panel.online {
            if !valid || connection.draw(ui, self.map_copy.locale()) {
                panel.online = None;
            }
            return true;
        }
        if panel.sheet.is_some() {
            let scope = self
                .view
                .project_id
                .as_deref()
                .and_then(|id| Uuid::parse_str(id).ok())
                .zip(self.view.branch_id.as_ref())
                .zip(self.view.range_context.as_ref())
                .filter(|((id, branch), _)| {
                    valid
                        && panel.book.matches_scope(*id, branch)
                        && !self.view.read_only
                        && !self.busy
                        && (panel.preview.is_some() || play.candidate.is_none())
                })
                .map(|((id, b), v)| (id, b.clone(), v.0.clone()));
            panel.draw_flow(ui, self.map_copy.locale(), scope);
            if let Some(c) = &panel.preview
                && play
                    .candidate
                    .as_ref()
                    .is_none_or(|old| old.proposal != c.proposal)
            {
                // 从手改后的同一份草稿继续对话。离开试玩不会偷偷采用。
                play.candidate = Some(c.clone());
            }
            return true;
        }
        let preview = panel.preview.is_some();
        let leave = panel.draw(
            ui,
            self.map_copy.locale(),
            valid && !self.view.read_only && !self.busy,
        );
        if preview && panel.preview.is_none() {
            play.cache = None;
            play.candidate = None
        }
        if leave {
            play.panel = None;
            ui.ctx().request_repaint()
        }
        true
    }
}
// GPU 验收必须走应用的同一套本机模板、候选和运行面板。只使用新建临时目录。
#[cfg(test)]
pub(super) fn hud_capture(number: usize) -> impl FnMut(&mut Ui) {
    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let project = Uuid::new_v4();
    let path = std::env::temp_dir().join(format!("gamegen-hud-{project}"));
    std::fs::create_dir(&path).unwrap();
    let scratch = Scratch(path);
    let racing = number % 2 == 0;
    let (title, genre) = if racing { ("巡岛竞速", 19) } else { ("山谷护卫", 11) };
    let mut t = super::template::build(project, title, genre, AuthoringMode::Flat, 1).unwrap();
    // 仅固定测试关卡种子，横竖屏和面板必须来自同一布局与固定步。
    t.spec.seed = 19;
    if number == 33 || (number >= 34 && !racing) {
        t.spec.parameters.cooldown = Some(60);
    }
    // 旧工程没有任何菜单定义。只走实际平台输入和出口选择，既不写答案也不预置胜利帧。
    let ending = matches!(number, 46 | 47);
    if ending {
        t.spec = serde_json::from_value(serde_json::json!({
            "title":"守望灯塔","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,
            "parameters":{"pickups":1,"encounters":[{"chapter":1,"speaker":"领航员","line":"天亮了，你打算怎么办？",
              "choices":[{"label":"留下守塔","to":0,"epilogue":"暮色降临，海岬上又亮起了灯。第一艘归船顺着灯光驶入港湾。"},
                         {"label":"随船远航","to":0,"epilogue":"你把灯塔交给了学徒。三个月后，来自北岸的第一封信送到了岛上。"}]}]}
        })).unwrap();
    }
    let mut panel = Panel::new(Book::open(&scratch.0, project, "main").unwrap(),
        Some(Candidate {
            project, branch: "main".into(), source: "test".into(), base: 0,
            comparison: None, proposal: t.intent.origin, spec: t.spec,
            ui: Some(Draft { revision: 0, joint: true, definition: (!ending).then_some(t.ui) }),
        })).unwrap();
    if ending {
        for target in 1..=3 {
            let mut flight = Flight::begin(&panel.session, target);
            assert!(flight.is_some());
            while let Some(pad) = Flight::next(&mut flight, &panel.session, false) {
                assert!(panel.session.control(pad).unwrap());
            }
        }
        assert!(panel.session.control(Pad { press: Some(number - 46), ..Pad::default() }).unwrap());
        assert_eq!(panel.session.ending().unwrap().0, if number == 46 { "留下守塔" } else { "随船远航" });
    } else {
        panel.interface.capture_page(matches!(number, 26 | 27));
    }
    // 锦标赛与小队栏均从真实输入或正式会话命令构建，不给界面直接写积分和库存。
    if number >= 40 && racing && !ending {
        panel.input_step(Pad { press: Some(3), ..Pad::default() }).unwrap();
    }
    if matches!(number, 41 | 43 | 45) {
        use gameplay::career::Command::*;
        for cmd in [Learn(0), Learn(1), Specialize(0), Buy(0), Equip(0), Buy(2)] {
            panel.session.manage(cmd).unwrap();
        }
        if number == 45 { panel.session.manage(Cast).unwrap(); }
    }
    // 34 保留首个可操作画面；其余画面走与手柄相同的输入调度，冷却不直接赋值。
    for _ in 0..if number == 34 || ending { 0 } else if racing { 72 } else { 14 } {
        panel.input_step(Pad {
            axis: if racing { [0, -1000] } else { [1000, 0] },
            ..Pad::default()
        }).unwrap();
    }
    if matches!(number, 41 | 43) {
        panel.career.open = true;
        panel.career.gear = number == 43;
    }
    if number == 42 { panel.interface.pause(); }
    if number == 33 {
        // 用真实射击后的多位帧数验证窄栏，禁止直接给 HUD 赋值。
        for _ in 0..120 {
            if gameplay::hud::Field::ReadyIn.value(&panel.session, 0).unwrap() >= 10 {
                break;
            }
            panel.input_step(Pad {
                axis: [1000, 0],
                held: [true, false, false, false],
                ..Pad::default()
            }).unwrap();
        }
        assert!(gameplay::hud::Field::ReadyIn.value(&panel.session, 0).unwrap() >= 10);
    }
    let mut drew = 0;
    move |ui| {
        let _keep = &scratch;
        drew += 1;
        if (34..=39).contains(&number) && !racing && drew == 4 {
            for _ in 0..120 {
                panel.input_step(Pad {
                    axis: [1000, 0], held: [true, false, false, false], ..Pad::default()
                }).unwrap();
                if gameplay::hud::Field::ReadyIn.value(&panel.session, 0).unwrap() > 0 { break; }
            }
            assert_eq!(gameplay::hud::Field::ReadyIn.value(&panel.session, 0), Some(60));
        }
        if (30..=33).contains(&number) {
            flow_panel::capture_binding_editor(ui, &panel, number);
        } else {
            let lang = match number { 36 | 37 => 6, 38 | 39 => 0, _ => 1 };
            assert!(!panel.draw(ui, lang, false));
            if ending { assert!(panel.interface.draft.definition.is_none()); }
        }
        assert!(panel.error.is_none());
    }
}

struct Panel {
    book: Book,
    preview: Option<Candidate>,
    spec: Spec,
    starts: Vec<usize>,
    session: Session,
    interface: hud::State,
    career: career_ui::Sheet,
    online: Option<online_panel::Online>,
    sheet: Option<flow_panel::Sheet>,
    conversation: Option<resident_panel::Conversation>,
    running: bool,
    clock: Instant,
    acc: f32,
    edge: Option<usize>,
    // 平台允许跳跃与攻击独立触发，两个短按可能同时落在同一固定步之前。
    pending_keys: [bool; 3],
    touch: HashMap<u64, Pos2>,
    confirm: Option<(&'static str, Instant)>,
    error: Option<&'static str>,
    saved: u32,
    played: bool,
    selection: Option<gameplay::board_pick::Selection>,
    walk: Option<Walk>,
    flight: Option<Flight>,
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_template_requires_bound_branch_project_and_roots() {
        let id = Uuid::new_v4();
        let mut t = crate::window::phone_dialogue::template::build(
            id, "跳跃", 5, AuthoringMode::Flat, 1
        ).unwrap();
        let branch = Uuid::new_v4();
        let key = branch.to_string();
        let roots = Some((t.intent.settings, t.intent.scene));
        assert!(Candidate::from_template(&t, id, &key, "snap", roots).is_none());
        t.branch = Some(branch);
        assert!(Candidate::from_template(&t, id, &key, "snap", None).is_none());
        assert!(Candidate::from_template(&t, id, "other", "snap", roots).is_none());
        assert!(Candidate::from_template(&t, Uuid::new_v4(), &key, "snap", roots).is_none());
        assert!(Candidate::from_template(&t, id, &key, "", roots).is_none());
        let c = Candidate::from_template(&t, id, &key, "snap", roots).unwrap();
        assert_eq!(c.proposal, t.intent.origin);
        assert_eq!(c.base, 0);
        assert_eq!(c.ui.unwrap().definition, Some(t.ui));
    }
    #[test]
    fn chat_bubble_keeps_user_text_and_only_folds_bound_gameplay() {
        let command = "设置第1关场景向导：风桥问路。当前设置为旧村";
        let full = bind_prompt(command, None, 7, "2D");
        assert_eq!(chat_request(&full), command);
        assert_eq!(chat_request(command), command);
        for plain in [
            "询问。当前设置为2D。试玩基线 v7",
            "制作玩法：风桥。当前设置为2D。试玩基线 v7a",
        ] {
            assert_eq!(chat_request(plain), plain);
        }
    }
    #[test]
    fn resident_roundtrip_keeps_old_guide_permissions_and_separates_real_text() {
        use blueprint::{ReceiptSchema, append, guide_edit, resident_edit};
        for view in ["Side", "Isometric", "Spatial"] {
            let raw = format!(
                r#"{{"title":"晨风","genre":5,"view":"{view}","seed":1,"difficulty":1,"length":2}}"#
            );
            let prior = blueprint::parse(&raw).unwrap();
            let bind = |command: &str, spec: &Spec| bind_prompt(command, Some(spec), 0, view);
            let guide = bind("设置第1关场景向导：问路", &prior);
            let old = ReceiptSchema::Guide(guide_edit::Mode::SetOne);
            let answer = r#"{"guides":[{"chapter":1,"speaker":"小羽","greeting":"你好","topics":[{"label":"方向","reply":"向东"}]}]}"#;
            let original = append::resolve(&guide, answer, old).unwrap();
            let msg = bind("设置居民生活：第一关巡守", &original);
            let revision =
                ReceiptSchema::identify(&resident_edit::schema(resident_edit::Mode::Set)).unwrap();
            assert_eq!(
                crate::project_dialogue::production::instructions(&msg),
                resident_edit::instructions(resident_edit::Mode::Set)
            );
            assert!(blueprint::requested(&msg) && resident_edit::check(&msg));
            let answer_life = r#"{"residents":[{"chapter":1,"faction":"守桥队","rival":"山盟","job":"巡守","pace":20}]}"#;
            let updated = append::resolve(&msg, answer_life, revision).unwrap();
            let forged = serde_json::json!({"guides":updated.parameters.guides}).to_string();
            assert!(append::resolve(&guide, &forged, old).is_err());
            let rename = bind("调整第1关场景向导：修改问候", &updated);
            let changed = append::resolve(&rename, &answer.replace("你好", "你来了"), old).unwrap();
            assert_eq!(
                changed.parameters.guides.as_ref().unwrap()[0].life,
                updated.parameters.guides.as_ref().unwrap()[0].life
            );
            let game = changed.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
            let mut s = game.start(Uuid::new_v4()).unwrap();
            let q = "这座桥上有谁？";
            assert!(s.resident_prompt(q).is_none());
            let press = s.talk_slot();
            assert!(
                s.control(Pad {
                    press,
                    ..Default::default()
                })
                .unwrap()
            );
            let prompt = s.resident_prompt(q).unwrap();
            assert!(prompt.contains(q) && prompt.contains("巡守"));
            assert!(!blueprint::requested(&prompt));
            assert_eq!(
                crate::project_dialogue::production::instructions(&prompt),
                gameplay::resident_chat::TASK
            );
            assert!(crate::opencode_agent::android::check_prompt(&prompt).is_ok());
            assert!(ReceiptSchema::identify(&gameplay::resident_chat::schema()).is_none());
            let expected = s.cursor();
            let request = gameplay::Request {
                expected,
                action: gameplay::Action::Story(gameplay::story::Action::Chat {
                    scene: 0,
                    question: q.into(),
                    answer: "还有个守夜人。".into(),
                }),
            };
            assert!(s.advance(&request).is_ok());
            assert!(
                s.resident_prompt("谁？")
                    .unwrap()
                    .contains("还有个守夜人。")
            );
            assert!(s.resident_prompt("https://invalid").is_none());
        }
    }

    #[test]
    fn guide_edit_is_bound_and_does_not_take_over_the_covering_chapter() {
        use blueprint::{ReceiptSchema, append, guide_edit};
        let raw = r#"{"title":"旅人","genre":5,"view":"Side","seed":1,"difficulty":1,"length":2}"#;
        let prior = blueprint::parse(raw).unwrap();
        let request = bind_prompt("设置第1关场景向导：问路", Some(&prior), 2, "2D");
        let mode = guide_edit::Mode::SetOne;
        assert!(blueprint::requested(&request) && guide_edit::check(&request));
        assert_eq!(
            crate::project_dialogue::production::instructions(&request),
            guide_edit::instructions(mode)
        );
        let answer = r#"{"guides":[{"chapter":1,"speaker":"小羽","greeting":"你好","topics":[{"label":"方向","reply":"向东"}]}]}"#;
        let revision = ReceiptSchema::identify(&guide_edit::schema(mode)).unwrap();
        let spec = append::resolve(&request, answer, revision).unwrap();
        let forged = serde_json::to_string(&spec).unwrap();
        assert!(blueprint::parse(&forged).is_err());
        assert!(append::resolve(&request, answer, ReceiptSchema::Current).is_err());
        let change = bind_prompt("调整玩法：难度提高", Some(&spec), 2, "2D");
        assert!(append::resolve(&change, answer, revision).is_err());
        let next = append::resolve(
            &change,
            &raw.replace("difficulty\":1", "difficulty\":2"),
            ReceiptSchema::Current,
        )
        .unwrap();
        assert_eq!(next.parameters.guides, spec.parameters.guides);
        assert_eq!(next.difficulty, 2);
    }

    #[test]
    fn guide_pauses_motion_and_clears_latched_combat_on_every_exchange() {
        // 用现行手机面板走完一次短按和离开；第一帧没有固定步也必须接住，不能残留攻击。
        for (genre, index) in [(4, 3), (5, 2)] {
            let raw = format!(
                r#"{{"title":"晨星","genre":{genre},"view":"Isometric","seed":3,"difficulty":2,"length":2}}"#
            );
            let mut spec = blueprint::parse(&raw).unwrap();
            if genre == 4 {
                spec.parameters.guard_count = Some(1);
            }
            let request = bind_prompt("设置第1关场景向导：问路", Some(&spec), 0, "2.5D");
            let answer = r#"{"guides":[{"chapter":1,"speaker":"小羽","greeting":"你好","topics":[{"label":"方向","reply":"向东"},{"label":"信件","reply":"在桥上"}]}]}"#;
            let spec = blueprint::append::resolve(
                &request,
                answer,
                blueprint::ReceiptSchema::Guide(blueprint::guide_edit::Mode::SetOne),
            )
            .unwrap();
            let project = Uuid::new_v4();
            let root = std::env::temp_dir().join(format!("playroom-{project}"));
            std::fs::create_dir(&root).unwrap();
            let book = Book::open(&root, project, "main").unwrap();
            let c = Candidate {
                ui: None,
                project,
                branch: "main".into(),
                source: "s".into(),
                base: 0,
                comparison: None,
                proposal: Uuid::new_v4(),
                spec,
            };
            let mut p = Panel::new(book, Some(c)).unwrap();
            let tick = |s: &Session| match s.active().1 {
                gameplay::Frame::Platform(body) => body.tick,
                _ => panic!(),
            };
            let start = tick(&p.session);
            assert_eq!(p.session.talk_slot(), Some(index));
            p.pending_keys = [true; 3];
            p.flight = Flight::begin(&p.session, 1);
            for (k, open) in [
                (index, true),
                (0, true),
                (1, true),
                (2, false),
                (index, true),
            ] {
                p.running = true;
                p.advance_by(
                    Pad {
                        press: Some(k),
                        ..Pad::default()
                    },
                    0.,
                );
                assert!(p.error.is_none() && !p.running);
                assert!(p.flight.is_none() && p.pending_keys == [false; 3]);
                assert_eq!(p.session.talking(), open);
                assert_eq!(tick(&p.session), start);
            }
            let gameplay::Frame::Story(st) = p.session.frame() else {
                panic!()
            };
            assert_eq!(st.guide_read.get(&0), Some(&3));
            assert_eq!(st.guide_topic, None);
            drop(p);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }

    #[test]
    fn encounter_receipts_preserve_older_edits_and_reject_unconfirmed_rerouting() {
        use blueprint::{ReceiptSchema, append, encounter_edit as edit};
        let raw = r#"{"title":"港口","genre":5,"view":"Side","seed":1,"difficulty":1,"length":2}"#;
        let mut spec = blueprint::parse(raw).unwrap();
        spec.chapters = vec![spec.clone(), spec.clone()];
        let revised = bind_prompt("设置第1关剧情对话：走哪条路", Some(&spec), 4, "2D");
        let receipt = edit::schema(edit::Mode::SetOne);
        assert!(blueprint::requested(&revised) && edit::check(&revised));
        assert_eq!(
            crate::project_dialogue::production::instructions(&revised),
            edit::instructions(edit::Mode::SetOne)
        );
        assert!(revised.len() + edit::instructions(edit::Mode::SetOne).len() + 3 <= 4096);
        let response = r#"{"encounters":[{"chapter":1,"speaker":"船长","line":"怎么走？","choices":[{"label":"顺路","to":2},{"label":"直达","to":3}]}]}"#;
        let next = append::resolve(
            &revised,
            response,
            ReceiptSchema::identify(&receipt).unwrap(),
        )
        .unwrap();
        let forged = serde_json::to_string(&next).unwrap();
        assert!(blueprint::parse(&forged).is_err());
        assert!(append::resolve(&revised, response, ReceiptSchema::Current).is_err());
        assert!(
            append::resolve(
                &revised,
                response,
                ReceiptSchema::Chain(blueprint::chain_edit::Mode::Create)
            )
            .is_err()
        );
        let normal = bind_prompt("调整玩法：提高第一关难度", Some(&next), 4, "2D");
        spec.difficulty = 2;
        let edited = append::resolve(
            &normal,
            &serde_json::to_string(&spec).unwrap(),
            ReceiptSchema::Current,
        )
        .unwrap();
        assert_eq!(edited.parameters.encounters, next.parameters.encounters);
        assert_eq!(edited.difficulty, 2);
        let add = bind_prompt("设置第3关剧情对话：告别", Some(&next), 4, "2D");
        let with_last=append::resolve(&add,r#"{"encounters":[{"chapter":3,"speaker":"船长","line":"到港。","choices":[{"label":"下船","to":0}]}]}"#,ReceiptSchema::Encounter(edit::Mode::SetOne)).unwrap();
        assert!(!append::check(&bind_prompt(
            "追加一关：下一站",
            Some(&with_last),
            4,
            "2D"
        )));
        assert!(append::check(&bind_prompt(
            "追加一关：下一站",
            Some(&next),
            4,
            "2D"
        )));
    }
    #[test]
    fn chain_commands_are_scoped_to_the_original_game_and_edit_type() {
        use blueprint::{ReceiptSchema, append, chain_edit as edit};
        let orig=blueprint::parse(r#"{"title":"岗亭","genre":6,"view":"Top","seed":1,"difficulty":1,"length":2,"parameters":{"questKills":1,"questLetters":1,"questXp":200},"chapters":[{"title":"码头","genre":5,"view":"Side","seed":2,"difficulty":1,"length":2,"parameters":{"pickups":1}}]}"#).unwrap();
        let text = bind_prompt("替换委托为任务链：守卫、收信、交信", Some(&orig), 1, "2D");
        let response = r#"{"steps":[{"chapter":1,"goal":"kill","count":1,"xp":50},{"chapter":2,"goal":"collect","count":1,"xp":50},{"chapter":2,"goal":"deliver","count":1,"xp":100}]}"#;
        let rev = |m| ReceiptSchema::identify(&edit::schema(m)).unwrap();
        assert!(blueprint::requested(&text) && edit::check(&text));
        assert!(
            text.len() + crate::project_dialogue::production::instructions(&text).len() + 3 <= 4096
        );
        for m in [edit::Mode::Create, edit::Mode::Remove, edit::Mode::Update] {
            assert!(append::resolve(&text, response, rev(m)).is_err());
        }
        let replace = rev(edit::Mode::ReplaceQuest);
        let next = append::resolve(&text, response, replace).unwrap();
        assert_eq!(next.chapters, orig.chapters);
        assert_eq!(next.parameters.quest_xp, None);
        assert_eq!(next.parameters.quest_chain.as_ref().unwrap().len(), 3);
        assert!(blueprint::parse(&serde_json::to_string(&next).unwrap()).is_err());
        assert!(append::resolve(&text, response, ReceiptSchema::Current).is_err());
        assert!(!edit::check(&bind_prompt(
            "设置任务链：收信",
            Some(&orig),
            0,
            "2D"
        )));
        assert!(!edit::check(&bind_prompt(
            "设置任务链：收信",
            None,
            0,
            "2D"
        )));
        for bad in [
            response.replace("collect", "kill"),
            response.replace("steps", "tasks"),
            response.replacen("50", "0", 1),
            response.replace("steps", "title\":\"换名\",\"steps"),
            response.replace("deliver", "Deliver"),
            response.replace("\"kill\"", "{\"kill\":null}"),
            response.replace(
                r#"{"chapter":1,"goal":"kill","count":1,"xp":50}"#,
                r#"[1,"kill",1,50]"#,
            ),
        ] {
            assert!(append::resolve(&text, &bad, replace).is_err());
        }
        let update = bind_prompt("调整任务链：最后一步经验为150", Some(&next), 1, "2D");
        let changed = append::resolve(
            &update,
            &response.replace("100", "150"),
            rev(edit::Mode::Update),
        )
        .unwrap();
        assert_eq!(changed.parameters.quest_chain.as_ref().unwrap()[2].xp, 150);
        let remove = bind_prompt("移除任务链：保留关卡", Some(&next), 1, "2D");
        let clear =
            append::resolve(&remove, r#"{"remove":true}"#, rev(edit::Mode::Remove)).unwrap();
        assert!(clear.parameters.quest_chain.is_none());
        let add = bind_prompt("设置任务链：收信", Some(&clear), 1, "2D");
        assert_eq!(
            append::resolve(&add, response, rev(edit::Mode::Create)).unwrap(),
            next
        );
    }
    #[test]
    fn append_is_bound_to_the_authorized_edit_and_exact_prior() {
        use blueprint::{ReceiptSchema, append};
        let original = blueprint::parse(
            r#"{"title":"守门","genre":6,"view":"Top","difficulty":2,"length":2,"seed":8}"#,
        )
        .unwrap();
        let letter = r#"{"chapter":{"title":"飞信","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":2,"parameters":{"pickups":1}},"quest":{"kills":1,"letters":1,"xp":200}}"#;
        let fight = r#"{"chapter":{"title":"登顶","genre":4,"view":"Spatial","seed":9,"difficulty":1,"length":2,"parameters":{"guardCount":1,"damage":30}}}"#;
        let first = bind_prompt("追加关卡并新增委托：收信", Some(&original), 3, "2D");
        let revision = ReceiptSchema::identify(&append::schema(true)).unwrap();
        assert!(blueprint::requested(&first) && append::check(&first));
        assert_eq!(bind_prompt(&first, Some(&original), 3, "2D"), first);
        assert!(append::resolve(&first, letter, ReceiptSchema::Current).is_err());
        assert!(
            blueprint::parse_receipt(&serde_json::to_string(&original).unwrap(), revision).is_err()
        );
        assert!(append::resolve(&first, letter, ReceiptSchema::Append(false)).is_err());
        let two = append::resolve(&first, letter, revision).unwrap();
        assert_eq!(two.chapters.len(), 1);
        assert!(!append::check(&bind_prompt(&first, Some(&two), 3, "2D")));
        let second = bind_prompt("追加关卡：登顶", Some(&two), 3, "2D");
        let regular = ReceiptSchema::identify(&append::schema(false)).unwrap();
        let result = append::resolve(&second, fight, regular).unwrap();
        assert_eq!(result.chapters.len(), 2);
        assert_eq!(result.chapters[0], two.chapters[0]);
        assert_eq!(result.parameters.quest_xp, Some(200));
        assert_eq!(result.chapters[1].parameters.damage, Some(30));
        assert!(!append::check(&bind_prompt(
            "追加关卡：登顶",
            None,
            0,
            "2D"
        )));
        assert!(!append::check(&second.replace("基线 v3", "基线 v03")));
        assert!(!append::check(
            &second.replace("当前设置为{", "当前设置为 {")
        ));
        for (t, q) in [(&first, true), (&second, false)] {
            let rules = crate::project_dialogue::production::instructions(t);
            assert_eq!(rules, append::instructions(q));
            assert!(t.len() + rules.len() + 3 <= 4096);
        }
    }
    #[test]
    fn quest_only_adjustments_cannot_rewrite_a_sibling_or_hide_an_unchanged_response() {
        let mut first = blueprint::parse(
            r#"{"title":"过桥","genre":6,"view":"Top","difficulty":2,"length":2,"seed":8}"#,
        )
        .unwrap();
        for count in 0..2 {
            if count == 1 {
                first.chapters.push(first.clone());
            }
            let bound = bind_prompt(
                "调整玩法：只增加跨关委托，击倒一名守卫奖励100经验",
                Some(&first),
                0,
                "2D",
            );
            let mut quest = first.clone();
            quest.parameters.quest_kills = Some(1);
            quest.parameters.quest_xp = Some(100);
            assert!(check_chapter_edit(&bound, &quest).is_ok());
            assert_eq!(check_chapter_edit(&bound, &first), Err(STALE));
            let adjust = bind_prompt("调整玩法：只改委托奖励为200经验", Some(&quest), 1, "2D");
            let mut changed = quest.clone();
            changed.parameters.quest_xp = Some(200);
            assert!(check_chapter_edit(&adjust, &changed).is_ok());
            changed.parameters.quest_kills = Some(2);
            assert_eq!(check_chapter_edit(&adjust, &changed), Err(STALE));
            changed.parameters.quest_kills = Some(1);
            if count == 1 {
                changed.chapters[0].seed += 1;
            } else {
                changed.parameters.damage = Some(44);
            }
            assert_eq!(check_chapter_edit(&adjust, &changed), Err(STALE));
        }
    }
    // 使用真实的模板、项目和分支绑定，只有确认后才允许写入临时工程。
    #[cfg(any(target_os = "android", target_os = "linux"))]
    #[test]
    fn party_and_race_templates_require_trial_then_confirm_and_reopen() {
        for genre in [11, 19] {
            let project = Uuid::new_v4();
            let branch = Uuid::new_v4();
            let key = branch.to_string();
            let path = std::env::temp_dir().join(format!("gamegen-trial-{project}"));
            std::fs::create_dir(&path).unwrap();
            let mut t = super::super::template::build(
                project, "远征", genre, AuthoringMode::Flat, 1,
            ).unwrap();
            t.branch = Some(branch);
            let roots = Some((t.intent.settings, t.intent.scene));
            let c = Candidate::from_template(&t, project, &key, "snap", roots).unwrap();
            let mut panel = Panel::new(Book::open(&path, project, &key).unwrap(), Some(c)).unwrap();
            panel.save().unwrap();
            assert!(panel.book.current().is_none());
            let pad = || Pad {
                axis: if genre == 19 { [0, -1000] } else { [1000, 0] },
                ..Pad::default()
            };
            panel.input_step(pad()).unwrap();
            panel.save().unwrap();
            assert!(panel.book.current().is_none());
            panel.save().unwrap();
            assert!(panel.preview.is_none() && panel.book.current().is_some());
            if genre == 11 {
                use gameplay::career::Command::*;
                for order in [Learn(0), Learn(1), Specialize(0), Buy(1), Equip(1), Cast] {
                    panel.session.manage(order).unwrap();
                }
            }
            for _ in 0..30 {
                panel.input_step(pad()).unwrap();
            }
            panel.save().unwrap();
            let log = panel.session.save().unwrap();
            drop(panel);
            let again = Panel::new(Book::open(&path, project, &key).unwrap(), None).unwrap();
            assert_eq!(again.session.save().unwrap(), log);
            if genre == 11 {
                let roster = again.session.roster().unwrap();
                assert!(roster.wearing(1) && roster.class == Some(0) && roster.active > 0);
            }
            assert_eq!(again.interface.draft.definition, Some(t.ui));
            drop(again);
            std::fs::remove_dir_all(path).unwrap();
        }
    }

    #[test]
    fn single_level_edits_do_not_reset_hand_tuned_jump() {
        let mut prior = blueprint::parse(
            r#"{"title":"风阶","genre":5,"view":"Side","difficulty":1,"length":2,"seed":7}"#,
        ).unwrap();
        prior.parameters.jump_speed = Some(194);
        let text = bind_prompt("调整玩法：只修改第 1 关难度为3", Some(&prior), 0, "2D");
        let mut next = prior.clone();
        next.difficulty = 3;
        assert!(check_chapter_edit(&text,&next).is_ok());
        next.parameters.jump_speed = None;
        assert_eq!(check_chapter_edit(&text,&next),Err(STALE));
    }

    #[test]
    fn chapter_edits_keep_the_confirmed_order_and_other_settings() {
        let mut prior = blueprint::parse(
            r#"{"title":"风阶","genre":5,"view":"Side","difficulty":1,"length":2,"seed":7}"#,
        )
        .unwrap();
        prior.chapters.push(prior.clone());
        let text = bind_prompt("调整玩法：只改第二关的难度为3", Some(&prior), 1, "2D");
        let mut next = prior.clone();
        next.chapters[0].difficulty = 3;
        assert!(check_chapter_edit(&text, &next).is_ok());
        next.seed = 46;
        assert!(check_chapter_edit(&text, &next).is_err());
        next.seed = 7;
        next.chapters[0].length = 3;
        assert!(check_chapter_edit(&text, &next).is_err());
        next.chapters.clear();
        assert!(check_chapter_edit(&text, &next).is_err());
        let general = bind_prompt("调整玩法：增加起跳缓冲", Some(&prior), 1, "2D");
        assert!(check_chapter_edit(&general, &next).is_err());
        assert_eq!(text, bind_prompt(&text, Some(&prior), 1, "2D"));
    }
    #[test]
    fn qualified_parameter_edits_do_not_grant_sibling_writes() {
        let mut old = blueprint::parse(
            r#"{"title":"驿站","genre":11,"view":"Top","difficulty":2,"seed":7,"length":2}"#,
        )
        .unwrap();
        old.chapters.push(old.clone());
        let input = bind_prompt("调整玩法：请只修改第2关的伤害为45", Some(&old), 0, "2D");
        let mut new = old.clone();
        new.chapters[0].parameters.damage = Some(45);
        assert!(check_chapter_edit(&input, &new).is_ok());
        new.parameters.damage = Some(45);
        assert!(check_chapter_edit(&input, &new).is_err());
    }
    #[test]
    fn striking_during_a_tap_jump_preserves_its_trajectory_and_fast_inputs() {
        let spec=blueprint::parse(r#"{"title":"云台","genre":4,"view":"Side","difficulty":1,"seed":5,"length":2,"parameters":{"guardCount":1}}"#).unwrap();
        let project = Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("playroom-{project}"));
        std::fs::create_dir(&root).unwrap();
        let mut p = Panel::new(
            Book::open(&root, project, "main").unwrap(),
            Some(Candidate {
                ui: None,
                project,
                branch: "main".into(),
                source: "s".into(),
                base: 0,
                comparison: None,
                proposal: Uuid::new_v4(),
                spec,
            }),
        )
        .unwrap();
        p.flight = Flight::begin(&p.session, 1);
        assert!(p.flight.is_some());
        p.input_step(Pad::default()).unwrap();
        p.input_step(Pad {
            press: Some(2),
            ..Default::default()
        })
        .unwrap();
        let gameplay::Frame::Platform(s) = p.session.active().1 else {
            panic!()
        };
        assert_eq!(s.vertical, 166);
        assert_eq!(s.battle.as_ref().unwrap().swing, 1);
        assert!(p.flight.is_some());
        for _ in 0..80 {
            if p.flight.is_none() {
                break;
            }
            p.input_step(Pad::default()).unwrap()
        }
        let gameplay::Frame::Platform(s) = p.session.active().1 else {
            panic!()
        };
        assert_eq!(s.support, Some(1));
        // 显示帧的推进量由测试固定，不依赖设备帧率。
        p.running = true;
        p.advance_by(
            Pad {
                press: Some(0),
                ..Default::default()
            },
            0.,
        );
        p.advance_by(
            Pad {
                press: Some(2),
                ..Default::default()
            },
            0.,
        );
        p.advance_by(Pad::default(), 1. / 60.);
        let gameplay::Frame::Platform(s) = p.session.active().1 else {
            panic!()
        };
        assert!(s.jump_held && s.vertical > 0);
        assert_eq!(s.battle.as_ref().unwrap().swing, 1);
        p.pause();
        assert_eq!(p.pending_keys, [false; 3]);
        drop(p);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn first_press_after_paused_finish_transitions_even_without_a_fixed_step() {
        // 直接从作者输入开局，第一关每次出一个合法订单动作。真实手机在刚恢复时没有补步时间。
        let spec=blueprint::parse(r#"{"title":"作坊","genre":1,"view":"Top","difficulty":1,"seed":7,"length":2,"chapters":[{"title":"旗","genre":5,"view":"Side","difficulty":1,"seed":7,"length":2},{"title":"驿站","genre":1,"view":"Top","difficulty":1,"seed":7,"length":2}]}"#).unwrap();
        let project = Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("playroom-{project}"));
        std::fs::create_dir(&root).unwrap();
        let book = Book::open(&root, project, "main").unwrap();
        let c = Candidate {
            ui: None,
            project,
            branch: "main".into(),
            source: "s".into(),
            base: 0,
            comparison: None,
            proposal: Uuid::new_v4(),
            spec,
        };
        let mut panel = Panel::new(book, Some(c)).unwrap();
        let tap = Pad {
            press: Some(0),
            ..Pad::default()
        };
        for _ in 0..40 {
            if panel.boundary() {
                break;
            }
            panel.input_step(tap).unwrap();
        }
        panel.input_step(tap).unwrap();
        assert_eq!(panel.session.scene_index(), 1);
        for b in 1..=3 {
            let mut flight = Flight::begin(&panel.session, b);
            while let Some(p) = Flight::next(&mut flight, &panel.session, false) {
                panel.input_step(p).unwrap();
            }
        }
        assert!(panel.boundary());
        panel.pause();
        panel.touch.insert(3, egui::Pos2::ZERO);
        let before = panel.session.cursor();
        panel.clock = Instant::now();
        panel.running = true;
        panel.advance(tap);
        assert_eq!(panel.session.scene_index(), 2);
        assert_eq!(panel.session.cursor().sequence, before.sequence + 1);
        assert!(!panel.running && panel.touch.is_empty() && panel.edge.is_none());
        drop(panel);
        std::fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn dialogue_rebinds_once_and_honors_message_limit() {
        let mut spec = Spec {
            title: "远方".into(),
            genre: 1,
            seed: 42,
            difficulty: 2,
            length: 3,
            view: gameplay::View::Isometric,
            parameters: Default::default(),
            chapters: vec![],
        };
        spec.parameters.batch_minutes = Some(27);
        let input = "调整玩法：只将时间改为二十分钟";
        let prompt = bind_prompt(input, Some(&spec), 4, "2D");
        assert!(prompt.contains("batchMinutes=27"));
        assert_eq!(prompt, bind_prompt(&prompt, Some(&spec), 4, "2D"));
        let updated = bind_prompt(&prompt, None, 0, "2D");
        assert!(!updated.contains("远方"));
        assert!(updated.ends_with("v0"));
        assert!(crate::project_dialogue::production::requested(&prompt));
        assert!(prompt.len() + blueprint::TASK.len() + 3 <= 4096);
    }
}
impl Panel {
    fn new(book: Book, preview: Option<Candidate>) -> Result<Self> {
        let (spec, session) = if let Some(p) = &preview {
            (
                {
                    // 读卡到点击之间也可能有新的采用回执，过期对比不得进入试玩。
                    if book.current().map_or(0, |e| e.version) != p.base {
                        return Err(STALE);
                    }
                    p.spec.clone()
                },
                p.spec.game(p.project, p.proposal)?.start(Uuid::new_v4())?,
            )
        } else {
            (book.current().ok_or(STALE)?.spec.clone(), book.resume()?)
        };
        let interface = hud::State::open(&book, preview.as_ref(), &spec)?;
        let saved = session.cursor().sequence;
        Ok(Self {
            interface,
            career: Default::default(),
            book,
            preview,
            starts: spec.chapter_starts()?,
            spec,
            session,
            running: false,
            clock: Instant::now(),
            acc: 0.,
            edge: None,
            pending_keys: [false; 3],
            online: None,
            sheet: None,
            conversation: None,
            touch: HashMap::new(),
            confirm: None,
            error: None,
            saved,
            played: false,
            selection: None,
            walk: None,
            flight: None,
        })
    }
    fn pause(&mut self) {
        self.running = false;
        self.acc = 0.;
        self.edge = None;
        self.pending_keys = [false; 3];
        self.walk = None;
        self.flight = None;
        self.touch.clear()
    }
    fn twice(&mut self, k: &'static str) -> bool {
        if self
            .confirm
            .is_some_and(|(key, t)| k == key && t.elapsed().as_secs() < 5)
        {
            self.confirm = None;
            return true;
        }
        self.confirm = Some((k, Instant::now()));
        false
    }
    fn dirty(&self) -> bool {
        self.preview.is_none() && self.saved != self.session.cursor().sequence
    }
    fn leave(&mut self) -> bool {
        self.pause();
        !self.dirty() || self.twice("退出试玩")
    }
    fn restart(&mut self) -> Result<()> {
        self.session = match &self.preview {
            Some(p) => p.spec.game(p.project, p.proposal)?.start(Uuid::new_v4())?,
            None => self.book.restart()?,
        };
        self.interface.reset();
        self.played = false;
        self.selection = None;
        self.saved = u32::MAX;
        self.error = None;
        Ok(())
    }
    fn save(&mut self) -> Result<()> {
        self.pause();
        if let Some(c) = self.preview.clone() {
            if !self.played || !self.twice("采用玩法") {
                return Ok(());
            }
            // 纯界面修改只发布附属修订，不触碰既有进度。联合候选最后才发布玩法簿可见指针。
            match c.ui.or_else(|| {
                self.interface
                    .draft
                    .definition
                    .is_some()
                    .then(|| self.interface.draft.clone())
            }) {
                Some(Draft {
                    joint: false,
                    revision,
                    definition,
                }) => {
                    if self.book.current().is_none_or(|e| e.spec != c.spec) {
                        return Err(STALE);
                    }
                    self.book
                        .adopt_ui(c.base, revision, c.proposal, definition)?;
                }
                Some(Draft {
                    joint: true,
                    definition: Some(v),
                    ..
                }) => {
                    self.book
                        .adopt_with_ui(c.base, &c.source, c.proposal, c.spec, v)?;
                }
                _ => {
                    self.book.adopt(c.base, &c.source, c.proposal, c.spec)?;
                }
            }
            self.interface = hud::State::open(&self.book, None, &self.spec)?;
            self.session = self.book.resume()?;
            self.selection = None;
            self.preview = None;
            self.confirm = None;
        } else {
            self.book.checkpoint(&self.session)?
        }
        self.saved = self.session.cursor().sequence;
        self.error = None;
        Ok(())
    }
    // 只有主动改变移动方式才抢占点跳。空中攻击沿用原路线，不能因松开合成跳跃键而截短飞行。
    fn steer(&self, p: Pad) -> bool {
        let takes_motion = p.axis != [0; 2]
            || p.other != [0; 2]
            || p.press.is_some_and(|n| n != 2)
            || p.held[0]
            || p.held[1]
            || p.held[3];
        takes_motion
            || ((p.press == Some(2) || p.held[2])
                && !matches!(self.session.active().0,gameplay::Rules::Platform(r) if r.combat.is_some()))
    }
    // AI 回合和空转帧不算用户试玩，拒绝只靠流逝时间解锁采用。
    fn input_step(&mut self, p: Pad) -> Result<()> {
        let manual =
            p.press.is_some() || p.held.iter().any(|v| *v) || p.axis != [0; 2] || p.other != [0; 2];
        let available = !self.session.turn_based() || !self.session.commands().is_empty();
        let steer = self.steer(p);
        let jump = Flight::next(&mut self.flight, &self.session, steer).map(|mut planned| {
            planned.held[2] = p.press == Some(2) || p.held[2];
            planned
        });
        let pos = |session: &Session, walk: &Option<Walk>| match (session.active().1, walk) {
            (gameplay::Frame::Arena(v), Some(w)) => Some(w.from(v)),
            _ => None,
        };
        let before = pos(&self.session, &self.walk);
        let scene = self.session.scene_index();
        let deaths = |session: &Session| match session.active().1 {
            gameplay::Frame::Platform(s) if s.battle.is_some() => Some(s.failures),
            _ => None,
        };
        let prior_deaths = deaths(&self.session);
        let was_retry = self.session.retry_scene();
        let changed = Walk::control(&mut self.walk, &mut self.session, jump.unwrap_or(p))?;
        if changed
            && (scene != self.session.scene_index()
                || was_retry
                || deaths(&self.session) != prior_deaths)
        {
            // 转场后先画一帧新场景。旧的补步、自动寻路、选区和双人触点均在此结束。
            self.pause();
            self.selection = None;
            self.clock = Instant::now();
            self.confirm = None;
            self.error = None;
            self.played |= manual;
            return Ok(());
        }
        // 被队友占住时空等也会推进时钟，只有实际位移才计为自动行走。
        let moved = before
            .zip(pos(&self.session, &self.walk))
            .is_some_and(|(a, b)| a != b);
        self.played |= (manual || moved || jump.is_some()) && available && changed;
        Ok(())
    }
    fn boundary(&self) -> bool {
        self.session.retry_scene()
            || self.session.talking()
            || matches!(self.session.frame(),gameplay::Frame::Story(st) if !st.available.is_empty())
    }
    fn advance(&mut self, pad: Pad) {
        let dt = self.clock.elapsed().as_secs_f32();
        self.clock = Instant::now();
        self.advance_by(pad, dt)
    }
    fn advance_by(&mut self, pad: Pad, dt: f32) {
        if !self.running {
            return;
        }
        // 系统切后台不补算离开期间的输入，触点和短按边沿都要清掉。
        if dt > 0.5 {
            self.pause();
            return;
        }
        // 出口和重试是离散命令。暂停后第一帧 dt 可能为零，此时等固定步会丢掉按下沿。
        // 交谈是一次离散点击。按下时就按当前已提交位置复核，避免先补物理步再误触攻击。
        if self.boundary() || (pad.press.is_some() && self.session.talk_slot() == pad.press) {
            if pad.press.is_some()
                && let Err(e) = self.input_step(pad)
            {
                self.error = Some(e)
            }
            self.pause();
            return;
        }
        if self.session.turn_based() {
            if pad.press.is_none() && self.acc < 0.30 {
                self.acc += dt;
                return;
            }
            self.acc = 0.;
            if let Err(e) = self.input_step(pad) {
                self.error = Some(e);
                self.pause()
            }
        } else {
            // 哪怕本帧还没积满一步也必须接受手动接管。
            if pad.axis != [0; 2] {
                self.walk = None;
            }
            if self.steer(pad) {
                self.flight = None;
            }
            if matches!(self.session.active().1, gameplay::Frame::Platform(_)) && !self.boundary() {
                for (i, latched) in self.pending_keys.iter_mut().enumerate() {
                    *latched |= pad.held[i] || pad.press == Some(i);
                }
            }
            if let Some(i) = pad.press {
                self.edge = Some(i)
            }
            self.acc = (self.acc + dt).min(0.1);
            while self.acc >= 1. / 60. {
                self.acc -= 1. / 60.;
                let mut p = Pad {
                    press: self.edge.take(),
                    ..pad
                };
                for (held, latched) in p.held.iter_mut().zip(&mut self.pending_keys) {
                    *held |= std::mem::take(latched)
                }
                if let Err(e) = self.input_step(p) {
                    self.error = Some(e);
                    self.pause();
                    break;
                }
                // 刚到出口不能把本帧剩下的按键解释为下一幕的前进。
                if !self.running || self.boundary() || self.session.verdict().is_some() {
                    break;
                }
            }
        }
        if self.session.verdict().is_some() || self.boundary() {
            self.pause()
        }
    }
    fn chapter_index(&self) -> usize {
        self.starts
            .partition_point(|&start| start <= self.session.scene_index())
            - 1
    }
    fn open_flow(&mut self) -> Result<()> {
        self.pause();
        self.confirm = None;
        self.sheet = Some(flow_panel::Sheet::open(
            &self.spec,
            self.chapter_index() + 1,
        )?);
        Ok(())
    }
    fn draw(&mut self, ui: &mut Ui, i: usize, writable: bool) -> bool {
        let a = ui.max_rect();
        fill(ui, a, 0, BG);
        let a = a.shrink(12.);
        if self.career_sheet(ui, a, i) { return false; }
        let w = a.width();
        let x = a.left();
        let y = a.top();
        let l = |k: &'static str| label(k, i);
        let stage = self.chapter_index();
        let level = self.spec.level(stage);
        let heading = format!(
            "{}{} · {}",
            if self.starts.len() > 1 {
                format!("{}/{}  ", stage + 1, self.starts.len())
            } else {
                String::new()
            },
            level.title,
            gameplay::genre::label(level.genre, i)
        );
        let flow_width = (w * 0.28).clamp(80., 116.);
        text(
            ui,
            rect(x, y, w - flow_width - 94., 37.),
            &heading,
            16.,
            true,
            INK,
        );
        if button(
            ui,
            rect(a.right() - 86. - flow_width, y, flow_width, 44.),
            "play-flow",
            gameplay::flow_copy::tr(i, "flow"),
            false,
            !self.interface.has_modal(),
        ) {
            if let Err(e) = self.open_flow() {
                self.error = Some(e);
            }
            return false;
        }
        if let Some(leave) = self.show_pages(ui, a, i, writable) {
            return leave;
        }
        let mut note = if self.preview.is_some() {
            if !self.played {
                "试玩后可采用"
            } else {
                "试玩候选"
            }
        } else if self.dirty() {
            "未保存"
        } else {
            "已保存"
        };
        if let Some((k, t)) = self.confirm {
            if t.elapsed().as_secs() >= 5 {
                self.confirm = None
            } else {
                note = if k == "退出试玩" {
                    "放弃进度"
                } else {
                    "再点确认"
                };
                ui.ctx().request_repaint_after(Duration::from_millis(300))
            }
        }
        let msg = if let Some(e) = self.error {
            format!("{} · {e}", l("暂不可用"))
        } else {
            if let Some(p) = self.interface.draft.definition.as_ref() {
                if let Some(status) = p.message(&self.session, stage) {
                    format!("{} · {status}", l(note))
                } else if p.fields.contains(&gameplay::hud::Field::Status) {
                    format!(
                        "{} · {} v{}",
                        l(note),
                        gameplay::hud::copy::tr(i, "ui"),
                        self.interface.draft.revision
                    )
                } else {
                    format!("{}   {}", l(note), self.session.readout_in(i))
                }
            } else {
                format!("{}   {}", l(note), self.session.readout_in(i))
            }
        };
        text(
            ui,
            rect(x, y + 44., w, 22.),
            &msg,
            13.,
            false,
            if self.error.is_some() { AMBER } else { MUTED },
        );
        // 横屏普通战斗把双拇指区域移到战场两侧。剧情、自定义控件和双人输入仍用专用布局。
        let split = w >= 580. && a.height() >= 304. && w > a.height() * 1.4
            && matches!(self.session.active().0, gameplay::Rules::Arena(_))
            && !self.session.coop() && !self.session.turn_based()
            && self.session.commands().len() == 1 && self.session.encounter().is_none()
            && !self.session.talking() && self.session.local_guide().is_none()
            && self.interface.draft.definition.as_ref().is_none_or(|p|
                p.layout.pins.is_empty() && !p.pages.iter().any(|page| page.overlay));
        let h = (a.height() * 0.21).clamp(100., 142.);
        let bottom = a.bottom() - 44.;
        let mut ctrl = rect(x, bottom - h - 9., w, h);
        let end = if split { bottom } else { ctrl.top() };
        let room = rect(x, y + 66., w, (end - y - 74.).max(24.));
        let floating=self.interface.floating(room,&self.session);
        let scene=if floating.is_some(){room}else{ self.interface.band(
            ui,
            room,
            &self.session,
            &self.spec,
            stage,
            i,
        )};
        let scene = if split {
            let rail = (w * 0.19).clamp(100., 148.);
            let area = Rect::from_center_size(scene.center(), vec2(w - 2. * rail - 16., scene.height().min(210.)));
            let h = if self.session.roster().is_some() { rail.min(122.) } else { rail };
            ctrl = rect(x, area.bottom() - h, w, h);
            area
        } else {
            scene
        };
        let hit_readout=floating.as_ref().is_some_and(|slots|ui.input(|input|input.pointer.interact_pos().is_some_and(|pt|slots.iter().any(|r|r.contains(pt)))));
        // 遮挡检测与实际按钮复用同一套扩展热区，场景拾取不能先吃掉这一帧。
        let hit_authored = ui.input(|input| {
            input.pointer.interact_pos().is_some_and(|pt| self.authored_hit(scene, pt))
        });
        if let Some(pick) = field::draw(
            ui,
            scene,
            &self.session,
            self.selection.as_ref(),
            self.walk.as_ref(),
            self.flight.as_ref(),
        ) && !hit_authored && !hit_readout && self.session.verdict().is_none()
            && self.session.encounter().is_none()
            && !self.session.talking()
        {
            self.confirm = None;
            match pick {
                field::Pick::Cell(cell) if !self.session.commands().is_empty() => {
                    self.selection = self.session.select_cell(cell).ok()
                }
                field::Pick::Ledge(target) => {
                    if let Some(route) = Flight::begin(&self.session, target) {
                        self.flight = Some(route);
                        if !self.running {
                            self.clock = Instant::now();
                            self.running = true;
                            self.error = None;
                        }
                        ui.ctx().request_repaint();
                    }
                }
                field::Pick::Point(goal) => {
                    if let Some(walk) = Walk::begin(&self.session, goal) {
                        self.walk = Some(walk);
                    }
                    if self.walk.as_ref().is_some_and(Walk::active) && !self.running {
                        self.clock = Instant::now();
                        self.running = true;
                        self.error = None;
                    }
                    ui.ctx().request_repaint();
                }
                _ => {}
            }
        }
        // 先展示决定玩法规模和时间的真实配置，便于采用前与要求核对。
        if scene.height() > 210. {
            let level = self.spec.level(stage);
            let mut detail = format!(
                "{} {}   ·   {} {}",
                [
                    "Level",
                    "难度",
                    "難度",
                    "難易度",
                    "난이도",
                    "Nivel",
                    "Niveau"
                ][i],
                level.difficulty,
                ["Size", "规模", "規模", "規模", "규모", "Tamaño", "Taille"][i],
                level.length
            );
            let (rules, current) = self.session.active();
            let global = &self.spec.parameters;
            use gameplay::Rules;
            let suffix = match rules {
                Rules::Campaign(r) if !r.stations.is_empty() => {
                    format!("{} min × {}", r.stations[0].duration, level.length)
                }
                Rules::Duel(r) => format!("HP {} · {}s", r.hp, r.round_ticks / 60),
                Rules::Arena(r) => {
                    let a = &r.actors[0];
                    if let gameplay::Frame::Arena(actual) = current && let Some(roster) = &actual.career {
                        let atk = u32::from(a.power) + u32::from(actual.bonus) + roster.power(a.id);
                        format!("ATK {atk} · XP {}", roster.xp)
                    } else if (r.arena_xp.is_some()
                        || global.quest_kills.is_some()
                        || global.quest_chain.is_some()
                        || global.guides.iter().flatten().any(|g| g.life.is_some()))
                        && let gameplay::Frame::Arena(actual) = current
                        && let gameplay::Frame::Story(s) = self.session.frame()
                        && let Some(log) = &s.expedition
                    {
                        format!(
                            "ATK {} · XP {}",
                            u32::from(a.power) + u32::from(actual.bonus),
                            log.xp()
                        )
                    } else {
                        format!("HP {} · ATK {}", a.hp, a.power)
                    }
                }
                Rules::Sports(r) => format!("{}s", r.ticks / 60),
                Rules::Platform(r) if r.combat.is_some() => {
                    let c = r.combat.as_ref().unwrap();
                    if let gameplay::Frame::Story(st) = self.session.frame()
                        && let Some(xp) = &st.expedition
                        && (c.guard_xp.is_some()
                            || global.quest_kills.is_some()
                            || st.social.is_some()
                            || global.quest_chain.is_some())
                        && let gameplay::Frame::Platform(actual) = current
                        && let Some(battle) = &actual.battle
                    {
                        format!("ATK {}  ·  XP {}", c.damage + battle.bonus, xp.xp())
                    } else {
                        format!("ATK {}  ·  {} + {} F", c.damage, c.windup, c.active_ticks)
                    }
                }
                Rules::Platform(r) if level.genre == 5 && r.blocks.len() >= 2 => {
                    let a = &r.blocks[0];
                    let b = &r.blocks[1];
                    let gap = b.min[0] - a.max[0];
                    let offset = (b.max[2] + b.min[2] - a.max[2] - a.min[2]).abs() / 2;
                    if r.depth {
                        format!("↔ {gap}  ↕ {offset} mm")
                    } else {
                        format!("↔ {gap} mm")
                    }
                }
                Rules::Assembly(r) => format!("{} {}", l("体力"), r.stamina),
                Rules::Road(r) => format!("{} {} km/h", gameplay::hud::copy::tr(i, "speedLimit"), u32::from(r.max_speed) * 216 / 1000),
                _ => String::new(),
            };
            if !suffix.is_empty() {
                detail.push_str("   ·   ");
                detail.push_str(&suffix)
            }
            let stripe = rect(
                scene.left() + 10.,
                scene.top() + 10.,
                scene.width() - 20.,
                30.,
            );
            card(ui, stripe, 10, LINE);
            center(ui, stripe, &detail, 13., true, INK);
            // 委托进度跟随已提交的故事帧，局部攻击取当前战斗的实值；通用参数条仍显示累计经验。
            let task = self.session.hud_quest(&self.spec, i);
            if let Some(msg) = task {
                let status = rect(stripe.left(), stripe.bottom() + 4., stripe.width(), 25.);
                card(ui, status, 9, LINE);
                center(ui, status.shrink2(egui::vec2(6., 0.)), &msg, 12., true, INK);
            }
        }
        if button(
            ui,
            rect(a.right() - 80., y, 80., 44.),
            "play-exit",
            if self.confirm.is_some_and(|v| v.0 == "退出试玩") {
                l("再点确认")
            } else {
                l("退出试玩")
            },
            false,
            true,
        ) && self.leave()
        {
            return true;
        }
        let done = self.session.verdict();
        resident_panel::hud(ui, scene, &self.session, i);
        if let Some(slots)=floating{self.interface.overlay(ui,&slots,&self.session,&self.spec,stage,i);}
        if self.draw_authored_overlay(ui, scene, i) {
            return false;
        }
        let bw = (w - 16.) / 3.;
        if button(
            ui,
            rect(x, bottom, bw, 44.),
            "play-toggle",
            if self.running {
                l("暂停")
            } else {
                l("继续")
            },
            !self.running,
            done.is_none() && !self.session.talking(),
        ) {
            if self.running {
                self.pause();
                self.interface.pause();
                return false;
            } else {
                self.clock = Instant::now();
                self.running = true;
                self.error = None;
                self.confirm = None
            }
        }
        let title = |key: &'static str, confirm: Option<(&'static str, Instant)>| {
            if confirm.is_some_and(|v| v.0 == key) {
                l("再点确认")
            } else {
                l(key)
            }
        };
        if button(
            ui,
            rect(x + bw + 8., bottom, bw, 44.),
            "play-retry",
            title("重新开始", self.confirm),
            false,
            true,
        ) {
            self.pause();
            if (!self.dirty() || self.twice("重新开始"))
                && let Err(e) = self.restart()
            {
                self.error = Some(e)
            }
        }
        let preview = self.preview.is_some();
        if button(
            ui,
            rect(x + 2. * bw + 16., bottom, bw, 44.),
            "play-save",
            if preview
                && !self.interface.draft.joint
                && !self.confirm.is_some_and(|(k, _)| k == "采用玩法")
            {
                gameplay::hud::copy::tr(i, "apply")
            } else {
                title(
                    if preview {
                        "采用玩法"
                    } else {
                        "保存进度"
                    },
                    self.confirm,
                )
            },
            true,
            writable && (if preview { self.played } else { self.dirty() }),
        ) && let Err(e) = self.save()
        {
            self.error = Some(e)
        }
        // 有剧情时替换本关的普通前进键。按实际关序标注去向，台词不经过界面词条翻译。
        let encounter = self.session.encounter().and_then(|_| {
            self.spec
                .parameters
                .encounters
                .as_deref()?
                .iter()
                .find(|e| usize::from(e.chapter) == stage + 1)
        });
        let pad = if let (Some((guide, _, _)), gameplay::Frame::Story(st)) =
            (self.session.local_guide(), self.session.frame())
            && st.guide_open
        {
            if let Some(life) = &guide.life {
                let (pad, chat) =
                    resident_panel::choices(ui, scene, ctrl, &self.session, guide, life, st, i);
                if chat {
                    self.conversation = Some(Default::default());
                    self.pause();
                    ui.ctx().request_repaint();
                }
                pad
            } else {
                guide_pad(ui, scene, ctrl, guide, st, i)
            }
        } else if let Some(row) = encounter {
            encounter_pad(ui, scene, ctrl, row, i)
        } else if let Some(selected) = self.selection.as_ref() {
            // 预览不消费行动点。确认时仍用原来的运行号与序号，棋盘变化后旧操作必定失效。
            let verb = if selected.target.is_some() {
                [
                    "Attack", "攻击", "攻擊", "攻撃", "공격", "Atacar", "Attaquer",
                ][i]
            } else {
                ["Move", "移动", "移動", "移動", "이동", "Mover", "Déplacer"][i]
            };
            let info = format!("{verb}  ·  {} AP", selected.cost);
            let x = ctrl.left();
            let y = ctrl.center().y - 22.;
            let w = ctrl.width();
            if button(
                ui,
                rect(x, y, w * 0.63, 44.),
                "board-commit",
                &info,
                true,
                true,
            ) {
                let request = self.selection.take().unwrap().request;
                match self.session.advance(&request) {
                    Ok(receipt) if receipt.duplicate => {}
                    Ok(_) => {
                        self.running = true;
                        self.played = true;
                        self.error = None;
                        self.acc = 0.;
                        self.clock = Instant::now()
                    }
                    Err(e) => self.error = Some(e),
                }
            } else if button(
                ui,
                rect(x + w * 0.63 + 8., y, w * 0.37 - 8., 44.),
                "board-cancel",
                [
                    "Cancel", "取消", "取消", "取消", "취소", "Cancelar", "Annuler",
                ][i],
                false,
                true,
            ) {
                self.selection = None;
            }
            Pad::default()
        } else {
            let team = self.session.roster();
            if let Some(roster) = &team && self.shortcuts(ui, ctrl, scene, split, roster, i) {
                return false;
            }
            field::controls(
                ui,
                ctrl,
                &self.session,
                i,
                &mut self.touch,
                scene,
                split,
                team.is_some(),
                self.interface.draft.definition.as_ref(),
            )
        };
        if let Some(verdict) = done {
            let banner = Rect::from_center_size(
                if scene.height() > 240. {
                    scene.center_bottom() - vec2(0., 40.)
                } else {
                    scene.center()
                },
                vec2(w * 0.6, 44.),
            );
            card(ui, banner, 12, LINE);
            center(ui, banner, l(verdict), 18., true, GREEN);
        } else if !self.running
            && (pad.press.is_some() || pad.axis != [0; 2] || pad.other != [0; 2])
        {
            self.running = true;
            self.clock = Instant::now();
            self.confirm = None;
            self.error = None
        }
        let ticking = self.running;
        self.advance(pad);
        // 本轮先画上次提交帧再处理输入。终场、死亡或错误使时钟停下时，仍需将最后一帧送给屏幕。
        if ticking && !self.running {
            ui.ctx().request_repaint();
        }
        if self.running {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(if self.session.turn_based() {
                    70
                } else {
                    12
                }))
        }
        false
    }
}

// 使用试玩现有的字体和按钮，台词随可用宽度换行。只接受本轮对话按钮自己的完整点击，
// 不把刚才用于过关的射击、跳跃或按住事件当成回答。
fn encounter_pad(
    ui: &Ui,
    scene: Rect,
    ctrl: Rect,
    talk: &gameplay::encounter::Encounter,
    lang: usize,
) -> Pad {
    speech(ui, scene, &talk.speaker, &talk.line);
    let mut pad = Pad::default();
    let count = talk.choices.len();
    let w = (ctrl.width() - 8. * (count - 1) as f32) / count as f32;
    for (i, choice) in talk.choices.iter().enumerate() {
        let area = rect(
            ctrl.left() + i as f32 * (w + 8.),
            ctrl.center().y - 31.,
            w,
            62.,
        );
        let dest = gameplay::encounter_copy::destination(lang, choice.to);
        if i == 0 {
            fill(ui, area, 12, BLUE)
        } else {
            card(ui, area, 12, BORDER)
        }
        let ink = if i == 0 { WHITE } else { LINK };
        center(
            ui,
            rect(area.left() + 5., area.top() + 7., w - 10., 24.),
            &choice.label,
            15.,
            true,
            ink,
        );
        center(
            ui,
            rect(area.left() + 5., area.top() + 32., w - 10., 21.),
            &dest,
            12.,
            false,
            ink,
        );
        if hit(
            ui,
            area,
            ("play-reply", talk.chapter, i),
            &format!("{} · {}", choice.label, dest),
            true,
        ) {
            pad.press.get_or_insert(i);
        }
    }
    pad
}

// 问候与每个回答都使用出口剧情的排版，离开只关闭面板，不改变所在关。
fn speech(ui: &Ui, scene: Rect, speaker: &str, line: &str) {
    let width = (scene.width() - 20.).max(32.);
    let panel_width = width.min(500.);
    let body_width = (panel_width - 24.).max(8.);
    let mut job = egui::text::LayoutJob::simple(line.to_owned(), font(15., false), INK, body_width);
    job.wrap.break_anywhere = true;
    let body = ui.painter().layout_job(job);
    let height = 42. + body.size().y;
    let panel = rect(
        scene.center().x - panel_width / 2.,
        scene.bottom() - height - 10.,
        panel_width,
        height,
    );
    card(ui, panel, 12, LINE);
    text(
        ui,
        rect(panel.left() + 12., panel.top() + 6., body_width, 22.),
        speaker,
        14.,
        true,
        LINK,
    );
    ui.painter().galley(panel.min + vec2(12., 30.), body, INK);
}

fn guide_pad(
    ui: &Ui,
    scene: Rect,
    ctrl: Rect,
    guide: &gameplay::guide::Guide,
    state: &gameplay::story::State,
    lang: usize,
) -> Pad {
    let line = state
        .guide_topic
        .and_then(|n| guide.topics.get(usize::from(n)))
        .map_or(guide.greeting.as_str(), |topic| topic.reply.as_str());
    speech(ui, scene, &guide.speaker, line);
    let mut pad = Pad::default();
    let count = guide.topics.len();
    let width = (ctrl.width() - 8. * (count - 1) as f32) / count as f32;
    let height = (ctrl.height() - 46.).clamp(44., 62.);
    let top = ctrl.center().y - (height + 46.) * 0.5;
    let asked = state
        .guide_read
        .get(&state.actor_home())
        .copied()
        .unwrap_or(0);
    for (k, topic) in guide.topics.iter().enumerate() {
        let area = rect(ctrl.left() + k as f32 * (width + 8.), top, width, height);
        let active = state.guide_topic == Some(k as u8);
        if active {
            fill(ui, area, 12, BLUE);
        } else {
            card(ui, area, 12, BORDER);
        }
        let ink = if active { WHITE } else { LINK };
        let read = asked & (1 << k) != 0;
        let mut title = topic.label.clone();
        if read {
            let hint = gameplay::guide_copy::read(lang);
            center(
                ui,
                rect(area.left() + 4., area.top() + 1., width - 8., height * 0.55),
                &topic.label,
                14.,
                true,
                ink,
            );
            center(
                ui,
                rect(
                    area.left() + 4.,
                    area.top() + height * 0.55,
                    width - 8.,
                    height * 0.42,
                ),
                hint,
                12.,
                false,
                ink,
            );
            title.push_str(&format!(" · {hint}"));
        } else {
            center(ui, area.shrink(4.), &topic.label, 14., true, ink);
        }
        if hit(ui, area, ("guide-topic", state.scene, k), &title, true) {
            pad.press.get_or_insert(k);
        }
    }
    if button(
        ui,
        rect(ctrl.left(), top + height + 2., ctrl.width(), 44.),
        "guide-leave",
        gameplay::guide_copy::leave(lang),
        false,
        true,
    ) {
        pad.press.get_or_insert(count);
    }
    pad
}
