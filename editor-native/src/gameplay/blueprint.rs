//! 对话只选合法规则与参数。稳定的种子负责重建本地关卡，不执行模型下发的脚本。
use super::{Game, Rules, View, arena, platform, story};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLAY_SPEC_INVALID";
// 第一版仅在原号回读时接受。新的发起一律使用当前版本的提示与摘要。
pub const LEGACY: &str = "sha256:11cc86b05d35db58d9eb685deab0d3454fd64d3ec607be7841588e94034d0d39";
// 只精简固定规则，给作品正文和完整原配置预留空间，不能靠截掉用户方案满足发送限制。
macro_rules! chapter_fields {
    () => { r#"标题1-24字母汉字数字空格。视角Side横版/Isometric斜视/Spatial透视/Top俯视。数值只用整数，种子0-65535，难度1-5，规模2-6(中间台数/订单数/守卫数/章节数)。genre编号及各自可选parameters范围如下，勿加其他字段：1生活batchMinutes5-80，2物理stamina40-300，3城市和19赛车topSpeed200-600。4动作平台，5跳台，15能力探索均可jumpBuffer1-12。4同场近战必设guardCount=1至length(清敌再到终点)，可设前摇windup1-24、有效帧activeTicks1-12、击退knockback20-160、保护帧protection12-120、攻击距离reach500-1500、命中连击段数combo2-3、守卫战术guardTactic(1普通/2识招防反)、每名守卫经验guardXp1-100(跨关每100经验加5攻击上限50，仅设此项的关有效)。仅5可收信pickups和摆锤pendulums均0至length+1。5或4近战可设起跳jumpSpeed170-210、复活旗checkpoint0至length、净距platformGap350-1000、非横版交错depthShift0-900。4近战和6射击对战/7剧情射击/9生存/10双人/11即时冒险均可health10-500,damage1-200,enemyHealth1-500,enemyDamage1-80。后五类可cooldown3-120、小队战术squad(1掩体/2协同包抄)、每名守卫经验arenaXp1-100(跨关同guardXp规则，复生不再发)，其中6可winScore1-30，另四类可holdTicks1-180。8队伍/12战棋/16日历社交/17剧情战术可teamHealth10-300,teamDamage1-100。13篮球/14足球/18格斗可seconds10-300，18可health10-500。"# };
}
// 三人护卫只由新回执引入，完整创作、插入、追加和单关改参共用这条约束。
macro_rules! escort_field {
    () => { "仅11另可squad=3（三人护卫编队）。" };
}
// 旧提示词按原始字节识别，避免旧候选借新参数改变队伍职业。
macro_rules! party_field {
    () => { "仅11可squad=4（前卫+医师）。" };
}
pub const TASK: &str = concat!(
    r#"只返回原创玩法紧凑JSON，不写脚本或解释。每关必含{"title":"示例","genre":4,"view":"Side","difficulty":1,"length":2,"seed":1}，可加parameters对象。第一关在顶层，其他关放顶层chapters数组，禁止嵌套。调整时返回全部关，未点名处保留原值。"#,
    chapter_fields!(),
    r#"跨关委托可选，仅首关parameters设questKills(击倒不同守卫数)或questLetters(收信数)或两者，正整数不超总量，必填questXp1-500，全部达成一次领奖。"#,
    escort_field!(), party_field!()
);
#[path = "blueprint/structure_edit.rs"]
pub(crate) mod structure_edit;
#[path = "blueprint/append.rs"]
pub(crate) mod append;
#[path = "blueprint/chain_edit.rs"]
pub(crate) mod chain_edit;
#[path = "blueprint/encounter_edit.rs"]
pub(crate) mod encounter_edit;
#[path = "blueprint/guide_edit.rs"]
pub(crate) mod guide_edit;
#[path = "blueprint/ui_edit.rs"]
pub(crate) mod ui_edit;
#[path = "blueprint/resident_edit.rs"]
pub(crate) mod resident_edit;
#[cfg(test)]
const LONG_TASK: &str = r#"本轮只为原创可玩原型选参数。只返回一个 JSON 对象，例如 {"title":"云间走廊","genre":5,"view":"Side","seed":83,"difficulty":2,"length":4}。六个字段必填，可加parameters对象。不要解释或代码。title 只用中英文、数字或空格，1至24字符。genre 整数：1生活模拟，2物理探索，3城市驾驶，4动作平台，5跳跃闯关，6射击对战，7剧情射击，8队伍冒险，9生存探索，10双人合作，11即时冒险，12战棋，13篮球，14足球，15能力探索，16日历社交，17剧情战术，18格斗，19道具赛车。view 只能用 Side 横版、Top 俯视、Isometric 斜视或 Spatial 透视。seed 为0至65535整数，difficulty 难度1至5整数，length 规模2至6整数，生活模拟是订单件数，跳跃为中间台数，射击为守卫数，冒险为章节数。数量以用户明确要求为准。若提供当前设置则原样保留未要求修改的值。parameters按需填写整数，只能用对应类型的字段：1每件分钟batchMinutes 5至80；2体力stamina 40至300；3或19极速topSpeed 200至600；4或5或15跳跃缓冲帧jumpBuffer 1至12；仅5可设平台初始净距platformGap 350至1000毫米，仅5的Isometric或Spatial可设前后交错偏移depthShift 0至900毫米（0为全宽）；6或7或9或10或11玩家health 10至500、damage 1至200、cooldown 3至120帧、敌人enemyHealth 1至500和enemyDamage 1至80，其中6获胜分winScore 1至30，其余占点帧holdTicks 1至180；8或12或16或17我方teamHealth 10至300、teamDamage 1至100；13或14或18时长seconds 10至300，18双方health 10至500。多关时第一关写在顶层，后续关卡放顶层chapters数组，每项用同样六字段和可选parameters，不可嵌套。单关省略chapters。调整时完整返回所有关卡，禁止漏关。仅类型5可按要求设parameters.pickups（收集信件数量）、pendulums（摆锤数量），均为0至length+1整数。仅类型5可设parameters.jumpSpeed起跳初速170至210毫米/步（默认186）、checkpoint中途复活旗0至length（1为第一块中间台，0为关闭）。类型4要在台上近战须设parameters.guardCount守卫数1至length，清敌后到终点。开启后可设攻击前摇windup 1至24、有效帧activeTicks 1至12、击退knockback 20至160、受击保护protection 12至120帧、攻击距离reach 500至1500毫米，可用类型5的跳速、复活旗、净距、交错偏移及类型6的双方生命和伤害。"#;
pub fn schema() -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(format!("gg-play-spec/12\n{TASK}"))
    )
}
// 只在核对历史任务时识别过去的确切摘要。每次新发起仍绑定当前完整的 TASK。
const BEFORE_COMBAT: &str =
    "sha256:2eac8efc4ec478c97f3b5b84557f3e3af56eff711cbfed1dec7a13dc43acb9f6";
const BEFORE_TUNING: &str =
    "sha256:2afcc63a8476a8efd8d357ade9c2b1a7eac5f922d7f14ccb6006779974f96082";
const BEFORE_HAZARDS: &str =
    "sha256:9b1085cd140185607916589fcc475136adbaf3537a45af036d1ddf546e13f7f1";
const BEFORE_CHAPTERS: &str =
    "sha256:5218768994bd1bf00165bafc56765eeddd50b18476f3f0e5c776bc948fff4613";
const BEFORE_DEPTH: &str =
    "sha256:612dec4d3a7864d6134b47eacc6c5b4f984fdd66ce8d7589c366fcb4317d6abe";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReceiptSchema {
    Original,
    Tunable,
    Single,
    Chapters,
    Hazards,
    Tuning,
    Combat,
    Expedition,
    Squad,
    Quest,
    Escort,
    EscortAppend(bool),
    EscortStructure(structure_edit::Mode),
    Current,
    Append(bool),
    BeforeEscortAppend(bool),
    BeforeEscortStructure(structure_edit::Mode),
    Structure(structure_edit::Mode),
    Chain(chain_edit::Mode),
    Encounter(encounter_edit::Mode),
    Guide(guide_edit::Mode),
    Ui(ui_edit::Mode),
    Resident(resident_edit::Mode),
}
impl ReceiptSchema {
    pub(crate) fn identify(hash: &str) -> Option<Self> {
        match hash {
            LEGACY => Some(Self::Original),
            BEFORE_DEPTH => Some(Self::Tunable),
            BEFORE_CHAPTERS => Some(Self::Single),
            BEFORE_HAZARDS => Some(Self::Chapters),
            BEFORE_TUNING => Some(Self::Hazards),
            BEFORE_COMBAT => Some(Self::Tuning),
            // v6、v7 同场近战使用同一组字段，不能引入连击或跨关成长。
            "sha256:9e9ecebfdfdec77e298ea94146214dff910d62c5bbe95c22da58f0115538477b" => {
                Some(Self::Combat)
            }
            "sha256:1a261e9f3ab8df4ac7f84b4a9ec4fd2e429e7d9d213f8914570e050b65d08877" => {
                Some(Self::Combat)
            }
            "sha256:780549e521e02d1f86ddcac0977f5bd82b133b155eb467d3e389c3433ef3aa71" => {
                Some(Self::Expedition)
            }
            "sha256:1d404fab2b0744af09b164d7f6c112dd9a9189f05aebead7d59d5d96621800be" => {
                Some(Self::Squad)
            }
            "sha256:ed790d6a26df0288afeaa16db189a8ff3396617277a9f33efd4e73fe161549c7" => Some(Self::Quest),
            "sha256:b8bd90f589778d4402cb5dd20f7cf17c66cf7bd3bc795b3a0f3f2b08605db4e2" => Some(Self::Escort),
            _ if hash == append::escort(false) => Some(Self::EscortAppend(false)),
            _ if hash == append::escort(true) => Some(Self::EscortAppend(true)),
            _ if hash == schema() => Some(Self::Current),
            _ if hash == append::schema(false) => Some(Self::Append(false)),
            _ if hash == append::schema(true) => Some(Self::Append(true)),
            _ if hash == append::before_escort(false) => Some(Self::BeforeEscortAppend(false)),
            _ if hash == append::before_escort(true) => Some(Self::BeforeEscortAppend(true)),
            _ => chain_edit::identify(hash)
                .map(Self::Chain)
                .or_else(|| encounter_edit::identify(hash).map(Self::Encounter))
                .or_else(|| guide_edit::identify(hash).map(Self::Guide))
                .or_else(|| resident_edit::identify(hash).map(Self::Resident))
                .or_else(|| structure_edit::identify(hash).map(Self::Structure))
                .or_else(|| structure_edit::escort(hash).map(Self::EscortStructure))
                .or_else(|| structure_edit::before_escort(hash).map(Self::BeforeEscortStructure))
                .or_else(|| ui_edit::identify(hash).map(Self::Ui)),
        }
    }
}
pub fn requested(text: &str) -> bool {
    structure_edit::mode(text).is_some() || ui_edit::mode(text).is_some() || resident_edit::mode(text).is_some() || guide_edit::mode(text).is_some()
        || encounter_edit::mode(text).is_some()
        || chain_edit::mode(text).is_some()
        || append::mode(text).is_some()
        || [
            "制作玩法：",
            "制作玩法:",
            "生成玩法：",
            "调整玩法：",
            "修改玩法：",
            "制作试玩：",
            "PLAY:",
        ]
        .iter()
        .any(|p| {
            text.strip_prefix(p)
                .is_some_and(|rest| !rest.trim().is_empty())
        })
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub title: String,
    pub genre: u8,
    pub view: View,
    pub seed: u16,
    pub difficulty: u8,
    pub length: u8,
    // 旧版没有此字段，空值序列化仍使用原预像，保护已有存档。
    #[serde(default, skip_serializing_if = "super::parameters::Parameters::empty")]
    pub parameters: super::parameters::Parameters,
    // 无后续关时省略字段，旧采用版、快照和回放摘要保持逐字节一致。
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "read_chapters"
    )]
    pub chapters: Vec<Spec>,
}

// 模型与本地采用簿都按非递归叶配置读取，嵌套的空数组也不能通过。
fn read_chapters<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Spec>, D::Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Chapter {
        title: String,
        genre: u8,
        view: View,
        seed: u16,
        difficulty: u8,
        length: u8,
        #[serde(default)]
        parameters: super::parameters::Parameters,
    }
    let items = Vec::<Chapter>::deserialize(d)?;
    if !(1..=31).contains(&items.len()) {
        return Err(serde::de::Error::custom(BAD));
    }
    Ok(items
        .into_iter()
        .map(|c| Spec {
            title: c.title,
            genre: c.genre,
            view: c.view,
            seed: c.seed,
            difficulty: c.difficulty,
            length: c.length,
            parameters: c.parameters,
            chapters: vec![],
        })
        .collect())
}
pub fn parse(input: &str) -> Result<Spec> {
    parse_receipt(input, ReceiptSchema::Current)
}
pub(crate) fn parse_receipt(input: &str, revision: ReceiptSchema) -> Result<Spec> {
    // 追加回执必须与确认时的原案合并，绝不能按一份全新的完整游戏处理。
    if matches!(
        revision,
        ReceiptSchema::EscortStructure(_) | ReceiptSchema::EscortAppend(_) | ReceiptSchema::Structure(_) | ReceiptSchema::Append(_) | ReceiptSchema::BeforeEscortAppend(_) | ReceiptSchema::BeforeEscortStructure(_) | ReceiptSchema::Chain(_) | ReceiptSchema::Encounter(_) | ReceiptSchema::Guide(_) | ReceiptSchema::Resident(_) | ReceiptSchema::Ui(_)
    ) {
        return Err(BAD);
    }
    if input.len() > 2048 {
        return Err(BAD);
    }
    let raw = input.trim();
    let raw = if let Some(body) = raw.strip_prefix("```") {
        let body = body.strip_suffix("```").ok_or(BAD)?;
        body.strip_prefix("json").unwrap_or(body).trim()
    } else {
        raw
    };
    let spec: Spec = serde_json::from_str(raw).map_err(|_| BAD)?;
    // 历史全案的授权不包括任务链；只有独立的原案增量能改变它。
    if spec.parameters.quest_chain.is_some() || spec.parameters.encounters.is_some() || spec.parameters.guides.is_some() {
        return Err(BAD);
    }
    // 旧回执不能通过新增的小队数值改变成员、决策版本和存档身份。
    let max = match revision { ReceiptSchema::Current => 4, ReceiptSchema::Escort => 3, _ => 2 };
    if spec.levels().any(|l| l.parameters.squad.is_some_and(|n| n > max)) {
        return Err(BAD);
    }
    if !matches!(revision, ReceiptSchema::Current | ReceiptSchema::Escort | ReceiptSchema::Quest) {
        // 拒绝跨版本字段，即使值为 null 也不能从新版反向扩充旧回执。
        let obj: serde_json::Value = serde_json::from_str(raw).map_err(|_| BAD)?;
        let extra = |v: &serde_json::Value| {
            v.get("parameters").is_some_and(|p| {
                if ["questKills", "questLetters", "questXp"]
                    .iter()
                    .any(|k| p.get(*k).is_some())
                {
                    return true;
                }
                if revision == ReceiptSchema::Squad {
                    return false;
                }
                if p.get("squad").is_some() || p.get("arenaXp").is_some() {
                    return true;
                }
                if revision == ReceiptSchema::Expedition {
                    return false;
                }
                if ["combo", "guardTactic", "guardXp"]
                    .iter()
                    .any(|k| p.get(*k).is_some())
                {
                    return true;
                }
                if revision == ReceiptSchema::Combat {
                    return false;
                }
                [
                    "guardCount",
                    "windup",
                    "activeTicks",
                    "knockback",
                    "protection",
                    "reach",
                ]
                .iter()
                .any(|k| p.get(*k).is_some())
                    || revision != ReceiptSchema::Tuning
                        && (p.get("jumpSpeed").is_some() || p.get("checkpoint").is_some())
                    || !matches!(revision, ReceiptSchema::Tuning | ReceiptSchema::Hazards)
                        && (p.get("pickups").is_some() || p.get("pendulums").is_some())
            })
        };
        if extra(&obj)
            || obj["chapters"]
                .as_array()
                .is_some_and(|a| a.iter().any(extra))
            || (!matches!(
                revision,
                ReceiptSchema::Chapters
                    | ReceiptSchema::Hazards
                    | ReceiptSchema::Tuning
                    | ReceiptSchema::Combat
                    | ReceiptSchema::Expedition
                    | ReceiptSchema::Squad
            ) && obj.get("chapters").is_some())
            || obj.get("parameters").is_some_and(|p| {
                revision == ReceiptSchema::Original
                    || revision == ReceiptSchema::Tunable
                        && (p.get("platformGap").is_some() || p.get("depthShift").is_some())
            })
        {
            return Err(BAD);
        }
    }
    spec.validate()?;
    Ok(spec)
}
#[cfg(test)]
pub(super) fn parse_current_chain_fixture(input: &str) -> Result<Spec> {
    let s: Spec = serde_json::from_str(input).map_err(|_| BAD)?;
    s.validate()?;
    Ok(s)
}
impl Spec {
    fn capacity(&self) -> (u16, u16) {
        let n = u16::from(self.length);
        match self.genre {
            4 => (self.parameters.guard_count.unwrap_or_default(), 0),
            5 => (0, self.parameters.pickups.unwrap_or_default()),
            6 => (n.min(self.parameters.win_score.unwrap_or(n)), 0),
            7 | 9 | 10 | 11 => (n, 0),
            _ => (0, 0),
        }
    }
    pub fn validate(&self) -> Result<()> {
        if !(1..=19).contains(&self.genre)
            || !(1..=5).contains(&self.difficulty)
            || !(2..=6).contains(&self.length)
            || self.title.trim() != self.title
            || !(1..=24).contains(&self.title.chars().count())
            || !self
                .title
                .chars()
                .all(|c| c.is_alphanumeric() || " -·".contains(c))
            || !self.title.chars().any(char::is_alphanumeric)
        {
            return Err(BAD);
        }
        if self.parameters.depth_shift.is_some() && self.effective_view() == View::Side {
            return Err(BAD);
        }
        self.parameters.check(self.genre)?;
        if self
            .parameters
            .guard_count
            .is_some_and(|n| n > u16::from(self.length))
        {
            return Err(BAD);
        }
        if self
            .parameters
            .checkpoint
            .is_some_and(|p| p > u16::from(self.length))
        {
            return Err(BAD);
        }
        if self
            .parameters
            .pickups
            .max(self.parameters.pendulums)
            .is_some_and(|n| n > u16::from(self.length) + 1)
        {
            return Err(BAD);
        }
        if self.chapters.len() > 31 || self.chapters.iter().any(|c| !c.chapters.is_empty()) {
            return Err(BAD);
        }
        let mut count = 0;
        for c in self.chapters.iter() {
            // 委托绑定整份作品，子关不能在重试或回访时覆盖全局奖励。
            if c.parameters.has_quest()
                || c.parameters.quest_chain.is_some()
                || c.parameters.encounters.is_some()
                || c.parameters.guides.is_some()
            {
                return Err(BAD);
            }
            c.validate()?;
        }
        for level in self.levels() {
            count += if level.genre == 4 && level.parameters.guard_count.is_none() {
                2
            } else {
                1
            };
        }
        if count > 32 {
            return Err(BAD);
        }
        if let Some(steps) = &self.parameters.quest_chain {
            let capacity = self.levels().map(Self::capacity).collect::<Vec<_>>();
            if !super::chain_validation::validate(steps, &capacity) {
                return Err(BAD);
            }
        }
        // 向导位于动作关的首块静态台，不能把不支持交互的玩法也报作已生成。
        if let Some(rows) = &self.parameters.guides
            && (!super::guide::validate(rows, self.chapters.len() + 1)
                || rows.iter().any(|g| !matches!(self.level(usize::from(g.chapter - 1)).genre, 4 | 5 | 15)))
        {
            return Err(BAD);
        }
        if let Some(rows) = &self.parameters.encounters
            && !super::encounter::validate(
                rows,
                self.chapters.len() + 1,
                self.parameters.quest_chain.as_deref().unwrap_or_default(),
            )
        {
            return Err(BAD);
        }
        if let Some(plan) = self.parameters.quest() {
            let (kills, letters) = self
                .levels()
                .map(Self::capacity)
                .fold((0, 0), |(k, l), (a, b)| (k + a, l + b));
            if !plan.valid(kills, letters) {
                return Err(BAD);
            }
        }
        Ok(())
    }
    pub(crate) fn levels(&self) -> impl Iterator<Item = &Spec> {
        std::iter::once(self).chain(&self.chapters)
    }
    pub(crate) fn level(&self, i: usize) -> &Spec {
        if i == 0 { self } else { &self.chapters[i - 1] }
    }
    pub(crate) fn chapter_starts(&self) -> Result<Vec<usize>> {
        if self.chapters.is_empty() {
            return Ok(vec![0]);
        }
        self.validate()?;
        Ok(super::sequence::compile(self.levels())?.1)
    }
    // 给模型的上下文只包含这份可见配置。历史正文、存档、目录与标识均不进入发包。
    pub fn describe(&self) -> String {
        if !self.chapters.is_empty() {
            // 多关按有序结构回传，避免同名关卡混淆。不携带运行进度及项目身份。
            return serde_json::to_string(self).expect("play spec");
        }
        let mut summary = format!(
            "{}，类型{}，视角{:?}，种子{}，难度{}，规模{}",
            self.title, self.genre, self.view, self.seed, self.difficulty, self.length
        );
        if let Ok(serde_json::Value::Object(values)) = serde_json::to_value(&self.parameters) {
            for (name, value) in values {
                summary.push_str(&format!("，{name}={value}"))
            }
        }
        summary
    }
    pub fn effective_view(&self) -> View {
        // 试玩和对话对比共用同一投影约束，避免同一屏幕点代表不同落脚点。
        let side = matches!(self.genre, 2 | 4 | 5 | 15 | 18);
        match (side, self.view) {
            (true, View::Top) => View::Side,
            (false, View::Side) => View::Top,
            (_, v) => v,
        }
    }
    pub(crate) fn rules(&self) -> Result<Rules> {
        super::flow::Program::read(self)?.compile()
    }
    pub(super) fn lower_rules(&self) -> Result<Rules> {
        self.validate()?;
        // 单个成长战场同样走 Story，重试、重放和跨类型切幕只有一份账本。
        if !self.chapters.is_empty()
            || self.parameters.arena_xp.is_some()
            || self.parameters.has_quest()
            || self.parameters.quest_chain.is_some()
            || self.parameters.encounters.is_some()
            || self.parameters.guides.is_some()
        {
            return Ok(super::sequence::compile(self.levels())?.0);
        }
        self.single_rules()
    }
    pub(crate) fn single_rules(&self) -> Result<Rules> {
        let view = self.effective_view();
        let mut rules = match self.genre {
            1 | 8 | 12 | 16 | 17 => super::activities::build(self)?,
            2 | 3 | 13 | 14 | 18 | 19 => super::arcade::build(self)?,
            4 | 5 | 15 => course(self, view)?,
            6 | 7 | 9 | 10 | 11 => arena_rules(self),
            _ => return Err(BAD),
        };
        self.parameters.apply(&mut rules);
        Ok(rules)
    }
    pub fn game(&self, project: Uuid, snapshot: Uuid) -> Result<Game> {
        Ok(Game {
            project,
            snapshot,
            view: self.effective_view(),
            rules: self.rules()?,
        })
    }
}
fn course(s: &Spec, view: View) -> Result<Rules> {
    use platform::{Block, Kind::*};
    let end = usize::from(s.length) + 1;
    // 只有显式要求守卫的动作关才改为同场战斗。既有作品仍先踩踏，再进格斗幕。
    let combat = super::deck::Combat::from_spec(s);
    let legacy_duel = s.genre == 4 && combat.is_none();
    let respawn_index = s.parameters.checkpoint.unwrap_or_default();
    let mut blocks = vec![];
    let mut x = 0;
    let gap = s
        .parameters
        .platform_gap
        .map_or(400 + i32::from(s.difficulty) * 130, i32::from);
    let shift = i32::from(s.parameters.depth_shift.unwrap_or_default());
    for i in 0..=end {
        let y = if i == 0 {
            0
        } else {
            ((usize::from(s.seed) + i) % 3) as i32 * 190
        };
        let kind = if i == 0 {
            Solid
        } else if i == end || i == usize::from(respawn_index) {
            Checkpoint
        } else if i == 1 && s.genre == 15 {
            DoubleJump
        } else if i == 2 && legacy_duel {
            Stomp
        } else if i % 3 == 0 {
            OneWay
        } else {
            Solid
        };
        let moving = i > 1 && i % 2 == 0 && i < end && !matches!(kind, Stomp | Checkpoint);
        // 踩踏后只移除上层。反弹落回原地或失足复位后，仍有静态底座可供再次起跳。
        if kind == Stomp {
            blocks.push(Block {
                min: [x, y - 480, 0],
                max: [x + 2200, y - 180, 2600],
                kind: Solid,
                travel: [0; 3],
                half: 0,
            });
        }
        let thickness = if kind == Stomp { 180 } else { 480 };
        // 缩窄交替的前后台面，始终保留全宽起点。旧配置没有偏移时几何与旧回放一致。
        let near = if i > 0 && i % 2 == 0 { 2 * shift } else { 0 };
        let far = if i % 2 == 1 { 2600 - 2 * shift } else { 2600 };
        blocks.push(Block {
            min: [x, y - thickness, near],
            max: [x + 2200, y, far],
            kind,
            travel: if moving { [250, 150, 0] } else { [0; 3] },
            half: if moving { 70 } else { 0 },
        });
        x += 2200 + gap;
        if i == 1 && s.genre == 15 {
            // 最短净距 5180。普通跳含 5 步离台宽限、39 步飞行与两端半径最多 4920。
            // 最长净距含移动台偏移 5950，在首次下落初段再次起跳可以越过。
            x += 4650
        }
    }
    // 同一列可以有多个碰撞体，出口必须使用末平台的实际数组下标。
    let finish = (blocks.len() - 1) as u16;
    let mut scenes = vec![story::Scene {
        view,
        rules: Rules::Platform(platform::Rules {
            spawn: [600, 0, 1300],
            radius: 150,
            height: 550,
            kill_y: -2400,
            pickups: s.parameters.pickups.unwrap_or_default(),
            pendulums: s.parameters.pendulums.unwrap_or_default(),
            depth: view != View::Side,
            combat,
            respawn_index,
            jump: i32::from(s.parameters.jump_speed.unwrap_or(186)),
            speed: 105,
            gravity: 10,
            grace: 5,
            buffer: 6,
            blocks,
        }),
        exits: vec![story::Exit {
            goal: if s.parameters.guard_count.is_some() {
                story::Goal::ClearPlatform(finish)
            } else {
                match s.parameters.pickups.unwrap_or_default() {
                    0 => story::Goal::OnPlatform(finish),
                    count => story::Goal::WithPickups {
                        platform: finish,
                        count,
                    },
                }
            },
            to: legacy_duel.then_some(1),
            requires: None,
            grant: Some(1),
        }],
    }];
    if legacy_duel {
        scenes.push(story::Scene {
            view,
            rules: super::arcade::build(&Spec {
                genre: 18,
                ..s.clone()
            })?,
            exits: vec![story::Exit {
                goal: story::Goal::DuelWin(0),
                to: None,
                requires: Some(1),
                grant: None,
            }],
        })
    }
    Ok(Rules::Story(story::Rules {
        scenes,
        quest: None,
        chain: None,
        encounters: None,
        guides: None,
    }))
}
fn arena_rules(s: &Spec) -> Rules {
    use arena::{Actor, Role::*};
    let width = 8 + usize::from(s.length);
    let mut open = vec![true; width * 8];
    // 掩体只放在中间两排，留出上、下和中央的贯通路径。
    for i in (3..width - 3).step_by(3) {
        open[i + width * (2 + ((usize::from(s.seed) + i) % 2) * 3)] = false
    }
    let d = u16::from(s.difficulty);
    let coop = s.genre == 10;
    let score = s.genre == 6;
    let mut actors = vec![Actor {
        id: 1,
        team: 1,
        role: Player { slot: 0 },
        spawn: [1500, 3500],
        hp: if s.genre == 9 { 82 } else { 150 },
        sight: 6800,
        hearing: 7000,
        speed: 80,
        power: 26,
        cooldown: 11,
    }];
    if matches!(s.genre, 7 | 10 | 11) {
        actors.push(Actor {
            id: 2,
            role: if coop {
                Player { slot: 1 }
            } else {
                Partner { leader: 1 }
            },
            spawn: [1500, 5500],
            ..actors[0].clone()
        })
    }
    // 三人编队显式选择后才生成第二个伙伴。支援位具有独立的射程、伤害和冷却。
    if s.genre == 11 && matches!(s.parameters.squad, Some(3 | 4)) {
        actors.push(Actor {
            id: 3,
            role: Partner { leader: 1 },
            spawn: [1500, 1500],
            hp: 105,
            power: 17,
            cooldown: 16,
            sight: 7500,
            ..actors[0].clone()
        });
    }
    let x = width as i32 * 1000 - 1500;
    for i in 0..s.length {
        actors.push(Actor {
            id: 10 + u16::from(i),
            team: 2,
            role: Guard,
            spawn: [x, 1500 + i32::from(i) * 1000],
            hp: 32 + d * 5,
            sight: 3600 + d * 360,
            hearing: 6500,
            speed: 23 + 3 * d,
            power: 4 + d,
            cooldown: 57 - 4 * d,
        })
    }
    let mut checkpoints = vec![];
    if !score {
        if matches!(s.genre, 7 | 9 | 11) {
            checkpoints.push(arena::Checkpoint {
                pads: vec![[x / 2, 1500]],
                radius: 550,
                hold: 24,
                require_clear: false,
            })
        }
        checkpoints.push(arena::Checkpoint {
            pads: if coop {
                vec![[x, 3500], [x, 5500]]
            } else {
                vec![[x, 4500]]
            },
            radius: 600,
            hold: 22,
            require_clear: !matches!(s.genre, 9 | 10),
        })
    }
    Rules::Arena(arena::Rules {
        squad: s.parameters.squad,
        arena_xp: s.parameters.arena_xp,
        width: width as u8,
        open,
        actors,
        checkpoints,
        memory: 140,
        respawn: (score || coop).then_some(105),
        score_limit: score.then_some(u16::from(s.length)),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_exact_versions_can_read_their_own_fields() {
        assert_eq!(
            schema(),
            "sha256:a9012a10a535e73345c50e337ba8a7b1304fff96258a57e0890100aa5aa9773b"
        );
        assert!(TASK.len() + 2048 + 3 <= 4096);
        let v6 = format!(
            "sha256:{:x}",
            Sha256::digest(format!("gg-play-spec/6\n{LONG_TASK}"))
        );
        assert_eq!(ReceiptSchema::identify(&v6), Some(ReceiptSchema::Combat));
        let v11_body = TASK.strip_suffix(party_field!()).unwrap();
        let v11 = format!("sha256:{:x}", Sha256::digest(format!("gg-play-spec/11\n{v11_body}")));
        assert_eq!(ReceiptSchema::identify(&v11), Some(ReceiptSchema::Escort));
        let v10_body = v11_body.strip_suffix("仅11另可squad=3（三人护卫编队）。").unwrap();
        let v10 = format!("sha256:{:x}", Sha256::digest(format!("gg-play-spec/10\n{v10_body}")));
        assert_eq!(ReceiptSchema::identify(&v10), Some(ReceiptSchema::Quest));
        let v9_body=v10_body.strip_suffix("跨关委托可选，仅首关parameters设questKills(击倒不同守卫数)或questLetters(收信数)或两者，正整数不超总量，必填questXp1-500，全部达成一次领奖。").unwrap();
        let v9 = format!(
            "sha256:{:x}",
            Sha256::digest(format!("gg-play-spec/9\n{v9_body}"))
        );
        assert_eq!(ReceiptSchema::identify(&v9), Some(ReceiptSchema::Squad));
        let v8_body=v9_body.replace("、小队战术squad(1掩体/2协同包抄)、每名守卫经验arenaXp1-100(跨关同guardXp规则，复生不再发)","");
        let v8 = format!(
            "sha256:{:x}",
            Sha256::digest(format!("gg-play-spec/8\n{v8_body}"))
        );
        assert_eq!(
            ReceiptSchema::identify(&v8),
            Some(ReceiptSchema::Expedition)
        );
        let old = v8_body.replace("、命中连击段数combo2-3、守卫战术guardTactic(1普通/2识招防反)、每名守卫经验guardXp1-100(跨关每100经验加5攻击上限50，仅设此项的关有效)", "");
        let v7 = format!(
            "sha256:{:x}",
            Sha256::digest(format!("gg-play-spec/7\n{old}"))
        );
        assert_eq!(ReceiptSchema::identify(&v7), Some(ReceiptSchema::Combat));
        let v5 = LONG_TASK.split_once("类型4要在台上近战").unwrap().0;
        assert_eq!(
            BEFORE_COMBAT,
            format!(
                "sha256:{:x}",
                Sha256::digest(format!("gg-play-spec/5\n{v5}"))
            )
        );
        let v4 = LONG_TASK
            .split_once("仅类型5可设parameters.jumpSpeed")
            .unwrap()
            .0;
        assert_eq!(
            BEFORE_TUNING,
            format!(
                "sha256:{:x}",
                Sha256::digest(format!("gg-play-spec/4\n{v4}"))
            )
        );
        let v3 = LONG_TASK.split_once("仅类型5可按要求设").unwrap().0;
        assert_eq!(
            BEFORE_HAZARDS,
            format!(
                "sha256:{:x}",
                Sha256::digest(format!("gg-play-spec/3\n{v3}"))
            )
        );
        let old_task = LONG_TASK.split_once("多关时第一关").unwrap().0;
        assert_eq!(
            BEFORE_CHAPTERS,
            format!(
                "sha256:{:x}",
                Sha256::digest(format!("gg-play-spec/2\n{old_task}"))
            )
        );
        let older=old_task.replace("仅5可设平台初始净距platformGap 350至1000毫米，仅5的Isometric或Spatial可设前后交错偏移depthShift 0至900毫米（0为全宽）；","");
        assert_eq!(
            BEFORE_DEPTH,
            format!(
                "sha256:{:x}",
                Sha256::digest(format!("gg-play-spec/2\n{older}"))
            )
        );
        let old = ReceiptSchema::identify(BEFORE_DEPTH).unwrap();
        let six = ReceiptSchema::identify(LEGACY).unwrap();
        let current = ReceiptSchema::identify(&schema()).unwrap();
        assert_eq!(current, ReceiptSchema::Current);
        assert!(ReceiptSchema::identify(&(schema() + "0")).is_none());
        let plain =
            r#"{"title":"桥","genre":5,"view":"Isometric","seed":7,"difficulty":1,"length":3}"#;
        let tuned = plain.replace("}", r#","parameters":{"jumpBuffer":6}}"#);
        let depth = tuned.replace("jumpBuffer", "depthShift");
        let single = ReceiptSchema::identify(BEFORE_CHAPTERS).unwrap();
        assert!(parse_receipt(&depth, single).is_ok());
        let multiple = format!(
            "{},\"chapters\":[{plain}]}}",
            plain.strip_suffix('}').unwrap()
        );
        assert!(parse_receipt(&multiple, current).is_ok());
        for key in ["squad", "arenaXp"] {
            for value in ["1", "null"] {
                let shot = plain
                    .replace("\"genre\":5", "\"genre\":6")
                    .replace("}", &format!(",\"parameters\":{{\"{key}\":{value}}}}}"));
                assert!(parse_receipt(&shot, ReceiptSchema::Expedition).is_err());
                assert!(
                    parse_receipt(
                        &multiple.replace(&format!("[{plain}]"), &format!("[{shot}]")),
                        ReceiptSchema::Expedition
                    )
                    .is_err()
                );
            }
        }
        let prior = ReceiptSchema::identify(&v7).unwrap();
        let battle = plain
            .replace("\"genre\":5", "\"genre\":4")
            .replace("}", r#","parameters":{"guardCount":1}}"#);
        assert!(parse_receipt(&battle, prior).is_ok());
        for key in ["combo", "guardTactic", "guardXp"] {
            for value in ["2", "null"] {
                let edited = battle.replace(
                    "\"guardCount\":1",
                    &format!("\"guardCount\":1,\"{key}\":{value}"),
                );
                assert!(parse_receipt(&edited, prior).is_err());
                assert!(
                    parse_receipt(
                        &multiple.replace(&format!("[{plain}]"), &format!("[{edited}]")),
                        prior
                    )
                    .is_err()
                );
            }
        }
        let v5 = ReceiptSchema::identify(BEFORE_COMBAT).unwrap();
        assert_eq!(v5, ReceiptSchema::Tuning);
        for key in [
            "guardCount",
            "activeTicks",
            "protection",
            "windup",
            "reach",
            "knockback",
        ] {
            let new = tuned.replace(r#""jumpBuffer":6"#, &format!(r#""{key}":null"#));
            let nested = multiple.replace(&format!("[{plain}]"), &format!("[{new}]"));
            assert!(parse_receipt(&new, v5).is_err());
            assert!(parse_receipt(&nested, v5).is_err());
        }
        assert!(
            parse_receipt(
                &multiple.replace(
                    r#""length":3"#,
                    r#""length":3,"parameters":{"checkpoint":1,"jumpSpeed":195,"pickups":2}"#
                ),
                v5
            )
            .is_ok()
        );
        let v4 = ReceiptSchema::identify(BEFORE_TUNING).unwrap();
        assert_eq!(v4, ReceiptSchema::Hazards);
        assert!(parse_receipt(&multiple, v4).is_ok());
        for param in [
            r#""jumpSpeed":186"#,
            r#""checkpoint":2"#,
            r#""checkpoint":null"#,
        ] {
            let new = tuned.replace(r#""jumpBuffer":6"#, param);
            let nested = multiple.replace(&format!("[{plain}]"), &format!("[{new}]"));
            for body in [new, nested] {
                assert!(parse_receipt(&body, current).is_ok());
                assert!(parse_receipt(&body, v4).is_err());
            }
        }
        let v3 = ReceiptSchema::identify(BEFORE_HAZARDS).unwrap();
        assert!(parse_receipt(&multiple, v3).is_ok());
        for key in ["pickups", "pendulums"] {
            let new = tuned.replace("jumpBuffer", key).replace(":6}", ":2}");
            let nested = multiple.replace(&format!("[{plain}]"), &format!("[{new}]"));
            assert!(parse_receipt(&new, current).is_ok());
            assert!(parse_receipt(&nested, current).is_ok());
            assert!(parse_receipt(&new, v3).is_err());
            assert!(parse_receipt(&nested, v3).is_err());
            assert!(parse_receipt(&nested, v4).is_ok());
        }
        for rev in [six, old, single] {
            assert!(parse_receipt(&multiple, rev).is_err());
        }
        for rev in [six, old, single, current] {
            assert!(parse_receipt(plain, rev).is_ok());
        }
        assert!(parse_receipt(&tuned, six).is_err());
        assert!(parse_receipt(&tuned, old).is_ok());
        assert!(parse_receipt(&depth, old).is_err());
        assert!(parse_receipt(&depth, current).is_ok());
        assert!(parse_receipt(&depth.replace("Shift\":6", "Shift\":null"), old).is_err());
        assert!(
            parse_receipt(
                &depth
                    .replace("depthShift", "platformGap")
                    .replace("Gap\":6", "Gap\":450"),
                old
            )
            .is_err()
        );
    }
    #[test]
    fn strict_input() {
        let text = r#"{"title":"小岛","genre":1,"view":"Top","difficulty":1,"length":2,"seed":0}"#;
        assert_eq!(parse(text).unwrap().genre, 1);
        for bad in [
            text.replace("小岛", "../a"),
            text.replace("1,", "21,"),
            text.replace("0}", "0,\"seed\":9}"),
            text.replace("0}", "0,\"js\":true}"),
            format!("{text}{text}"),
        ] {
            assert!(parse(&bad).is_err())
        }
        assert!(!requested("讨论制作玩法：跳跃"));
        assert!(requested("制作玩法：小岛"));
    }
    #[test]
    fn all_genres_start_in_each_camera() {
        for genre in 1..=19 {
            for view in [View::Side, View::Top, View::Isometric, View::Spatial] {
                for (difficulty, length, seed) in [(1, 2, 0), (5, 6, 65535)] {
                    let s = Spec {
                        title: "长夜".into(),
                        parameters: Default::default(),
                        chapters: vec![],
                        genre,
                        view,
                        difficulty,
                        length,
                        seed,
                    };
                    let g = s.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
                    let a = g
                        .clone()
                        .start(Uuid::new_v4())
                        .unwrap_or_else(|e| panic!("{genre} {e}"));
                    g.resume(a.cursor().run, &a.save().unwrap()).unwrap();
                }
            }
        }
    }
}
