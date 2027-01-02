//! 进度分母只能来自当前作品或当前关卡的规则，不把状态文案里的数字当作上限。
use super::{Frame, Rules, Session, blueprint::Spec, hud::Field};
pub(crate) fn supports(field: Field) -> bool {
    matches!(
        field,
        Field::Chapter | Field::Pickups | Field::Stamina | Field::Health | Field::Gates
    )
}
pub(crate) fn read(field: Field, s: &Session, spec: &Spec, stage: usize) -> Option<(u64, u64)> {
    let level = spec.levels().nth(stage)?;
    let (r, f) = s.active();
    let (now, max) = match (field, r, f) {
        (Field::Chapter, ..) => ((stage + 1) as u64, (1 + spec.chapters.len()) as u64),
        (Field::Pickups, Rules::Platform(rule), Frame::Platform(current))
            if matches!(level.genre, 4 | 5 | 15) =>
        {
            (current.collected.len() as u64, u64::from(rule.pickups))
        }
        (Field::Gates, Rules::Road(track), Frame::Road(road)) if level.genre == 19 => {
            (road.next_gate as u64, track.checkpoints.len() as u64)
        }
        (Field::Stamina, Rules::Assembly(rule), Frame::Assembly(current)) if level.genre == 2 => {
            (u64::from(current.stamina), u64::from(rule.stamina))
        }
        // 只合计当前关卡玩家槽位，分母来自该玩家的实际出生配置。队友 NPC 和敌人不进入玩家血条。
        (Field::Health, Rules::Arena(rule), Frame::Arena(current))
            if matches!(level.genre, 6 | 7 | 9 | 10 | 11) =>
        {
            let mut sum = (0, 0);
            for a in &rule.actors {
                if matches!(a.role, super::arena::Role::Player { .. }) {
                    let hp = current.bodies.get(&a.id)?.hp;
                    if hp > a.hp {
                        return None;
                    }
                    sum.0 += u64::from(hp);
                    sum.1 += u64::from(a.hp);
                }
            }
            sum
        }
        _ => return None,
    };
    (max > 0 && now <= max).then_some((now, max))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::View;
    use uuid::Uuid;
    #[test]
    fn reads_committed_frames_without_snapshot_changes() {
        for genre in 1..=19 {
            let spec = Spec {
                title: "山径".into(),
                genre,
                view: View::Spatial,
                difficulty: 1,
                length: 2,
                seed: 7,
                parameters: Default::default(),
                chapters: vec![],
            };
            let s = spec
                .game(Uuid::new_v4(), Uuid::new_v4())
                .unwrap()
                .start(Uuid::new_v4())
                .unwrap();
            let before = s.save().unwrap();
            assert_eq!(read(Field::Chapter, &s, &spec, 0), Some((1, 1)));
            for field in Field::ALL {
                assert_eq!(read(field, &s, &spec, 1), None);
                if !supports(field) || !field.accepts(&spec) {
                    assert_eq!(read(field, &s, &spec, 0), None);
                }
            }
            if let (Rules::Platform(r), _) = s.active() {
                assert_eq!(
                    read(Field::Pickups, &s, &spec, 0),
                    (r.pickups > 0).then_some((0, r.pickups as u64))
                );
            }
            if let (Rules::Arena(r), _) = s.active() {
                let hp: u64 = r
                    .actors
                    .iter()
                    .filter(|a| matches!(a.role, super::super::arena::Role::Player { .. }))
                    .map(|a| u64::from(a.hp))
                    .sum();
                assert!(hp > 0);
                assert_eq!(read(Field::Health, &s, &spec, 0), Some((hp, hp)));
            }
            if let (Rules::Assembly(r), _) = s.active() {
                assert_eq!(
                    read(Field::Stamina, &s, &spec, 0),
                    Some((r.stamina as u64, r.stamina as u64))
                );
            }
            assert_eq!(s.save().unwrap(), before);
        }
    }
}
