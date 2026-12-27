//! 技能树只负责静态依赖、等级和点数；技能效果由运行时另行绑定。
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::{Uuid, Variant};

const INVALID: &str = "RPG_SKILL_TREE_INVALID";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillNode {
    pub skill: Uuid,
    pub requires: Vec<Uuid>,
    pub min_level: u16,
    pub cost: u16,
}

// 固定身份使用排序后的 UUID 和前置依赖清单。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillTree {
    nodes: BTreeMap<Uuid, SkillNode>,
    initial_points: u16,
    per_level: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LearnError {
    Unknown,
    AlreadyLearned,
    LevelRequired,
    Prerequisite,
    NotEnoughPoints,
    InvalidState,
}

fn valid_id(id: Uuid) -> bool {
    id.get_version_num() == 4 && id.get_variant() == Variant::RFC4122
}

// 颜色集只用于构造时检测有向环，图至多 32 个节点。
fn acyclic(
    id: Uuid,
    nodes: &BTreeMap<Uuid, SkillNode>,
    visiting: &mut BTreeSet<Uuid>,
    done: &mut BTreeSet<Uuid>,
) -> bool {
    if done.contains(&id) {
        return true;
    }
    if !visiting.insert(id) {
        return false;
    }
    for &parent in &nodes[&id].requires {
        if !acyclic(parent, nodes, visiting, done) {
            return false;
        }
    }
    visiting.remove(&id);
    done.insert(id);
    true
}

impl SkillTree {
    pub fn new(
        nodes: Vec<SkillNode>,
        initial_points: u16,
        per_level: u16,
    ) -> Result<Self, &'static str> {
        if !(1..=32).contains(&nodes.len()) {
            return Err(INVALID);
        }
        let mut table = BTreeMap::new();
        for mut node in nodes {
            if node.requires.len() >= 32
                || !valid_id(node.skill)
                || !(1..=100).contains(&node.min_level)
                || !(1..=10_000).contains(&node.cost)
            {
                return Err(INVALID);
            }
            // 前置是集合：排序固定身份，同时拒绝自环和重复边。
            node.requires.sort_unstable();
            if node
                .requires
                .iter()
                .any(|id| !valid_id(*id) || *id == node.skill)
                || node.requires.windows(2).any(|pair| pair[0] == pair[1])
                || table.insert(node.skill, node).is_some()
            {
                return Err(INVALID);
            }
        }
        if table
            .values()
            .any(|node| node.requires.iter().any(|id| !table.contains_key(id)))
        {
            return Err(INVALID);
        }
        let mut visiting = BTreeSet::new();
        let mut done = BTreeSet::new();
        for &id in table.keys() {
            if !acyclic(id, &table, &mut visiting, &mut done) {
                return Err(INVALID);
            }
        }
        Ok(Self {
            nodes: table,
            initial_points,
            per_level,
        })
    }

    pub fn nodes(&self) -> &BTreeMap<Uuid, SkillNode> {
        &self.nodes
    }

    /// 恢复集合需同时满足等级、全部前置和总点数，不能只核对节点存在。
    pub fn points(&self, level: u16, learned: &BTreeSet<Uuid>) -> Result<u32, &'static str> {
        if !(1..=100).contains(&level) {
            return Err(INVALID);
        }
        let total =
            u32::from(self.initial_points) + u32::from(level - 1) * u32::from(self.per_level);
        let mut spent = 0u32;
        for id in learned {
            let node = self.nodes.get(id).ok_or(INVALID)?;
            if node.min_level > level
                || node.requires.iter().any(|parent| !learned.contains(parent))
            {
                return Err(INVALID);
            }
            spent = spent.checked_add(u32::from(node.cost)).ok_or(INVALID)?;
        }
        total.checked_sub(spent).ok_or(INVALID)
    }

    /// 所有失败都先于写入；成功返回学习后的余额。
    pub fn learn(
        &self,
        level: u16,
        learned: &mut BTreeSet<Uuid>,
        skill: Uuid,
    ) -> Result<u32, LearnError> {
        let balance = self
            .points(level, learned)
            .map_err(|_| LearnError::InvalidState)?;
        let node = self.nodes.get(&skill).ok_or(LearnError::Unknown)?;
        if learned.contains(&skill) {
            return Err(LearnError::AlreadyLearned);
        }
        if level < node.min_level {
            return Err(LearnError::LevelRequired);
        }
        if node.requires.iter().any(|id| !learned.contains(id)) {
            return Err(LearnError::Prerequisite);
        }
        let remaining = balance
            .checked_sub(u32::from(node.cost))
            .ok_or(LearnError::NotEnoughPoints)?;
        learned.insert(skill);
        Ok(remaining)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> Uuid {
        Uuid::from_u128(0x8816a3dd_9d95_44dd_9314_221a3b778c00 + u128::from(n))
    }
    fn node(n: u8, requires: &[u8], min_level: u16, cost: u16) -> SkillNode {
        SkillNode {
            skill: id(n),
            requires: requires.iter().copied().map(id).collect(),
            min_level,
            cost,
        }
    }
    fn tree() -> SkillTree {
        SkillTree::new(
            vec![node(3, &[2], 3, 3), node(1, &[], 1, 1), node(2, &[1], 2, 2)],
            2,
            2,
        )
        .unwrap()
    }

    #[test]
    fn new_rejects_invalid_graph_and_boundaries() {
        assert!(SkillTree::new(vec![], 0, 0).is_err());
        assert!(SkillTree::new((0..33).map(|n| node(n, &[], 1, 1)).collect(), 0, 0).is_err());
        assert!(
            SkillTree::new(
                (0..32).map(|n| node(n, &[], 1, 1)).collect(),
                u16::MAX,
                u16::MAX
            )
            .is_ok()
        );
        assert!(SkillTree::new(vec![node(1, &[], 1, 1), node(1, &[], 1, 1)], 0, 0).is_err());
        assert!(SkillTree::new(vec![node(1, &[2], 1, 1)], 0, 0).is_err());
        assert!(SkillTree::new(vec![node(1, &[1], 1, 1)], 0, 0).is_err());
        assert!(SkillTree::new(vec![node(1, &[2, 2], 1, 1), node(2, &[], 1, 1)], 0, 0).is_err());
        assert!(
            SkillTree::new(
                vec![
                    node(1, &[2], 1, 1),
                    node(2, &[3], 1, 1),
                    node(3, &[1], 1, 1)
                ],
                0,
                0
            )
            .is_err()
        );
        for (level, cost) in [(0, 1), (101, 1), (1, 0), (1, 10_001)] {
            assert!(SkillTree::new(vec![node(1, &[], level, cost)], 0, 0).is_err());
        }
        let mut bad = node(1, &[], 1, 1);
        bad.skill = Uuid::nil();
        assert!(SkillTree::new(vec![bad], 0, 0).is_err());
        assert!(SkillTree::new(vec![node(1, &[], 100, 10_000)], 0, 0).is_ok());
    }

    #[test]
    fn learning_order_points_and_failures_are_atomic() {
        let t = tree();
        let mut learned = BTreeSet::new();
        assert_eq!(t.points(1, &learned), Ok(2));
        assert_eq!(
            t.learn(1, &mut learned, id(3)),
            Err(LearnError::LevelRequired)
        );
        assert_eq!(
            t.learn(2, &mut learned, id(2)),
            Err(LearnError::Prerequisite)
        );
        assert_eq!(t.learn(1, &mut learned, id(9)), Err(LearnError::Unknown));
        assert!(learned.is_empty());
        assert_eq!(t.learn(1, &mut learned, id(1)), Ok(1));
        assert_eq!(
            t.learn(1, &mut learned, id(1)),
            Err(LearnError::AlreadyLearned)
        );
        assert_eq!(t.learn(2, &mut learned, id(2)), Ok(1));
        let before = learned.clone();
        assert_eq!(t.learn(3, &mut learned, id(3)), Ok(0));
        assert_eq!(t.points(3, &learned), Ok(0));
        assert_eq!(t.points(2, &learned), Err(INVALID));
        assert_ne!(learned, before);
        let t = SkillTree::new(vec![node(1, &[], 1, 3)], 2, 0).unwrap();
        let mut learned = BTreeSet::new();
        assert_eq!(
            t.learn(1, &mut learned, id(1)),
            Err(LearnError::NotEnoughPoints)
        );
        assert!(learned.is_empty());
    }

    #[test]
    fn forged_restored_sets_and_wrong_level_are_rejected() {
        let t = tree();
        for (level, initial) in [
            (0, vec![]),
            (101, vec![]),
            (3, vec![id(9)]),
            (3, vec![id(2)]),
            (2, vec![id(1), id(2), id(3)]),
        ] {
            let mut learned: BTreeSet<_> = initial.into_iter().collect();
            let before = learned.clone();
            assert!(t.points(level, &learned).is_err());
            assert_eq!(
                t.learn(level, &mut learned, id(1)),
                Err(LearnError::InvalidState)
            );
            assert_eq!(learned, before);
        }
        let t = SkillTree::new(vec![node(1, &[], 1, 2), node(2, &[], 1, 2)], 3, 0).unwrap();
        assert!(t.points(1, &[id(1), id(2)].into_iter().collect()).is_err());
        let max = SkillTree::new(vec![node(1, &[], 1, 1)], u16::MAX, u16::MAX).unwrap();
        assert_eq!(
            max.points(100, &BTreeSet::new()),
            Ok(u32::from(u16::MAX) * 100)
        );
    }

    #[test]
    fn serialization_is_stable_and_uses_uuid_strings() {
        let a = SkillTree::new(
            vec![
                node(3, &[2, 1], 3, 1),
                node(2, &[], 1, 1),
                node(1, &[], 1, 1),
            ],
            2,
            3,
        )
        .unwrap();
        let b = SkillTree::new(
            vec![
                node(1, &[], 1, 1),
                node(3, &[1, 2], 3, 1),
                node(2, &[], 1, 1),
            ],
            2,
            3,
        )
        .unwrap();
        let encoded = serde_json::to_vec(&a).unwrap();
        assert_eq!(encoded, serde_json::to_vec(&b).unwrap());
        let json: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(json["nodes"][id(3).to_string()]["skill"], id(3).to_string());
        assert_eq!(
            json["nodes"][id(3).to_string()]["requires"],
            serde_json::json!([id(1).to_string(), id(2).to_string()])
        );
        assert_eq!(json["initialPoints"], 2);
        assert_eq!(json["perLevel"], 3);
    }
}
