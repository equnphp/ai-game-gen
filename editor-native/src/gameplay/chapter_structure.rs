//! 作者关的结构事务。以本次冻结版本里的原关号作身份，组织完新顺序后一次性重定位。
//! 没有运行帧或存档输入，副本不会继承通关、委托领取或居民关系。
use super::{BAD, Node, Program, Result, Spec};
use crate::gameplay::hud::{Field, UiProgram, conditions::Op};

const REF: &str = "PLAY_CHAPTER_REFERENCED";
const LIMIT: &str = "PLAY_CHAPTER_LIMIT";

pub(crate) enum Change {
    Insert {
        at: usize,
        level: Box<Spec>,
    },
    Copy {
        source: usize,
        at: usize,
        name: String,
    },
    Move {
        source: usize,
        to: usize,
    },
    Delete {
        source: usize,
    },
    Numbers {
        source: usize,
        values: Box<crate::gameplay::parameters::Parameters>,
    },
    Tune {
        source: usize,
        difficulty: Option<u8>,
        length: Option<u8>,
        seed: Option<u16>,
    },
}

fn position(index: usize, limit: usize) -> Result<usize> {
    if !(1..=limit).contains(&index) {
        return Err(BAD);
    }
    Ok(index - 1)
}

struct Order {
    // None 是新建的关，没有旧身份；旧关号一律从 1 开始。
    rows: Vec<(Option<usize>, Node)>,
    old_len: usize,
}
impl Order {
    fn from_program(p: &Program) -> Self {
        Self {
            rows: p
                .nodes
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, n)| (Some(i + 1), n))
                .collect(),
            old_len: p.len(),
        }
    }
    fn insert(&mut self, at: usize, level: Spec) -> Result<()> {
        if self.old_len >= 32 {
            return Err(LIMIT);
        }
        let i = position(at, self.old_len + 1)?;
        let p = &level.parameters;
        if !level.chapters.is_empty()
            || p.has_quest()
            || p.guides.is_some()
            || p.encounters.is_some()
            || p.quest_chain.is_some()
            || self.rows.iter().any(|(_, n)| n.level.title == level.title)
        {
            return Err(BAD);
        }
        level.validate()?;
        self.rows.insert(
            i,
            (
                None,
                Node {
                    level,
                    guide: None,
                    steps: vec![],
                    exit: None,
                },
            ),
        );
        Ok(())
    }
    fn apply(&mut self, edit: Change) -> Result<()> {
        match edit {
            Change::Insert { at, level } => self.insert(at, *level)?,
            Change::Copy { source, at, name } => {
                // 只复制独立场景、玩法和局部参数。居民、任务和出口是有身份的跨关关系。
                let mut level = self.rows[position(source, self.old_len)?].1.level.clone();
                level.title = name;
                self.insert(at, level)?;
            }
            Change::Move { source, to } => {
                let i = position(source, self.old_len)?;
                let j = position(to, self.old_len)?;
                let row = self.rows.remove(i);
                self.rows.insert(j, row);
            }
            Change::Delete { source } => {
                let i = position(source, self.old_len)?;
                let n = &self.rows[i].1;
                if self.old_len == 1 || n.guide.is_some() || !n.steps.is_empty() || n.exit.is_some()
                {
                    return Err(REF);
                }
                self.rows.remove(i);
            }
            Change::Numbers { source, values } => {
                let level = &mut self.rows[position(source, self.old_len)?].1.level;
                // 不单独验证补丁，已有的近战配置等也参与最终参数有效性判断。
                level.parameters.overlay_numbers(&values);
            }
            Change::Tune {
                source,
                difficulty,
                length,
                seed,
            } => {
                let level = &mut self.rows[position(source, self.old_len)?].1.level;
                if let Some(d) = difficulty {
                    level.difficulty = d;
                }
                if let Some(l) = length {
                    level.length = l;
                }
                if let Some(v) = seed {
                    level.seed = v;
                }
            }
        }
        Ok(())
    }
    fn locate(&self, old: usize) -> Result<usize> {
        self.rows
            .iter()
            .position(|(key, _)| *key == Some(old))
            .map(|x| x + 1)
            .ok_or(REF)
    }
    fn remap_ui(&self, ui: &mut UiProgram) -> Result<()> {
        for rule in &mut ui.rules {
            if rule.field != Field::Chapter {
                continue;
            }
            let old = rule.value as usize;
            let new = self.locate(old)?;
            // 区间不能悄悄改变旧关的成员资格。新关依作者原有的区间规则参与。
            let belongs = |i: usize, k: usize| match rule.op {
                Op::Ge => i >= k,
                Op::Le => i <= k,
                Op::Eq => i == k,
            };
            for (pos, (key, _)) in self.rows.iter().enumerate() {
                if key.is_some_and(|i| belongs(i, old) != belongs(pos + 1, new)) {
                    return Err(REF);
                }
            }
            rule.value = new as u32;
        }
        Ok(())
    }
    fn materialize(&self) -> Result<Program> {
        let mut nodes = Vec::with_capacity(self.rows.len());
        let mut last_step = 0;
        for (i, (old, n)) in self.rows.iter().enumerate() {
            let chapter = (i + 1) as u16;
            let mut row = n.clone();
            if let Some(g) = &mut row.guide {
                g.rebind(chapter)
            }
            if !row.steps.is_empty() {
                let key = old.ok_or(REF)?;
                if key <= last_step {
                    return Err(REF);
                }
                last_step = key;
                for step in &mut row.steps {
                    step.chapter = chapter;
                }
            }
            if let Some(exit) = &mut row.exit {
                exit.chapter = chapter;
                // 按原目标重绑；首选项仍须直达下一关，结局不能变中途出口。
                for choice in &mut exit.choices {
                    if choice.to != 0 {
                        choice.to = self.locate(choice.to as usize)? as u16;
                    }
                }
            }
            nodes.push(row);
        }
        Ok(Program { nodes })
    }
}

impl Program {
    pub(crate) fn restructure(
        &self,
        change: Change,
        ui: Option<&UiProgram>,
    ) -> Result<(Spec, Option<UiProgram>)> {
        let before = self.spec();
        if let Some(u) = ui {
            u.check(&before)?;
        }
        let mut order = Order::from_program(self);
        // 整部作品的委托仅寄存在根节点。更换或复制首关前先剥离，最后再挂到新根。
        let p = &mut order.rows[0].1.level.parameters;
        let quest = (
            p.quest_kills.take(),
            p.quest_letters.take(),
            p.quest_xp.take(),
        );
        order.apply(change)?;
        let mut next = order.materialize()?;
        let p = &mut next.nodes[0].level.parameters;
        (p.quest_kills, p.quest_letters, p.quest_xp) = quest;
        let spec = next.spec();
        if spec == before {
            return Err(BAD);
        }
        // 复核实际展开后的场景数、必经路线、奖励容量与启动状态，任何失败都不改原图。
        next.compile()?.start()?;
        let mut interface = ui.cloned();
        if let Some(u) = &mut interface {
            order.remap_ui(u)?;
            u.check(&spec)?;
        }
        Ok((spec, interface))
    }
}
