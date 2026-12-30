//! 将作者关卡展开为单个可回放的 Story。关号、运行幕号和局部事实号分开处理。
use super::{
    Rules, activities,
    blueprint::Spec,
    story::{self, Exit, Goal, Scene},
};
use std::collections::BTreeMap;
const BAD: &str = "PLAY_SPEC_INVALID";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn leaf(r: &Rules) -> Result<Goal> {
    Ok(match r {
        Rules::Campaign(_) => Goal::CampaignStage(activities::COMPLETE),
        Rules::Tactics(_) => Goal::TacticsWin(0),
        Rules::Arena(a) if a.score_limit.is_some() => Goal::ArenaWin(1),
        Rules::Arena(_) => Goal::ArenaClear,
        Rules::Assembly(a) => Goal::StandingOn(a.parts.iter().map(|p| p.id).max().ok_or(BAD)?),
        Rules::Road(r) if r.checkpoints.is_empty() => Goal::FootArrived(3),
        Rules::Road(_) => Goal::Laps(1),
        Rules::Sports(_) => Goal::MatchWin(0),
        Rules::Duel(_) => Goal::DuelWin(0),
        // 平台的终点和能力由原作者规则决定，不能猜测最后一个方块。
        _ => return Err(BAD),
    })
}

pub(super) fn compile<'a>(levels: impl Iterator<Item = &'a Spec>) -> Result<(Rules, Vec<usize>)> {
    let mut scenes = Vec::new();
    let mut starts = Vec::new();
    let mut last_fact = 0u16;
    // 整份作品共享同一运行日志。仅凭必须打满的赛时和出口就超额的组合不可开局。
    let mut minimum_steps = 0u64;
    let mut levels = levels.peekable();
    let mut guides = levels.peek().and_then(|s| s.parameters.guides.clone());
    let mut encounters = levels.peek().and_then(|s| s.parameters.encounters.clone());
    let mut chain = levels.peek().and_then(|s| s.parameters.quest_chain.clone());
    let quest = levels.peek().and_then(|spec| spec.parameters.quest());
    while let Some(spec) = levels.next() {
        let mut segment = match spec.single_rules()? {
            Rules::Story(s) => s.scenes,
            rules => {
                let goal = leaf(&rules)?;
                vec![Scene {
                    view: spec.effective_view(),
                    rules,
                    exits: vec![Exit {
                        goal,
                        to: None,
                        requires: None,
                        grant: None,
                    }],
                }]
            }
        };
        for scene in &segment {
            minimum_steps += 1;
            if let Rules::Sports(r) = &scene.rules {
                minimum_steps += u64::from(r.ticks)
            }
        }
        if minimum_steps > u64::from(super::MAX_STEPS) {
            return Err("GAMEPLAY_LIMIT");
        }
        let first = scenes.len();
        let end = first
            .checked_add(segment.len())
            .filter(|&n| n > first && n <= 32)
            .ok_or(BAD)?;
        starts.push(first);
        let mut ids = BTreeMap::new();
        for edge in segment.iter().flat_map(|s| &s.exits) {
            if let Some(id) = edge.grant {
                ids.insert(id, 0);
            }
        }
        for slot in ids.values_mut() {
            last_fact = last_fact.checked_add(1).ok_or(BAD)?;
            *slot = last_fact;
        }
        let mut terminal = false;
        for (local, scene) in segment.iter_mut().enumerate() {
            for edge in &mut scene.exits {
                // 不允许后来关卡恰好同号的事实补全当前关缺失的前置条件。
                for key in [&mut edge.grant, &mut edge.requires].into_iter().flatten() {
                    *key = *ids.get(key).ok_or(BAD)?;
                }
                edge.to = match edge.to {
                    Some(id) if usize::from(id) != local && first + usize::from(id) < end => {
                        Some(first as u16 + id)
                    }
                    Some(_) => return Err(BAD),
                    None => {
                        terminal = true;
                        levels.peek().is_some().then_some(end as u16)
                    }
                };
            }
        }
        if !terminal {
            return Err(BAD);
        }
        scenes.extend(segment);
    }
    if starts.len() < 2
        && quest.is_none()
        && chain.is_none()
        && encounters.is_none()
        && guides.is_none()
        && !matches!(scenes.as_slice(),[Scene{rules:Rules::Arena(a),..}] if a.arena_xp.is_some())
    {
        return Err(BAD);
    }
    // 一关可能展开为多幕。动作目标在首幕，交信与通关只能由末幕的有效出口触发。
    if let Some(steps) = &mut chain {
        use super::chain::Goal;
        for step in steps {
            let i = usize::from(step.chapter.checked_sub(1).ok_or(BAD)?);
            let start = *starts.get(i).ok_or(BAD)?;
            let end = starts.get(i + 1).copied().unwrap_or(scenes.len());
            step.chapter = if matches!(step.goal, Goal::Clear | Goal::Deliver) {
                end as u16
            } else {
                (start + 1) as u16
            };
        }
    }
    // 同一作者关可以展开成平台和决斗两幕，向导只在该关首幕出现。
    for row in guides.iter_mut().flatten() {
        let i = usize::from(row.chapter.checked_sub(1).ok_or(BAD)?);
        row.chapter = (*starts.get(i).ok_or(BAD)? + 1) as u16;
    }
    // 出口对话属于作者关最后一幕。目的地必须从目标关第一幕进入，不能跳过前置战斗。
    if let Some(rows) = &mut encounters {
        for row in rows {
            let end = starts
                .get(usize::from(row.chapter))
                .copied()
                .unwrap_or(scenes.len());
            let scene = scenes.get_mut(end.checked_sub(1).ok_or(BAD)?).ok_or(BAD)?;
            let [original] = scene.exits.as_slice() else {
                return Err(BAD);
            };
            let original = original.clone();
            row.chapter = end as u16;
            for (i, choice) in row.choices.iter_mut().enumerate() {
                let to = if choice.to == 0 {
                    None
                } else {
                    let target = *starts.get(usize::from(choice.to - 1)).ok_or(BAD)?;
                    choice.to = (target + 1) as u16;
                    Some(target as u16)
                };
                if i == 0 {
                    if original.to != to {
                        return Err(BAD);
                    }
                } else {
                    scene.exits.push(Exit {
                        to,
                        ..original.clone()
                    });
                }
            }
        }
    }
    Ok((
        Rules::Story(story::Rules {
            scenes,
            quest,
            chain,
            encounters,
            guides,
        }),
        starts,
    ))
}
