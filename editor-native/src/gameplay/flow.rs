//! 游戏作者关工作流。对话、试玩和版本簿共用 Spec 这个无损的存储形式。
//! 控制边归属于作出选择的关，不能把内部展开幕号写回作者关号。
#[path = "chapter_structure.rs"]
pub(crate) mod structure;
use super::{Rules, blueprint::Spec, chain::Step, encounter::Encounter, guide::Guide};
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLAY_FLOW_INVALID";
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Node {
    pub level: Spec,
    pub guide: Option<Guide>,
    pub steps: Vec<Step>,
    pub exit: Option<Encounter>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Program {
    nodes: Vec<Node>,
}
// 本机表单只持有可编辑的角色资料，不能带入 ID、人口、别人的班次或试玩记忆。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Member {
    pub speaker: String,
    pub job: String,
    pub faction: String,
    pub rival: String,
    pub greeting: String,
    pub topics: Vec<super::guide::Topic>,
}
impl Member {
    fn into_guide(self, chapter: u16, pace: u16) -> Guide {
        Guide {
            chapter,
            speaker: self.speaker,
            greeting: self.greeting,
            topics: self.topics,
            life: Some(super::resident::Life {
                faction: self.faction,
                rival: self.rival,
                job: self.job,
                pace,
                residents: 1,
            }),
            shifts: Vec::new(),
        }
    }
}
impl Node {
    // 位置 0 为主向导，已有居民只改资料，不覆盖步速、地区人口或原班次。
    fn revise_member(&mut self, pos: usize, data: Member) -> Result<()> {
        let main = self.guide.as_mut().ok_or(BAD)?;
        let row = if pos == 0 {
            main
        } else {
            main.shifts.get_mut(pos - 1).ok_or(BAD)?
        };
        let (pace, residents) = row.life.as_ref().map_or((20, 1), |l| (l.pace, l.residents));
        let mut next = data.into_guide(row.chapter, pace);
        next.life.as_mut().ok_or(BAD)?.residents = residents;
        next.shifts = std::mem::take(&mut row.shifts);
        *row = next;
        Ok(())
    }
    fn append_members(&mut self, chapter: usize, residents: Vec<Member>) -> Result<()> {
        let size = self.guide.as_ref().map_or(0, |g| 1 + g.shifts.len());
        if residents.is_empty() || residents.len() > super::guide::MAX_SHIFTS - size {
            return Err(BAD);
        }
        let chapter = u16::try_from(chapter).map_err(|_| BAD)?;
        let mut iter = residents.into_iter();
        if self.guide.is_none() {
            self.guide = Some(iter.next().ok_or(BAD)?.into_guide(chapter, 20));
        }
        let main = self.guide.as_mut().ok_or(BAD)?;
        let life = main.life.as_mut().ok_or(BAD)?;
        let pace = life.pace;
        main.shifts
            .extend(iter.map(|r| r.into_guide(chapter, pace)));
        life.residents = life.residents.max(1 + main.shifts.len() as u16);
        main.rebind(chapter);
        Ok(())
    }
}
#[derive(Clone, Debug)]
pub(crate) enum Edit {
    Difficulty(u8),
    Length(u8),
    Pace(u16),
    ShiftPace(usize, u16),
    AppendMembers(Vec<Member>),
    ReviseMember(usize, Box<Member>),
    DropShift(usize),
    Reward(u16),
    StepReward(usize, u16),
    Route(u16),
    Swap,
    Density(u16),
}
impl Program {
    pub(crate) fn read(spec: &Spec) -> Result<Self> {
        spec.validate()?;
        let mut root = spec.clone();
        let chapters = std::mem::take(&mut root.chapters);
        let guides = root.parameters.guides.take();
        let encounters = root.parameters.encounters.take();
        let chain = root.parameters.quest_chain.take();
        let mut nodes = std::iter::once(root)
            .chain(chapters)
            .map(|level| Node {
                level,
                guide: None,
                steps: vec![],
                exit: None,
            })
            .collect::<Vec<_>>();
        for row in guides.into_iter().flatten() {
            let i = usize::from(row.chapter) - 1;
            nodes[i].guide = Some(row);
        }
        for step in chain.into_iter().flatten() {
            nodes[usize::from(step.chapter) - 1].steps.push(step);
        }
        for row in encounters.into_iter().flatten() {
            let i = usize::from(row.chapter) - 1;
            nodes[i].exit = Some(row);
        }
        let program = Self { nodes };
        // 任何被归组后丢失、重排或隐式修订的配置都不得进入试玩。
        if &program.spec() != spec {
            return Err(BAD);
        }
        Ok(program)
    }
    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }
    pub(crate) fn node(&self, chapter: usize) -> Option<&Node> {
        self.nodes.get(chapter.checked_sub(1)?)
    }
    pub(crate) fn cast(&self) -> impl Iterator<Item = &Guide> {
        self.nodes
            .iter()
            .filter_map(|n| n.guide.as_ref())
            .flat_map(|g| g.members())
    }
    pub(crate) fn spec(&self) -> Spec {
        let mut root = self.nodes[0].level.clone();
        root.chapters
            .extend(self.nodes.iter().skip(1).map(|n| n.level.clone()));
        for n in &self.nodes {
            if let Some(g) = &n.guide {
                root.parameters
                    .guides
                    .get_or_insert_with(Vec::new)
                    .push(g.clone());
            }
            if let Some(e) = &n.exit {
                root.parameters
                    .encounters
                    .get_or_insert_with(Vec::new)
                    .push(e.clone());
            }
            if !n.steps.is_empty() {
                root.parameters
                    .quest_chain
                    .get_or_insert_with(Vec::new)
                    .extend(&n.steps);
            }
        }
        root
    }
    pub(crate) fn goals(&self, chapter: usize) -> Result<Vec<super::story::Exit>> {
        let n = self.node(chapter).ok_or(BAD)?;
        let mut exits = vec![];
        match n.level.single_rules()? {
            Rules::Story(story) => {
                for s in story.scenes {
                    exits.extend(s.exits);
                }
            }
            r => exits.push(super::story::Exit {
                goal: super::sequence::leaf(&r)?,
                to: None,
                requires: None,
                grant: None,
            }),
        }
        Ok(exits)
    }
    pub(super) fn compile(&self) -> Result<Rules> {
        self.spec().lower_rules()
    }
    pub(crate) fn edit(&mut self, chapter: usize, edit: Edit) -> Result<()> {
        let mut draft = self.clone();
        let node = draft
            .nodes
            .get_mut(chapter.checked_sub(1).ok_or(BAD)?)
            .ok_or(BAD)?;
        match edit {
            Edit::Difficulty(v) => node.level.difficulty = v,
            Edit::Length(v) => node.level.length = v,
            Edit::Density(v) => {
                node.guide
                    .as_mut()
                    .and_then(|g| g.life.as_mut())
                    .ok_or(BAD)?
                    .residents = v
            }
            Edit::AppendMembers(rows) => node.append_members(chapter, rows)?,
            Edit::ReviseMember(pos, row) => node.revise_member(pos, *row)?,
            Edit::DropShift(index) => {
                let main = node.guide.as_mut().ok_or(BAD)?;
                if index >= main.shifts.len() {
                    return Err(BAD);
                }
                // 仅新版本按次序紧排，原进度一直绑定旧版本；移除姓名不缩减区域总人口。
                main.shifts.remove(index);
                main.rebind(main.chapter);
            }
            Edit::ShiftPace(index, v) => {
                node.guide
                    .as_mut()
                    .and_then(|g| g.shifts.get_mut(index))
                    .and_then(|g| g.life.as_mut())
                    .ok_or(BAD)?
                    .pace = v;
            }
            Edit::Pace(v) => {
                node.guide
                    .as_mut()
                    .and_then(|g| g.life.as_mut())
                    .ok_or(BAD)?
                    .pace = v
            }
            Edit::Reward(v) => node.steps.first_mut().ok_or(BAD)?.xp = v,
            Edit::StepReward(k, v) => node.steps.get_mut(k).ok_or(BAD)?.xp = v,
            Edit::Route(to) => {
                node.exit
                    .as_mut()
                    .and_then(|e| e.choices.get_mut(1))
                    .ok_or(BAD)?
                    .to = to
            }
            // 保留必有的顺序边和备用边，互换玩家选择对应的路径。
            Edit::Swap => {
                let [a, b] = node.exit.as_mut().ok_or(BAD)?.choices.as_mut_slice() else {
                    return Err(BAD);
                };
                std::mem::swap(&mut a.label, &mut b.label);
            }
        }
        if draft == *self {
            return Err(BAD);
        }
        // 必经任务、容量和实际规则一起核对。失败后保留上一份完整草稿。
        draft.compile()?.start()?;
        *self = draft;
        Ok(())
    }
}
