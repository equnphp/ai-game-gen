//! 只比较当前分支已采用的配置与待试玩配置。摘要不依赖模型自述，也不进入发包或存档。
use super::{Edition, Spec};
use crate::gameplay::{View, genre, parameters::Parameters};
fn tr(names: [&'static str; 7], i: usize) -> &'static str {
    names.get(i).copied().unwrap_or(names[0])
}

pub(super) fn versions(i: usize, core: &str, version: u64) -> String {
    let project = tr(
        [
            "Project",
            "工程",
            "工程",
            "プロジェクト",
            "프로젝트",
            "Proyecto",
            "Projet",
        ],
        i,
    );
    let play = tr(
        ["Play", "玩法", "玩法", "遊び方", "플레이", "Juego", "Jeu"],
        i,
    );
    format!("{project} v{core} · {play} v{version}")
}

fn view(v: View, i: usize) -> &'static str {
    match v {
        View::Side => tr(
            [
                "2D side",
                "2D 横版",
                "2D 橫版",
                "2D 横",
                "2D 횡",
                "2D lateral",
                "2D profil",
            ],
            i,
        ),
        View::Top => tr(
            [
                "2D top",
                "2D 俯视",
                "2D 俯視",
                "2D 俯瞰",
                "2D 탑뷰",
                "2D cenital",
                "2D dessus",
            ],
            i,
        ),
        View::Isometric => "2.5D",
        View::Spatial => tr(
            [
                "3D perspective",
                "3D 透视",
                "3D 透視",
                "3D 透視",
                "3D 원근",
                "3D perspectiva",
                "3D perspective",
            ],
            i,
        ),
    }
}
// 仅在收到候选时编译一次。直接读执行器最终规则，同字段有多组默认值时保留全部取值。
type Values = std::collections::BTreeMap<&'static str, std::collections::BTreeSet<u16>>;
#[derive(Clone)]
pub(super) struct Resolved(Vec<Vec<Values>>, Vec<Vec<Values>>);
impl Resolved {
    pub(super) fn new(old: &Spec, new: &Spec) -> super::Result<Self> {
        fn one(r: &crate::gameplay::Rules) -> Values {
            let mut out = Values::new();
            read(r, &mut out);
            out
        }
        // 分别保留每一关的每一幕。两个关卡互换数值时，全局去重会把修改藏掉。
        fn compile(spec: &Spec) -> super::Result<Vec<Vec<Values>>> {
            spec.validate()?;
            spec.levels()
                .map(|level| {
                    Ok(match level.single_rules()? {
                        crate::gameplay::Rules::Story(s) => {
                            s.scenes.iter().map(|v| one(&v.rules)).collect()
                        }
                        r => vec![one(&r)],
                    })
                })
                .collect()
        }
        Ok(Self(compile(old)?, compile(new)?))
    }
}
fn read(r: &crate::gameplay::Rules, out: &mut Values) {
    use crate::gameplay::{Rules, arena::Role};
    let mut add = |name: &'static str, v: u16| {
        out.entry(name).or_default().insert(v);
    };
    match r {
        Rules::Campaign(r) => {
            for s in &r.stations {
                add("batch_minutes", s.duration);
            }
            for b in &r.battles {
                for a in b.board.units.iter().filter(|u| u.team == 0) {
                    add("team_health", a.hp);
                    add("team_damage", a.power);
                }
            }
        }
        Rules::Tactics(r) => {
            for a in r.units.iter().filter(|u| u.team == 0) {
                add("team_health", a.hp);
                add("team_damage", a.power);
            }
        }
        Rules::Story(r) => {
            for s in &r.scenes {
                read(&s.rules, out)
            }
        }
        Rules::Assembly(r) => add("stamina", r.stamina),
        Rules::Road(r) => add("top_speed", r.max_speed),
        Rules::Sports(r) => add("seconds", (r.ticks / 60) as u16),
        Rules::Duel(r) => {
            add("seconds", (r.round_ticks / 60) as u16);
            add("health", r.hp);
        }
        Rules::Arena(r) => {
            add("squad", r.squad.unwrap_or(0));
            add("arena_xp", r.arena_xp.unwrap_or(0));
            for a in &r.actors {
                match a.role {
                    Role::Guard => {
                        add("enemy_health", a.hp);
                        add("enemy_damage", a.power);
                    }
                    Role::Player { .. } => {
                        add("health", a.hp);
                        add("damage", a.power);
                        add("cooldown", a.cooldown);
                    }
                    _ => {}
                }
            }
            for cp in &r.checkpoints {
                add("hold_ticks", cp.hold);
            }
            if let Some(score) = r.score_limit {
                add("win_score", score);
            }
        }
        Rules::Platform(r) => {
            if let Some(c) = &r.combat {
                for (k, v) in [
                    ("guard_count", c.count),
                    ("guard_xp", c.guard_xp.unwrap_or(0)),
                    ("guard_tactic", c.guard_tactic.unwrap_or(1)),
                    ("combo", c.combo.unwrap_or(1)),
                    ("windup", c.windup),
                    ("active_ticks", c.active_ticks),
                    ("knockback", c.knockback),
                    ("protection", c.protection),
                    ("reach", c.reach),
                    ("health", c.health),
                    ("damage", c.damage),
                    ("enemy_health", c.enemy_health),
                    ("enemy_damage", c.enemy_damage),
                ] {
                    add(k, v);
                }
            }
            add("jump_buffer", r.buffer.into());
            add("pickups", r.pickups);
            add("pendulums", r.pendulums);
            add("checkpoint", r.respawn_index);
            if let Ok(speed) = u16::try_from(r.jump) {
                add("jump_speed", speed);
            }
            if let [a, b, ..] = r.blocks.as_slice() {
                if let Ok(gap) = u16::try_from(b.min[0] - a.max[0]) {
                    add("platform_gap", gap);
                }
                if r.depth {
                    let delta = (b.min[2] + b.max[2] - a.min[2] - a.max[2]).unsigned_abs() / 2;
                    if let Ok(delta) = u16::try_from(delta) {
                        add("depth_shift", delta);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
fn describe(saved: &Edition, proposed: &Spec, i: usize) -> String {
    let values = Resolved::new(&saved.spec, proposed).unwrap();
    summary(saved, proposed, &values, i)
}
pub(super) fn summary(saved: &Edition, proposed: &Spec, values: &Resolved, i: usize) -> String {
    let mut rows = vec![];
    // 同名向导也可能只改变一句提示。逐关核对完整的问答内容，不只比较话题数。
    let describe = |row: Option<&crate::gameplay::guide::Guide>| {
        row.map_or_else(
            || "—".to_string(),
            |g| {
                g.members().map(|g| {
                let topics = g
                    .topics
                    .iter()
                    .map(|t| format!("{} → {}", t.label, t.reply))
                    .collect::<Vec<_>>()
                    .join(" / ");
                let mut line = format!("{} · {}  〔{}〕", g.speaker, g.greeting, topics);
                if let Some(life)=&g.life {
                    line.push_str(&format!(" · {} · {} ↔ {} · {} mm/t",life.job,life.faction,life.rival,life.pace));
                }
                line
                }).collect::<Vec<_>>().join(" / ")
            },
        )
    };
    let old = saved.spec.parameters.guides.as_deref().unwrap_or_default();
    let new = proposed.parameters.guides.as_deref().unwrap_or_default();
    for chapter in 1..=32 {
        let a = old.iter().find(|g| g.chapter == chapter);
        let b = new.iter().find(|g| g.chapter == chapter);
        if a != b {
            rows.push(format!(
                "{}  {} → {}",
                crate::gameplay::guide_copy::heading(i, chapter),
                describe(a),
                describe(b)
            ));
        }
    }
    // 以作者关号对齐。即使分支数量不变也要展示台词、回答顺序与跳往的关卡。
    let before = saved
        .spec
        .parameters
        .encounters
        .as_deref()
        .unwrap_or_default();
    let after = proposed
        .parameters
        .encounters
        .as_deref()
        .unwrap_or_default();
    let describe = |row: Option<&crate::gameplay::encounter::Encounter>| {
        row.map_or_else(
            || "—".to_string(),
            |e| {
                let choices = e
                    .choices
                    .iter()
                    .map(|c| {
                        format!(
                            "{} → {}",
                            c.label,
                            crate::gameplay::encounter_copy::destination(i, c.to)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                format!("{} · {}  〔{}〕", e.speaker, e.line, choices)
            },
        )
    };
    for chapter in 1..=32 {
        let a = before.iter().find(|e| e.chapter == chapter);
        let b = after.iter().find(|e| e.chapter == chapter);
        if a != b {
            rows.push(format!(
                "{}  {} → {}",
                crate::gameplay::encounter_copy::heading(i, chapter),
                describe(a),
                describe(b)
            ));
        }
    }
    // 仅比较步数和奖励总额会漏掉交付关、顺序、目标或单步奖励的改变。
    let old = saved
        .spec
        .parameters
        .quest_chain
        .as_deref()
        .unwrap_or_default();
    let new = proposed
        .parameters
        .quest_chain
        .as_deref()
        .unwrap_or_default();
    if old != new {
        let step_line = |entry: Option<&crate::gameplay::chain::Step>, n: usize, total: usize| {
            entry.map_or_else(
                || "—".into(),
                |s| {
                    crate::gameplay::chain_copy::progress(
                        i,
                        n,
                        total,
                        s.chapter,
                        s.goal.label(),
                        0,
                        s.count,
                        s.xp,
                    )
                },
            )
        };
        for n in 0..old.len().max(new.len()) {
            if old.get(n) != new.get(n) {
                rows.push(format!(
                    "{} → {}",
                    step_line(old.get(n), n, old.len()),
                    step_line(new.get(n), n, new.len())
                ));
            }
        }
    }
    let total = values.0.len().max(values.1.len());
    for n in 0..total {
        let section = if total > 1 {
            format!("#{} ", n + 1)
        } else {
            String::new()
        };
        let add_remove = |sign: &str, s: &Spec| {
            format!(
                "{section}{sign} {} · {} · {} · {} / {} / {}",
                s.title,
                genre::label(s.genre, i),
                view(s.effective_view(), i),
                s.seed,
                s.difficulty,
                s.length
            )
        };
        match (values.0.get(n), values.1.get(n)) {
            (Some(old), Some(new)) => {
                let a = saved.spec.level(n);
                let b = proposed.level(n);
                for k in 0..old.len().max(new.len()) {
                    let empty = Values::new();
                    let changes = level_diff(
                        a,
                        b,
                        (old.get(k).unwrap_or(&empty), new.get(k).unwrap_or(&empty)),
                        i,
                        k,
                    );
                    if changes.is_empty() {
                        continue;
                    }
                    let scene = if old.len().max(new.len()) > 1 {
                        format!("·{} ", k + 1)
                    } else {
                        String::new()
                    };
                    rows.push(format!("{section}{scene}{}", changes.join("    ·    ")))
                }
            }
            (None, Some(_)) => rows.push(add_remove("+", proposed.level(n))),
            (Some(_), None) => rows.push(add_remove("−", saved.spec.level(n))),
            _ => unreachable!(),
        }
    }
    if rows.is_empty() {
        let msg = tr(
            [
                "Same settings as",
                "配置与已采用版本相同",
                "設定與已採用版本相同",
                "設定は同じです",
                "설정 동일",
                "Mismos ajustes que",
                "Mêmes réglages que",
            ],
            i,
        );
        format!("{msg} v{}", saved.version)
    } else {
        let msg = tr(
            [
                "Changes from",
                "对比已采用的玩法",
                "對比已採用的玩法",
                "変更元",
                "변경 전",
                "Cambios desde",
                "Changements depuis",
            ],
            i,
        );
        format!("{msg} v{}\n{}", saved.version, rows.join("    ·    "))
    }
}
fn level_diff(
    before: &Spec,
    proposed: &Spec,
    values: (&Values, &Values),
    i: usize,
    scene: usize,
) -> Vec<String> {
    let mut rows = Vec::new();
    let mut diff = |names, a: String, b: String| {
        if a != b {
            rows.push(format!("{} {a} → {b}", tr(names, i)));
        }
    };
    if scene == 0 {
        diff(
            ["Title", "名称", "名稱", "名前", "이름", "Nombre", "Nom"],
            before.title.clone(),
            proposed.title.clone(),
        );
        diff(
            ["Type", "类型", "類型", "種類", "유형", "Tipo", "Type"],
            genre::label(before.genre, i).into(),
            genre::label(proposed.genre, i).into(),
        );
        // 当前视角使用引擎实际选择的投影。视角请求被约束时，额外说明原始选择。
        diff(
            ["View", "视角", "視角", "視点", "시점", "Vista", "Vue"],
            view(before.effective_view(), i).into(),
            view(proposed.effective_view(), i).into(),
        );
        if before.effective_view() != before.view || proposed.effective_view() != proposed.view {
            diff(
                [
                    "Requested view",
                    "请求视角",
                    "要求視角",
                    "指定視点",
                    "요청 시점",
                    "Vista solicitada",
                    "Vue demandée",
                ],
                view(before.view, i).into(),
                view(proposed.view, i).into(),
            );
        }
        diff(
            [
                "Seed",
                "种子",
                "種子",
                "シード",
                "시드",
                "Semilla",
                "Graine",
            ],
            before.seed.to_string(),
            proposed.seed.to_string(),
        );
        diff(
            [
                "Difficulty",
                "难度",
                "難度",
                "難易度",
                "난이도",
                "Dificultad",
                "Difficulté",
            ],
            before.difficulty.to_string(),
            proposed.difficulty.to_string(),
        );
        diff(
            ["Size", "规模", "規模", "規模", "규모", "Tamaño", "Taille"],
            before.length.to_string(),
            proposed.length.to_string(),
        );
    }
    let default = tr(
        [
            "Default",
            "默认",
            "預設",
            "既定",
            "기본",
            "Predeterminado",
            "Par défaut",
        ],
        i,
    );
    let value = |key: &str, raw: Option<u16>, table: &Values| {
        if let Some(n) = raw {
            return n.to_string();
        }
        if let Some(set) = table.get(key) {
            let numbers = set.iter().map(u16::to_string).collect::<Vec<_>>().join("/");
            format!("{numbers} ({default})")
        } else {
            "—".to_owned()
        }
    };
    // 完整解构使新增可调参数必须同步补充对比。留空表示交由规则计算，不等价于零。
    macro_rules! compare {
        ($($field:ident => $names:expr),+ $(,)?)=>{
            // 链是整案的有序步骤，在 summary 中逐项比较，其余参数仍须完整列举。
            let Parameters { quest_chain: _, encounters: _, guides: _, $($field),+ }=before.parameters;
            $(if (scene==0 && $field!=proposed.parameters.$field) || values.0.get(stringify!($field))!=values.1.get(stringify!($field)) {
                diff($names,value(stringify!($field),if scene==0{$field}else{None},values.0),value(stringify!($field),if scene==0{proposed.parameters.$field}else{None},values.1));
            })+
        }
    }
    compare!(
        batch_minutes=>["Min/item","每件耗时（分钟）","每件耗時（分鐘）","分/個","분/개","Min/unidad","Min/unité"],
        stamina=>["Stamina","体力","體力","スタミナ","스태미나","Energía","Endurance"],
        top_speed=>["Speed (mm/tick)","极速 (毫米/步)","極速 (毫米/步)","最高速 (mm/刻み)","최고 속도 (mm/틱)","Velocidad (mm/paso)","Vitesse (mm/pas)"],
        platform_gap=>["Initial gap (mm)","初始净距（毫米）","初始淨距（毫米）","初期間隔 (mm)","초기 간격 (mm)","Separación inicial (mm)","Écart initial (mm)"],
        depth_shift=>["Depth offset (mm)","前后偏移（毫米）","前後偏移（毫米）","奥行きのずれ (mm)","깊이 오프셋 (mm)","Desfase de fondo (mm)","Décalage en profondeur (mm)"],
        squad=>["Squad tactics","小队战术","小隊戰術","部隊戦術","분대 전술","Tácticas de equipo","Tactique d’équipe"],
        quest_kills=>["Quest KOs","委托击倒数","委託擊倒數","依頼の撃破数","의뢰 처치 수","KO de misión","KO de quête"],
        quest_letters=>["Quest letters","委托信件数","委託信件數","依頼の手紙数","의뢰 편지 수","Cartas de misión","Lettres de quête"],
        quest_xp=>["Quest XP","委托经验","委託經驗","依頼の経験値","의뢰 경험치","EXP de misión","EXP de quête"],
        arena_xp=>["Arena XP per guard","战场守卫经验","戰場守衛經驗","戦場の番兵経験値","전장 경비 경험치","EXP por guardia en combate","EXP par garde en combat"],
        guard_xp=>["XP per guard","每名守卫经验","每名守衛經驗","番兵ごとの経験値","경비당 경험치","EXP por guardia","EXP par garde"],
        guard_tactic=>["Guard tactics","守卫战术","守衛戰術","番兵の戦術","경비 전술","Táctica de guardia","Tactique de garde"],
        combo=>["Combo length","连击段数","連擊段數","連撃数","연속 공격 수","Golpes por combo","Coups par combo"],
        guard_count=>["Guards","守卫数","守衛數","番兵の数","경비 수","Guardias","Gardes"],
        windup=>["Windup (ticks)","攻击前摇（帧）","攻擊前搖（幀）","攻撃予備動作 (F)","공격 준비 (틱)","Preparación (pasos)","Préparation (pas)"],
        active_ticks=>["Active ticks","攻击有效帧","攻擊有效幀","攻撃判定 (F)","공격 판정 (틱)","Pasos activos","Durée active (pas)"],
        knockback=>["Knockback","击退强度","擊退強度","ノックバック","넉백","Empuje","Recul"],
        protection=>["Invulnerability (ticks)","受击保护（帧）","受擊保護（幀）","無敵時間 (F)","무적 시간 (틱)","Invulnerabilidad (pasos)","Invulnérabilité (pas)"],
        reach=>["Reach (mm)","攻击距离（毫米）","攻擊距離（毫米）","攻撃範囲 (mm)","공격 거리 (mm)","Alcance (mm)","Portée (mm)"],
        pickups=>["Letters","信件数","信件數","手紙","편지","Cartas","Lettres"],
        checkpoint=>["Midway flag","中途复活旗","中途復活旗","中間フラグ","중간 깃발","Bandera intermedia","Drapeau intermédiaire"],
        jump_speed=>["Jump speed (mm/tick)","起跳初速（毫米/步）","起跳初速（毫米/步）","初速 (mm/フレーム)","점프 속도 (mm/틱)","Salto (mm/paso)","Saut (mm/pas)"],
        pendulums=>["Pendulums","摆锤数","擺錘數","振り子","진자","Péndulos","Pendules"],
        jump_buffer=>["Jump buffer (ticks)","跳跃缓冲帧","跳躍緩衝幀","ジャンプ猶予 (F)","점프 유예 (틱)","Margen de salto (pasos)","Délai de saut (pas)"],
        health=>["HP","生命值","生命值","HP","HP","Vida","PV"],
        damage=>["Damage","伤害","傷害","ダメージ","피해","Daño","Dégâts"],
        cooldown=>["Cooldown (ticks)","冷却帧","冷卻幀","クールダウン (F)","재사용 (틱)","Recarga (pasos)","Recharge (pas)"],
        enemy_health=>["Enemy HP","敌人生命值","敵人生命值","敵HP","적 HP","Vida enemiga","PV ennemis"],
        enemy_damage=>["Enemy damage","敌人伤害","敵人傷害","敵ダメージ","적 피해","Daño enemigo","Dégâts ennemis"],
        win_score=>["Winning score","获胜分数","獲勝分數","勝利点","승리 점수","Puntos para ganar","Score requis"],
        hold_ticks=>["Capture (ticks)","占点帧","佔點幀","占領 (F)","점령 (틱)","Captura (pasos)","Capture (pas)"],
        team_health=>["Team HP","队员生命值","隊員生命值","味方HP","아군 HP","Vida del equipo","PV de l’équipe"],
        team_damage=>["Team damage","队员伤害","隊員傷害","味方ダメージ","아군 피해","Daño del equipo","Dégâts de l’équipe"],
        seconds=>["Duration (s)","时长（秒）","時長（秒）","時間 (秒)","시간 (초)","Duración (s)","Durée (s)"],
    );
    rows
}
#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    fn edition() -> Edition {
        Edition {
            version: 3,
            source: "private".into(),
            proposal: Uuid::new_v4(),
            snapshot: Uuid::new_v4(),
            spec: Spec {
                title: "星灯".into(),
                genre: 1,
                view: View::Isometric,
                seed: 1,
                difficulty: 1,
                length: 3,
                chapters: vec![],
                parameters: Parameters {
                    batch_minutes: Some(37),
                    ..Default::default()
                },
            },
        }
    }
    #[test]
    fn identical_global_values_still_show_each_chapter_change() {
        let mut e = edition();
        e.spec.parameters.batch_minutes = Some(10);
        let mut next = e.spec.clone();
        next.parameters.batch_minutes = Some(30);
        e.spec.chapters.push(next);
        let mut s = e.spec.clone();
        std::mem::swap(&mut s.parameters, &mut s.chapters[0].parameters);
        let text = describe(&e, &s, 1);
        for part in ["#1", "10 → 30", "#2", "30 → 10"] {
            assert!(text.contains(part), "{text}")
        }
    }
    #[test]
    fn compares_course_dimensions_using_the_actual_stage() {
        let mut e = edition();
        e.spec.genre = 5;
        e.spec.view = View::Isometric;
        e.spec.difficulty = 1;
        e.spec.parameters = Parameters::default();
        let mut s = e.spec.clone();
        s.parameters.depth_shift = Some(800);
        s.parameters.platform_gap = Some(720);
        let text = describe(&e, &s, 1);
        assert!(text.contains("初始净距（毫米） 530 (默认) → 720"), "{text}");
        assert!(text.contains("前后偏移（毫米） 0 (默认) → 800"), "{text}");
    }
    #[test]
    fn compares_with_adopted_rules_not_the_last_message() {
        let e = edition();
        let mut s = e.spec.clone();
        s.parameters.batch_minutes = Some(20);
        assert_eq!(
            describe(&e, &s, 1),
            "对比已采用的玩法 v3\n每件耗时（分钟） 37 → 20"
        );
        s.length = 4;
        s.difficulty = 3;
        for i in 0..7 {
            let t = describe(&e, &s, i);
            assert_eq!(t.matches('→').count(), 3);
            assert!(!t.contains("private"));
            assert!(t.contains("3 → 4") && t.contains("1 → 3") && t.contains("37 → 20"));
        }
        assert_eq!(versions(1, "0", 3), "工程 v0 · 玩法 v3");
        assert!(!describe(&e, &e.spec, 1).contains('→'));
    }
    #[test]
    fn computed_defaults_match_the_workshop_and_the_arena() {
        let mut e = edition();
        e.spec.seed = 4271;
        e.spec.parameters.batch_minutes = None;
        let mut s = e.spec.clone();
        s.parameters.batch_minutes = Some(20);
        assert!(describe(&e, &s, 1).contains("37 (默认) → 20"));
        e.spec = s;
        let mut dropped = e.spec.clone();
        dropped.parameters.batch_minutes = None;
        assert!(describe(&e, &dropped, 1).contains("20 → 37 (默认)"));
        e.spec = dropped;
        e.spec.genre = 7;
        let mut shooter = e.spec.clone();
        shooter.parameters.hold_ticks = Some(30);
        assert!(describe(&e, &shooter, 1).contains("22/24 (默认) → 30"));
    }
    #[test]
    fn dropped_override_and_camera_constraint_are_visible() {
        let e = edition();
        let mut s = e.spec.clone();
        s.parameters.batch_minutes = None;
        s.genre = 5;
        s.view = View::Top;
        let t = describe(&e, &s, 1);
        assert!(
            t.contains("37 → —") && t.contains("2.5D → 2D 横版") && t.contains("2.5D → 2D 俯视")
        );
    }
}
