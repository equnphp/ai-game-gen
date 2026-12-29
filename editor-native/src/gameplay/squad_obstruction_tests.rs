//! 通过真实 arena 固定步验证队友遮挡、射线和倒地复生，不直接写入帧状态。
use super::*;
use crate::gameplay::field_motion::Phase;

fn actor(
    id: u16,
    team: u8,
    role: Role,
    spawn: [i32; 2],
    speed: u16,
    sight: u16,
    power: u16,
) -> Actor {
    Actor {
        id,
        team,
        role,
        spawn,
        hp: 500,
        sight,
        hearing: 0,
        speed,
        power,
        cooldown: 20,
    }
}

fn rules(actors: Vec<Actor>) -> Rules {
    Rules {
        squad: Some(1),
        arena_xp: None,
        width: 8,
        open: vec![true; 64],
        actors,
        checkpoints: vec![],
        memory: 60,
        respawn: Some(8),
        score_limit: Some(5),
    }
}

fn idle(s: &mut State, r: &Rules) {
    s.apply(r, &Action { inputs: vec![] })
        .expect("固定步应有效");
}

#[test]
fn friendly_in_firing_line_requires_reposition_before_real_hit() {
    let mut r = rules(vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 3500], 0, 5500, 1),
        actor(10, 2, Role::Guard, [3000, 3500], 0, 1, 1),
        actor(11, 2, Role::Guard, [4500, 3500], 60, 5500, 5),
    ]);
    // 墙位于射手右侧；既不能为找到射线穿墙，也不能穿过固定的同伴。
    r.open[3 * 8 + 5] = false;
    let mut s = State::start(&r).unwrap();
    let initial = s.bodies[&11].position;
    let player = s.bodies[&1].position;
    let blocker = s.bodies[&10].position;
    let shooter = r.actors.iter().find(|a| a.id == 11).unwrap();
    assert!(s.visible(initial, player, shooter.sight));
    assert!(intersects(initial, player, blocker, f64::from(R)));
    assert_eq!(s.target(&r, shooter), None, "同伴挡住射线时不能直接开火");

    let mut moved = false;
    let mut hit = false;
    for _ in 0..240 {
        let before = s.bodies[&11].position;
        idle(&mut s, &r);
        let after = s.bodies[&11].position;
        assert_eq!(s.bodies[&10].position, blocker);
        assert_eq!(s.bodies[&1].position, player);
        assert!(s.space.clear(before, after, R), "移动轨迹不能穿越墙体");
        assert!(!overlaps(before, after, blocker), "移动轨迹不能穿越队友");
        assert!(!overlaps(before, after, player), "移动轨迹不能穿越玩家");
        moved |= distance(initial, after) > 1.;
        if s.hits
            .iter()
            .any(|&(attacker, victim, damage)| attacker == 11 && victim == 1 && damage > 0)
        {
            // 以实际命中帧的位置复核射线；不能靠隔墙或穿人产生伤害。
            assert!(s.space.clear(after, player, 50));
            assert!(!intersects(after, player, blocker, f64::from(R)));
            hit = true;
            break;
        }
    }
    assert!(moved, "射线受同伴遮挡时应实际寻找可射击位置");
    assert!(hit, "重新获得射线后应实际开火命中");
    assert!(s.bodies[&1].hp < 500);
}

#[test]
fn blocked_wall_never_becomes_a_shooting_path() {
    let mut r = rules(vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 3500], 0, 6500, 1),
        actor(11, 2, Role::Guard, [5500, 3500], 60, 6500, 5),
    ]);
    r.open[3 * 8 + 3] = false;
    let mut s = State::start(&r).unwrap();
    let a = s.bodies[&11].position;
    let b = s.bodies[&1].position;
    assert!(!s.space.clear(a, b, 50));
    // 玩家不发声、不移动；守卫没有目击依据，不能把墙后坐标当实时目标。
    for _ in 0..60 {
        idle(&mut s, &r);
        assert_eq!(s.bodies[&11].position, a);
        assert_eq!(s.bodies[&1].hp, 500);
        assert!(
            !s.hits
                .iter()
                .any(|&(attacker, victim, _)| attacker == 11 && victim == 1)
        );
    }
}

#[test]
fn down_age_advances_then_resets_on_respawn_without_extra_score() {
    let mut r = rules(vec![
        actor(1, 1, Role::Player { slot: 0 }, [1500, 3000], 0, 6500, 200),
        actor(10, 2, Role::Guard, [3000, 3000], 0, 1, 1),
    ]);
    r.actors[1].hp = 30;
    let mut s = State::start(&r).unwrap();
    s.apply(
        &r,
        &Action {
            inputs: vec![Input {
                slot: 0,
                actor: 1,
                stick: [0, 0],
                shoot: Some(10),
            }],
        },
    )
    .unwrap();
    assert_eq!(s.bodies[&10].hp, 0);
    assert_eq!(s.bodies[&10].motion.phase, Phase::Down);
    assert_eq!(s.bodies[&10].motion.down_age, 0, "击倒当步是倒地第零帧");
    assert_eq!(s.scores.get(&1), Some(&1));
    idle(&mut s, &r);
    assert_eq!(s.bodies[&10].hp, 0);
    assert_eq!(s.bodies[&10].motion.phase, Phase::Down);
    assert_eq!(
        s.bodies[&10].motion.down_age, 1,
        "死后下一固定步仍要推进动作"
    );
    for _ in 0..16 {
        if s.bodies[&10].hp > 0 {
            break;
        }
        idle(&mut s, &r);
        assert_eq!(s.scores.get(&1), Some(&1), "等待复生不能额外记分");
    }
    assert_eq!(s.bodies[&10].hp, 30, "应在有效复生点恢复");
    assert_eq!(s.bodies[&10].motion.down_age, 255, "复生应清除旧倒地年龄");
    assert_ne!(s.bodies[&10].motion.phase, Phase::Down);
    assert_eq!(s.scores.get(&1), Some(&1));
}
