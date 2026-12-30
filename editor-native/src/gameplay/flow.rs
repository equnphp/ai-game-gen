//! 游戏作者关工作流。对话、试玩和版本簿共用 Spec 这个无损的存储形式。
//! 控制边归属于作出选择的关，不能把内部展开幕号写回作者关号。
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
#[derive(Clone, Copy, Debug)]
pub(crate) enum Edit {
    Difficulty(u8),
    Length(u8),
    Pace(u16),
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
