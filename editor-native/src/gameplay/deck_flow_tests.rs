//! 从作者配置和普通手柄输入进入战斗。动作、血量、守卫和复活位置全部由同一回放恢复。
use super::{
    Frame, Game, Pad, Rules, Session, blueprint, deck::Battle, platform, tap_jump::Flight,
};
use serde_json::json;
use uuid::Uuid;
fn open(genre: u8, view: &str, params: serde_json::Value) -> (Game, Session) {
    let raw = json!({"title":"巡风廊","genre":genre,"view":view,"difficulty":1,"length":2,"seed":21,"parameters":params});
    let game = blueprint::parse(&raw.to_string())
        .unwrap()
        .game(Uuid::from_u128(23), Uuid::from_u128(24))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(25)).unwrap();
    (game, s)
}
fn frame(s: &Session) -> &platform::State {
    let Frame::Platform(p) = s.active().1 else {
        panic!()
    };
    p
}
fn fight(s: &Session) -> &Battle {
    frame(s).battle.as_ref().unwrap()
}
fn rules(s: &Session) -> &platform::Rules {
    let Rules::Platform(r) = s.active().0 else {
        panic!()
    };
    r
}
fn play(s: &mut Session, pad: Pad) {
    assert!(s.control(pad).unwrap())
}
fn attack() -> Pad {
    Pad {
        press: Some(2),
        ..Pad::default()
    }
}
fn jump(s: &mut Session, id: usize) {
    let mut flight = Flight::begin(s, id);
    assert!(flight.is_some(), "无法前往 {id}，脚点 {:?}", frame(s).foot);
    while let Some(input) = Flight::next(&mut flight, s, false) {
        play(s, input)
    }
    assert_eq!(frame(s).support, Some(id));
}
fn restored(game: &Game, s: &Session) -> Session {
    let save = s.save().unwrap();
    let copy = game.clone().resume(s.cursor().run, &save).unwrap();
    assert_eq!(copy.save().unwrap(), save);
    assert_eq!(
        serde_json::to_vec(copy.frame()).unwrap(),
        serde_json::to_vec(s.frame()).unwrap()
    );
    copy
}

#[test]
fn moving_platform_hit_frames_score_once_and_resume_mid_swing() {
    for view in ["Side", "Isometric", "Spatial"] {
        let (game, mut s) = open(
            4,
            view,
            json!({"guardCount":1,"checkpoint":1,"damage":20,"enemyHealth":40,"windup":4,"activeTicks":10,"reach":1500}),
        );
        jump(&mut s, 1);
        jump(&mut s, 2);
        assert_ne!(rules(&s).blocks[2].travel, [0; 3]);
        assert_eq!(fight(&s).enemies[0].platform, 2);
        play(&mut s, attack());
        for _ in 1..4 {
            play(&mut s, Pad::default());
        }
        assert_eq!(fight(&s).enemies[0].guard.hp, 40);
        play(&mut s, Pad::default());
        assert_eq!(fight(&s).enemies[0].guard.hp, 20);
        let mut copy = restored(&game, &s);
        for _ in 0..9 {
            play(&mut s, Pad::default());
            play(&mut copy, Pad::default());
            assert_eq!(fight(&copy).enemies[0].guard.hp, 20);
        }
        assert_eq!(s.save().unwrap(), copy.save().unwrap());
        for _ in 0..46 {
            if fight(&copy).defeated() == 1 {
                break;
            }
            play(&mut copy, attack())
        }
        assert_eq!(fight(&copy).defeated(), 1);
        assert_ne!(copy.commands(), ["前进"]);
        jump(&mut copy, 3);
        assert_eq!(copy.commands(), ["前进"]);
        play(
            &mut copy,
            Pad {
                press: Some(0),
                ..Pad::default()
            },
        );
        assert_eq!(restored(&game, &copy).verdict(), Some("完成"));
    }
}

#[test]
fn reaching_exit_before_clear_allows_return_and_no_free_pass() {
    let (_, mut s) = open(4, "Side", json!({"guardCount":1}));
    for i in 1..=3 {
        jump(&mut s, i)
    }
    assert_eq!(fight(&s).defeated(), 0);
    assert_eq!(s.commands(), ["跳跃", "下落", "攻击"]);
    jump(&mut s, 2);
    assert_eq!(s.scene_index(), 0);
}

#[test]
fn lethal_hit_restores_flag_and_never_revives_defeated_guard() {
    let (game, mut s) = open(
        4,
        "Side",
        json!({"guardCount":2,"checkpoint":1,"health":10,"enemyDamage":10,"enemyHealth":1,"reach":1500}),
    );
    jump(&mut s, 1);
    for _ in 0..18 {
        play(&mut s, attack());
        if fight(&s).defeated() == 1 {
            break;
        }
    }
    assert_eq!(fight(&s).defeated(), 1);
    jump(&mut s, 2);
    for _ in 0..120 {
        play(&mut s, Pad::default());
        if frame(&s).failures != 0 {
            break;
        }
    }
    let mut s = restored(&game, &s);
    assert_eq!(frame(&s).failures, 1);
    assert_eq!(frame(&s).foot, frame(&s).checkpoint);
    assert_eq!(frame(&s).support, Some(1));
    let b = fight(&s);
    assert_eq!(
        (b.swing, b.stun, b.hp, b.shield, b.defeated()),
        (0, 0, 10, 48, 1)
    );
    for _ in 0..48 {
        play(&mut s, Pad::default())
    }
    assert_eq!(fight(&s).shield, 0);
    assert_eq!(fight(&s).defeated(), 1);
}

#[test]
fn nonlethal_blow_has_bounded_push_and_finite_protection() {
    let (game, mut s) = open(
        4,
        "Side",
        json!({"guardCount":1,"protection":90,"knockback":32,"enemyDamage":11}),
    );
    jump(&mut s, 1);
    jump(&mut s, 2);
    for _ in 0..100 {
        play(&mut s, Pad::default());
        if fight(&s).stun != 0 {
            break;
        }
    }
    assert_eq!((fight(&s).hp, fight(&s).shield), (89, 90));
    let mut s = restored(&game, &s);
    let x = frame(&s).foot[0];
    for _ in 0..14 {
        play(&mut s, attack())
    }
    assert_ne!(x, frame(&s).foot[0]);
    assert_eq!((fight(&s).stun, fight(&s).swing), (0, 0));
    for _ in 14..90 {
        play(&mut s, Pad::default())
    }
    assert_eq!((fight(&s).shield, fight(&s).hp), (0, 89));
    assert_eq!(frame(&s).failures, 0);
}

#[test]
fn riding_two_periods_and_resuming_never_detaches_the_player() {
    for view in ["Side", "Isometric"] {
        let (game, mut s) = open(5, view, json!({}));
        jump(&mut s, 1);
        jump(&mut s, 2);
        let relative = |s: &Session| {
            let p = frame(s);
            assert_eq!(p.support, Some(2));
            assert_eq!(p.failures, 0);
            let o = rules(s).blocks[2].origin(p.tick);
            std::array::from_fn::<_, 3, _>(|i| p.foot[i] - o[i])
        };
        let start = relative(&s);
        for _ in 0..140 {
            play(&mut s, Pad::default());
            assert_eq!(relative(&s), start);
        }
        let mut copy = restored(&game, &s);
        for _ in 0..140 {
            play(&mut s, Pad::default());
            play(&mut copy, Pad::default());
            assert_eq!(relative(&copy), start);
            assert_eq!(frame(&s).foot, frame(&copy).foot);
        }
        assert_eq!(copy.save().unwrap(), s.save().unwrap());
        let bytes = String::from_utf8(copy.save().unwrap()).unwrap();
        assert!(!bytes.contains("strike") && !bytes.contains("combat"));
    }
}

#[test]
fn a_three_hit_chain_uses_contact_and_survives_mid_chain_resume() {
    for view in ["Side", "Isometric", "Spatial"] {
        let (game, mut s) = open(
            4,
            view,
            json!({"guardCount":1,"damage":20,"enemyHealth":80,"combo":3,"reach":1500,"windup":4,"activeTicks":3,"knockback":20}),
        );
        jump(&mut s, 1);
        // 在空台上长按不能凭空从第二段开始。
        for _ in 0..48 {
            play(&mut s, attack());
            assert_eq!(fight(&s).stage(), 1);
        }
        for _ in 0..25 {
            play(&mut s, Pad::default());
        }
        jump(&mut s, 2);
        let mut hits = vec![];
        let mut hp = 80;
        for _ in 0..65 {
            play(&mut s, attack());
            let b = fight(&s);
            let now = b.enemies[0].guard.hp;
            if now != hp {
                hits.push((b.stage(), hp - now));
                hp = now;
                if hits.len() == 2 {
                    s = restored(&game, &s);
                }
                if now == 0 {
                    break;
                }
            }
        }
        assert_eq!(hits, [(1, 20), (2, 25), (3, 35)], "{view}");
        assert_eq!(fight(&restored(&game, &s)).defeated(), 1);
    }
}

#[test]
fn a_tap_without_another_input_stops_after_one_strike() {
    let (_, mut s) = open(
        4,
        "Side",
        json!({"guardCount":1,"damage":20,"enemyHealth":80,"combo":3,"reach":1500,"windup":3}),
    );
    jump(&mut s, 1);
    jump(&mut s, 2);
    play(&mut s, attack());
    for _ in 0..24 {
        play(&mut s, Pad::default())
    }
    assert_eq!(fight(&s).enemies[0].guard.hp, 60);
    assert_eq!(fight(&s).swing, 0);
}

#[test]
fn guard_reads_visible_windup_and_counter_is_avoidable() {
    let (game, mut s) = open(
        4,
        "Side",
        json!({"guardCount":1,"guardTactic":2,"damage":30,"enemyHealth":100,"reach":1500,"windup":8,"activeTicks":4}),
    );
    jump(&mut s, 1);
    jump(&mut s, 2);
    for tick in 1..=8 {
        play(&mut s, attack());
        assert_eq!(fight(&s).enemies[0].guard.hp, 100);
        if tick <= 4 {
            assert!(!fight(&s).enemies[0].braced());
        }
    }
    assert!(fight(&s).enemies[0].braced());
    s = restored(&game, &s);
    play(&mut s, attack());
    assert_eq!(fight(&s).enemies[0].guard.hp, 90);
    assert_eq!(fight(&s).enemies[0].clash(), 5);
    let mut dodge = restored(&game, &s);
    for _ in 0..10 {
        play(&mut s, Pad::default());
        play(
            &mut dodge,
            Pad {
                press: Some(0),
                ..Pad::default()
            },
        );
    }
    assert_eq!(fight(&dodge).hp, 100);
    assert!(fight(&s).hp < 100);
    assert_eq!(fight(&s).stage(), 1);
}
