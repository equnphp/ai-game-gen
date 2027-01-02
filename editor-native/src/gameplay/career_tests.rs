//! 职业指令从正式会话进入。只在开局前布置短场地，不直接改运行帧、计时器或奖励。
use super::{
    Action, Frame, Game, Pad, Request, Rules, Session, View, arena,
    arena_pad_tests::{arena as field, reopen},
    blueprint::Spec,
    bytes,
    career::{Command, Command::*, Order},
    digest, story,
};
use serde::Serialize;
use uuid::Uuid;

fn level(squad: u16) -> Spec {
    let mut spec = Spec {
        title: "山地护送".into(),
        genre: 11,
        view: View::Top,
        seed: 7,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    };
    spec.parameters.squad = Some(squad);
    spec.parameters.health = Some(500);
    spec.parameters.enemy_health = Some(1);
    spec.parameters.enemy_damage = Some(1);
    spec.parameters.cooldown = Some(3);
    spec
}

fn game(spec: Spec) -> Game {
    spec.game(Uuid::from_u128(11), Uuid::from_u128(12)).unwrap()
}

fn start(g: &Game) -> Session {
    g.clone().start(Uuid::from_u128(13)).unwrap()
}

fn denied(s: &mut Session, command: Command) {
    let before = (s.cursor(), s.save().unwrap(), bytes(s.frame()).unwrap());
    assert_eq!(s.manage(command), Err("CAREER_UNAVAILABLE"), "{command:?}");
    assert_eq!(
        (s.cursor(), s.save().unwrap(), bytes(s.frame()).unwrap()),
        before
    );
}

fn order(s: &Session, scene: u16, command: Command) -> Request {
    Request {
        expected: s.cursor(),
        action: Action::Career(Order { scene, command }),
    }
}

fn press(s: &mut Session) {
    assert!(
        s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
}

#[test]
fn first_order_is_atomic_and_late_requests_cannot_spend_twice() {
    for squad in [1, 2, 3] {
        let mut s = start(&game(level(squad)));
        assert!(s.roster().is_none());
        denied(&mut s, Learn(0));
    }
    let g = game(level(4));
    let mut s = start(&g);
    let initial = s.roster().unwrap();
    assert_eq!((initial.points(), initial.marks, initial.xp), (2, 45, 0));
    for invalid in [
        Learn(1),
        Learn(255),
        Specialize(0),
        Specialize(255),
        Cast,
        Buy(4),
        Buy(255),
        Sell(255),
        Equip(0),
        Remove(255),
    ] {
        denied(&mut s, invalid);
    }
    let before = s.save().unwrap();
    let wrong_scene = order(&s, 1, Learn(0));
    assert_eq!(s.advance(&wrong_scene), Err("CAREER_UNAVAILABLE"));
    let first = order(&s, 0, Buy(0));
    let Frame::Arena(preview) = s.preview(&first).unwrap() else {
        panic!()
    };
    assert_eq!(preview.career.unwrap().marks, 25);
    assert!(field(&s).career.is_none());
    assert_eq!(s.save().unwrap(), before);
    let receipt = s.advance(&first).unwrap();
    assert!(!receipt.duplicate);
    s.manage(Equip(0)).unwrap();
    let mut s = reopen(&g, &s);
    let stable = s.save().unwrap();
    let again = s.advance(&first).unwrap();
    assert!(again.duplicate);
    assert_eq!(again.committed, receipt.committed);
    let different = Request {
        expected: first.expected,
        action: Action::Career(Order {
            scene: 0,
            command: Sell(0),
        }),
    };
    assert_eq!(s.advance(&different), Err("GAMEPLAY_REPLAY_CONFLICT"));
    assert_eq!(s.save().unwrap(), stable);
    for invalid in [Buy(0), Buy(1), Equip(0), Sell(0), Remove(1)] {
        denied(&mut s, invalid);
    }
    s.manage(Buy(2)).unwrap();
    s.manage(Equip(2)).unwrap();
    assert_eq!(s.roster().unwrap().equipped, [Some(0), Some(2)]);
    s.manage(Remove(0)).unwrap();
    s.manage(Sell(0)).unwrap();
    denied(&mut s, Sell(0));
    let bag = reopen(&g, &s).roster().unwrap();
    assert_eq!((bag.marks, bag.equipped), (15, [None, Some(2)]));
    assert!(!bag.owns(0) && bag.owns(2));
    assert_eq!(field(&s).tick, 0, "交易不能推进物理帧");
}

#[test]
fn training_and_cooldown_follow_only_committed_combat_steps() {
    let g = game(level(4));
    let mut s = start(&g);
    for action in [Learn(0), Learn(1), Specialize(0), Buy(3), Equip(3), Cast] {
        s.manage(action).unwrap();
    }
    let roster = s.roster().unwrap();
    assert_eq!(
        (roster.points(), roster.cooldown, roster.active),
        (0, 240, 90)
    );
    for invalid in [
        Learn(0),
        Learn(2),
        Learn(3),
        Specialize(0),
        Specialize(1),
        Cast,
        Remove(3),
    ] {
        denied(&mut s, invalid);
    }
    for _ in 0..89 {
        assert!(s.control(Pad::default()).unwrap());
    }
    let mut s = reopen(&g, &s);
    assert_eq!(s.roster().unwrap().active, 1);
    denied(&mut s, Remove(3));
    assert!(s.control(Pad::default()).unwrap());
    s.manage(Remove(3)).unwrap();
    let after = s.roster().unwrap();
    assert_eq!((after.active, after.cooldown), (0, 150));
    for _ in 0..149 {
        assert!(s.control(Pad::default()).unwrap());
    }
    assert_eq!(s.roster().unwrap().cooldown, 1);
    denied(&mut s, Cast);
    assert!(s.control(Pad::default()).unwrap());
    s.manage(Cast).unwrap();
    let next = reopen(&g, &s).roster().unwrap();
    assert_eq!((next.cooldown, next.active), (300, 90));
    assert_eq!(field(&s).tick, 240);
}

// 用作者入口生成三幕，再在开局前把占点设到出生处。两名守卫只有队长能命中，
// 中间一幕没有职业，借此覆盖暂存、再绑定以及相同守卫编号在新幕重新发奖。
fn short_story(lethal: bool) -> Game {
    let mut book = level(4);
    book.chapters = vec![level(3), level(4)];
    let mut g = game(book);
    let Rules::Story(story) = &mut g.rules else {
        panic!()
    };
    for scene in &mut story.scenes {
        let Rules::Arena(r) = &mut scene.rules else {
            panic!()
        };
        for a in &mut r.actors {
            match a.role {
                arena::Role::Player { .. } => {
                    if lethal {
                        a.hp = 10;
                    }
                }
                arena::Role::Guard => {
                    a.spawn = [2550, if a.id == 10 { 3500 } else { 4200 }];
                    a.speed = 0;
                    a.sight = if lethal && a.id == 10 { 1100 } else { 1 };
                    a.power = 80;
                }
                arena::Role::Partner { .. } => {
                    a.speed = 0;
                    a.sight = 1;
                }
            }
        }
        r.checkpoints = vec![arena::Checkpoint {
            pads: vec![[1500, 3500]],
            radius: 500,
            hold: 3,
            require_clear: true,
        }];
    }
    g
}

fn finish_battle(s: &mut Session) {
    for _ in 0..12 {
        if field(s).complete {
            break;
        }
        press(s);
    }
    assert!(field(s).objectives_met);
    assert_eq!(field(s).scores.get(&1), Some(&2));
    assert!(s.roster().is_none());
    denied(s, Learn(3));
}

#[test]
fn first_kill_before_opening_skill_tree_survives_replay_and_late_training() {
    let g = short_story(false);
    let mut s = start(&g);
    press(&mut s);
    assert!(field(&s).career.is_none());
    assert_eq!(s.roster().unwrap().xp, 50);
    let mut s = reopen(&g, &s);
    for c in [Learn(0), Learn(1), Learn(2)] {
        s.manage(c).unwrap();
    }
    let roster = s.roster().unwrap();
    assert_eq!((roster.points(), roster.marks, roster.xp), (0, 60, 50));
    finish_battle(&mut s);
    assert_eq!(field(&s).career.as_ref().unwrap().xp, 100);
}

#[test]
fn earned_points_equipment_and_class_cross_non_party_chapters_once() {
    let g = short_story(false);
    let mut s = start(&g);
    for command in [Learn(0), Learn(1), Specialize(0), Buy(0), Equip(0), Cast] {
        s.manage(command).unwrap();
    }
    let nested = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Play {
            scene: 0,
            input: Box::new(order(&s, 0, Buy(2)).action),
        }),
    };
    let log = s.save().unwrap();
    assert_eq!(s.advance(&nested), Err("STORY_LOCKED"));
    assert_eq!(s.save().unwrap(), log);
    press(&mut s);
    // 真实命中包含训练 +3、武器 +5、鼓舞 +10 与背击倍率。
    assert_eq!(field(&s).hits, vec![(1, 10, 66)]);
    let first = s.roster().unwrap();
    assert_eq!((first.xp, first.points(), first.marks), (50, 1, 40));
    finish_battle(&mut s);
    let carried = field(&s).career.as_ref().unwrap().clone();
    assert!(carried.active > 0 && carried.cooldown > 0);
    assert_eq!((carried.xp, carried.marks), (100, 55));
    press(&mut s);
    let mut s = reopen(&g, &s);
    assert_eq!(s.scene_index(), 1);
    assert!(field(&s).career.is_none());
    denied(&mut s, Buy(1));
    finish_battle(&mut s);
    press(&mut s);
    let mut s = reopen(&g, &s);
    assert_eq!(s.scene_index(), 2);
    let restored = s.roster().unwrap();
    assert_eq!((restored.xp, restored.marks), (100, 55));
    assert_eq!((restored.cooldown, restored.active), (carried.cooldown, 0));
    assert!(restored.wearing(0));
    assert_eq!(restored.class, Some(0));
    let stale = order(&s, 0, Learn(3));
    assert_eq!(s.advance(&stale), Err("CAREER_UNAVAILABLE"));
    for command in [Learn(3), Learn(4), Specialize(1), Buy(1), Equip(1), Sell(0)] {
        s.manage(command).unwrap();
    }
    denied(&mut s, Cast);
    let switched = s.roster().unwrap();
    assert_eq!(
        (switched.class, switched.marks, switched.points()),
        (Some(1), 20, 0)
    );
    assert!(switched.wearing(1) && !switched.owns(0));
    press(&mut s);
    s.manage(Learn(5)).unwrap();
    for _ in 0..3 {
        press(&mut s);
    }
    s.manage(Learn(2)).unwrap();
    let mastered = reopen(&g, &s).roster().unwrap();
    assert_eq!(
        (mastered.learned, mastered.xp, mastered.points()),
        (0b11_1111, 200, 0)
    );
    finish_battle(&mut s);
    press(&mut s);
    assert_eq!(s.verdict(), Some("完成"));
    denied(&mut s, Buy(2));
    assert_eq!(reopen(&g, &s).verdict(), s.verdict());
}

#[test]
fn retry_after_simultaneous_defeat_retains_cooldown_without_farming_rewards() {
    let g = short_story(true);
    let mut s = start(&g);
    for command in [Learn(3), Learn(4), Specialize(1), Buy(3), Equip(3), Cast] {
        s.manage(command).unwrap();
    }
    press(&mut s);
    assert!(s.retry_scene());
    // 前卫先挡一半，护具、训练和守护共同减免剩余 40 点的 49%。
    assert!(field(&s).hits.contains(&(10, 1, 21)));
    assert_eq!((field(&s).bodies[&1].hp, field(&s).bodies[&10].hp), (0, 0));
    denied(&mut s, Learn(5));
    for remaining in [239, 238] {
        press(&mut s);
        let mut restored = reopen(&g, &s);
        let roster = restored.roster().unwrap();
        assert_eq!((roster.cooldown, roster.active), (remaining, 0));
        assert_eq!((roster.xp, roster.marks, roster.points()), (50, 15, 1));
        assert!(roster.wearing(3));
        assert_eq!(field(&restored).tick, 0);
        denied(&mut restored, Cast);
        press(&mut restored);
        assert!(restored.retry_scene());
        s = restored;
    }
}

#[test]
fn pre_career_party_save_keeps_its_bytes_until_an_explicit_choice() {
    // 用前一版的回放结构独立编码。没有职业命令时不能静默补一条“初始化”。
    #[derive(Serialize)]
    struct Previous {
        format: &'static str,
        binding: [u8; 32],
        run: Uuid,
        entries: Vec<super::Entry>,
        squad_ai: u8,
    }
    #[derive(Serialize)]
    struct Archive {
        replay: Previous,
        checksum: [u8; 32],
    }
    let g = game(level(4));
    let run = Uuid::from_u128(14);
    let replay = Previous {
        format: "gg-gameplay-replay/1",
        binding: digest(&g).unwrap(),
        run,
        entries: vec![super::Entry {
            count: 2,
            action: Action::Arena(arena::Action {
                inputs: vec![arena::Input {
                    slot: 0,
                    actor: 1,
                    stick: [0; 2],
                    shoot: None,
                }],
            }),
        }],
        squad_ai: 5,
    };
    let old = bytes(&Archive {
        checksum: digest(&replay).unwrap(),
        replay,
    })
    .unwrap();
    let mut s = g.clone().resume(run, &old).unwrap();
    assert_eq!(field(&s).tick, 2);
    // 旧输入没有手动开火，但同伴已替队伍击倒一名守卫。保留原日志，不能漏领或重复领。
    assert_eq!(field(&s).scores.get(&1), Some(&1));
    assert_eq!(s.roster().unwrap().points(), 3);
    assert!(field(&s).career.is_none());
    assert_eq!(s.save().unwrap(), old);
    let mut forged = serde_json::to_value(order(&s, 0, Learn(0))).unwrap();
    forged["action"]["Career"]["xp"] = serde_json::json!(900);
    assert_eq!(
        s.execute_json(&bytes(&forged).unwrap()),
        Err("GAMEPLAY_FORMAT")
    );
    assert_eq!(s.save().unwrap(), old);
    s.manage(Learn(0)).unwrap();
    let roster = reopen(&g, &s).roster().unwrap();
    assert_eq!(
        (roster.points(), roster.xp, roster.learned, roster.marks),
        (2, 50, 1, 60)
    );
}
