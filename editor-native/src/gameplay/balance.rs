//! 作者章节的静态规则预算。只读正式编译结果，不推进时钟、不估算难度分或通关率。
//! 同队人数和单体生命取单场上限，战棋编队含可解锁成员。经验按可领取的唯一来源计，
//! 不包含依赖实际关系、随机委托与玩家选择的动态收入。
use super::{Rules, arena, blueprint::Spec, platform, tactics};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Metric {
    PlayerHp,
    EnemyHp,
    Guards,
    Pickups,
    Blocks,
    Checkpoints,
    Exp,
    Enemies,
    Allies,
    Attacks,
    Players,
    Gates,
    Parts,
    Rounds,
    Minutes,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    /// 作者关号从 1 开始，与工作流的节点编号一致。
    pub chapter: usize,
    pub difficulty: u8,
    /// 编译后实际运行幕数。一个旧版动作关可同时含平台与决斗幕。
    pub units: usize,
    pub metrics: Vec<(Metric, u64)>,
}

#[derive(Default)]
struct Budget {
    values: BTreeMap<Metric, u64>,
    // 与委托的去重容量一致。赛车道具不算信件，复生不产生新守卫身份。
    kills: u16,
    letters: u16,
}

impl Budget {
    fn add(&mut self, key: Metric, n: u64) {
        *self.values.entry(key).or_default() += n;
    }

    fn peak(&mut self, key: Metric, n: u64) {
        let value = self.values.entry(key).or_default();
        *value = (*value).max(n);
    }

    fn guards(&mut self, count: u16, limit: Option<u16>, xp: Option<u16>) {
        self.add(Metric::Guards, u64::from(count));
        // 达到比分立即结算。低分局可击倒的不同守卫数小于布置数，高分局也不按复生次数发奖。
        let eligible = count.min(limit.unwrap_or(count));
        self.kills += eligible;
        if let Some(reward) = xp {
            self.add(Metric::Exp, u64::from(eligible) * u64::from(reward));
        }
    }

    fn board(&mut self, r: &tactics::Rules, team: u8) {
        let mut friendly = 0u64;
        let mut hostile = 0u64;
        for unit in &r.units {
            if unit.team == team {
                friendly += 1;
                self.peak(Metric::PlayerHp, u64::from(unit.hp));
            } else {
                hostile += 1;
                self.peak(Metric::EnemyHp, u64::from(unit.hp));
            }
        }
        // 同一角色可逐场出战，不能把三场三人队展示成九个队友。
        self.peak(Metric::Allies, friendly);
        self.peak(Metric::Enemies, hostile);
    }

    fn arena(&mut self, r: &arena::Rules) {
        use arena::Role;
        let (mut players, mut partners, mut guards) = (0u64, 0u64, 0u16);
        for actor in &r.actors {
            match (&actor.role, actor.team) {
                (Role::Player { .. }, 1) => {
                    players += 1;
                    self.peak(Metric::PlayerHp, u64::from(actor.hp));
                }
                (Role::Partner { .. }, 1) => partners += 1,
                (Role::Guard, 2) => {
                    guards += 1;
                    self.peak(Metric::EnemyHp, u64::from(actor.hp));
                }
                _ => {}
            }
        }
        self.peak(Metric::Players, players);
        self.peak(Metric::Allies, partners);
        self.guards(guards, r.score_limit, r.arena_xp);
        // 双人同时站在两个踏板上仍是同一个目标。
        self.add(Metric::Checkpoints, r.checkpoints.len() as u64);
    }

    fn platform(&mut self, r: &platform::Rules) {
        self.add(Metric::Blocks, r.blocks.len() as u64);
        self.add(Metric::Pickups, u64::from(r.pickups));
        self.letters += r.pickups;
        // 复活旗优先于旧式触地检查点，近战模式的终点也不改写重生位置。
        let checkpoints = if r.respawn_index != 0 {
            1
        } else if r.combat.is_none() {
            r.blocks
                .iter()
                .filter(|b| b.kind == platform::Kind::Checkpoint)
                .count() as u64
        } else {
            0
        };
        self.add(Metric::Checkpoints, checkpoints);
        if let Some(c) = &r.combat {
            self.peak(Metric::PlayerHp, u64::from(c.health));
            self.peak(Metric::EnemyHp, u64::from(c.enemy_health));
            self.guards(c.count, None, c.guard_xp);
        }
    }

    fn scene(&mut self, rules: &Rules) -> Result<(), &'static str> {
        use Metric::*;
        match rules {
            Rules::Platform(r) => self.platform(r),
            Rules::Arena(r) => self.arena(r),
            Rules::Tactics(r) => self.board(r, 0),
            Rules::Campaign(r) => {
                // 订单按每批加工分钟数展示，不把互斥路线的旅行和等待时间加在一起。
                for station in &r.stations {
                    self.peak(Minutes, u64::from(station.duration));
                }
                if !r.battles.is_empty() {
                    self.add(Rounds, r.battles.len() as u64);
                    for battle in &r.battles {
                        self.board(&battle.board, battle.player_team);
                    }
                }
            }
            Rules::Sports(r) => {
                let own = r.players.iter().filter(|p| p.team == 0).count();
                self.peak(Allies, own as u64);
                self.peak(Enemies, (r.players.len() - own) as u64);
            }
            Rules::Duel(r) => {
                self.peak(PlayerHp, u64::from(r.hp));
                self.peak(EnemyHp, u64::from(r.hp));
                self.peak(Enemies, 1);
                self.add(Attacks, r.strikes.len() as u64);
            }
            Rules::Assembly(r) => self.add(Parts, r.parts.len() as u64),
            Rules::Road(r) => {
                // 城市换乘看安全停车点，赛道过门只认有向检查点，桥下支路不可重复算门。
                if r.checkpoints.is_empty() {
                    self.add(
                        Checkpoints,
                        r.nodes.iter().filter(|n| n.safe_stop).count() as u64,
                    );
                } else {
                    self.add(Gates, r.checkpoints.len() as u64);
                    self.add(
                        Pickups,
                        r.nodes.iter().filter(|n| n.boost.is_some()).count() as u64,
                    );
                }
            }
            Rules::Story(_) => return Err("STORY_RULES"),
        }
        Ok(())
    }

    fn row(self, chapter: usize, difficulty: u8, units: usize) -> Row {
        Row {
            chapter,
            difficulty,
            units,
            metrics: self.values.into_iter().collect(),
        }
    }
}

pub(crate) fn analyze(spec: &Spec) -> Result<Vec<Row>, &'static str> {
    let program = super::flow::Program::read(spec)?;
    // 多关使用与 Program::compile 相同的展开器，在同一次展开中拿到运行规则和作者边界。
    let (rules, mut starts) = if program.len() == 1 {
        (program.compile()?, vec![0])
    } else {
        super::sequence::compile(spec.levels())?
    };
    // 复用试玩的启动校验，拒绝错误引用或不可兑现的奖励容量。不保存、修改或执行任何输入。
    rules.start()?;
    let Rules::Story(book) = &rules else {
        let mut budget = Budget::default();
        budget.scene(&rules)?;
        return Ok(vec![budget.row(1, spec.difficulty, 1)]);
    };

    starts.push(book.scenes.len());
    let mut rows = Vec::with_capacity(program.len());
    let mut pending = book.quest;
    let (mut kills, mut letters) = (0u16, 0u16);
    for (i, span) in starts.windows(2).enumerate() {
        let (first, end) = (span[0], span[1]);
        let mut budget = Budget::default();
        for scene in &book.scenes[first..end] {
            budget.scene(&scene.rules)?;
        }
        // 编译后的任务章号是从 1 开始的幕号。收集数量是门槛，奖励按完成步骤发放一次。
        for step in book.chain.iter().flatten() {
            if (first + 1..=end).contains(&usize::from(step.chapter)) {
                budget.add(Metric::Exp, u64::from(step.xp));
            }
        }
        // 跨关委托归入顺序主路首次具备足够容量的章节。分支可能延后或跳过奖励。
        kills += budget.kills;
        letters += budget.letters;
        if let Some(plan) = pending
            && plan.valid(kills, letters)
        {
            budget.add(Metric::Exp, u64::from(plan.xp));
            pending = None;
        }
        rows.push(budget.row(i + 1, spec.level(i).difficulty, end - first));
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::{Metric::*, *};
    use crate::gameplay::{
        View,
        chain::{Goal, Step},
    };

    fn level(genre: u8) -> Spec {
        Spec {
            title: format!("星桥{genre}"),
            genre,
            view: View::Isometric,
            seed: 7,
            difficulty: 2,
            length: 3,
            parameters: Default::default(),
            chapters: vec![],
        }
    }

    fn value(row: &Row, key: Metric) -> Option<u64> {
        row.metrics.iter().find(|(k, _)| *k == key).map(|&(_, n)| n)
    }

    #[test]
    fn every_genre_has_a_stable_compiled_budget_for_each_projection() {
        for genre in 1..=19 {
            let mut spec = level(genre);
            let expected = analyze(&spec).unwrap();
            assert_eq!(expected.len(), 1);
            let row = &expected[0];
            assert_eq!((row.chapter, row.difficulty), (1, 2));
            assert_eq!(row.units, if genre == 4 { 2 } else { 1 });
            assert!(row.metrics.iter().any(|&(_, n)| n > 0), "genre={genre}");
            assert!(row.metrics.windows(2).all(|pair| pair[0].0 < pair[1].0));
            for view in [View::Side, View::Spatial] {
                spec.view = view;
                assert_eq!(analyze(&spec).unwrap(), expected, "genre={genre}");
            }
        }
    }

    #[test]
    fn one_reward_per_step_after_the_author_chapter_expands_to_two_scenes() {
        let mut spec = level(4);
        let mut second = level(5);
        second.difficulty = 3;
        second.parameters.pickups = Some(2);
        second.parameters.checkpoint = Some(2);
        spec.chapters.push(second);
        spec.parameters.quest_chain = Some(vec![
            Step {
                chapter: 1,
                goal: Goal::Clear,
                count: 1,
                xp: 11,
            },
            Step {
                chapter: 2,
                goal: Goal::Collect,
                count: 2,
                xp: 37,
            },
            Step {
                chapter: 2,
                goal: Goal::Deliver,
                count: 2,
                xp: 41,
            },
        ]);
        let rows = analyze(&spec).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].units, rows[1].units), (2, 1));
        assert_eq!((rows[1].chapter, rows[1].difficulty), (2, 3));
        // 踩踏块下方有独立底座。后续决斗的招式和对手仍属于首关。
        assert_eq!(value(&rows[0], Blocks), Some(6));
        assert_eq!(value(&rows[0], Attacks), Some(2));
        assert_eq!(value(&rows[0], Enemies), Some(1));
        assert_eq!(value(&rows[0], Exp), Some(11));
        assert_eq!(value(&rows[1], Exp), Some(78));
        assert_eq!(value(&rows[1], Pickups), Some(2));
        assert_eq!(value(&rows[1], Checkpoints), Some(1));
        assert_eq!(value(&rows[1], Attacks), None);
    }

    #[test]
    fn cross_chapter_quest_excludes_racing_boosts_and_respawned_guards() {
        let mut spec = level(6);
        spec.parameters.arena_xp = Some(35);
        spec.parameters.win_score = Some(1);
        spec.parameters.quest_kills = Some(1);
        spec.parameters.quest_letters = Some(1);
        spec.parameters.quest_xp = Some(200);
        let mut mail = level(5);
        mail.parameters.pickups = Some(1);
        let mut melee = level(4);
        melee.parameters.guard_count = Some(2);
        melee.parameters.guard_xp = Some(23);
        spec.chapters = vec![level(19), mail, melee];
        let rows = analyze(&spec).unwrap();
        assert_eq!(value(&rows[0], Guards), Some(3));
        assert_eq!(value(&rows[1], Gates), Some(4));
        assert_eq!(value(&rows[1], Pickups), Some(1));
        assert_eq!(value(&rows[3], Checkpoints), Some(0));
        assert_eq!(
            rows.iter().map(|r| value(r, Exp)).collect::<Vec<_>>(),
            vec![Some(35), None, Some(200), Some(46)]
        );
        spec.parameters.win_score = Some(10);
        assert_eq!(value(&analyze(&spec).unwrap()[0], Exp), Some(105));
        spec.parameters.quest_kills = Some(6);
        assert!(analyze(&spec).is_err());
    }

    #[test]
    fn local_coop_and_ai_partners_use_different_slots() {
        let mut story = level(7);
        story.parameters.health = Some(65);
        story.parameters.enemy_health = Some(49);
        story.chapters.push(level(10));
        let rows = analyze(&story).unwrap();
        assert_eq!(value(&rows[0], PlayerHp), Some(65));
        assert_eq!(value(&rows[0], EnemyHp), Some(49));
        assert_eq!(value(&rows[0], Players), Some(1));
        assert_eq!(value(&rows[0], Allies), Some(1));
        assert_eq!(value(&rows[0], Checkpoints), Some(2));
        assert_eq!(value(&rows[1], Players), Some(2));
        assert_eq!(value(&rows[1], Allies), Some(0));
        assert_eq!(value(&rows[1], Checkpoints), Some(1));
    }

    #[test]
    fn encounters_do_not_multiply_the_roster_or_add_mutually_exclusive_times() {
        let mut spec = level(8);
        spec.parameters.team_health = Some(93);
        let mut order = level(1);
        order.parameters.batch_minutes = Some(17);
        spec.chapters = vec![level(16), order, level(3), level(13), level(14), level(2)];
        let rows = analyze(&spec).unwrap();
        assert_eq!(value(&rows[0], Rounds), Some(3));
        assert_eq!(value(&rows[0], Allies), Some(3));
        assert_eq!(value(&rows[0], Enemies), Some(2));
        assert_eq!(value(&rows[0], PlayerHp), Some(93));
        assert_eq!(value(&rows[0], EnemyHp), Some(12));
        assert_eq!(value(&rows[1], Minutes), None);
        assert_eq!(value(&rows[2], Minutes), Some(17));
        assert_eq!(value(&rows[3], Checkpoints), Some(2));
        assert_eq!(value(&rows[3], Gates), None);
        for row in &rows[4..6] {
            assert_eq!(value(row, Allies), Some(2));
            assert_eq!(value(row, Enemies), Some(2));
        }
        assert_eq!(value(&rows[6], Parts), Some(6));
    }
}
