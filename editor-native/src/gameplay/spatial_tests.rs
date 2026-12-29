use super::tests::{rejected, reopen, run, start};
use super::*;
use platform::{Block, Kind};
use sports::{Ball, Field, Player};
fn block(x: i32, y: i32, end: i32, kind: Kind) -> Block {
    Block {
        min: [x, y - 40, 0],
        max: [end, y, 3000],
        kind,
        travel: [0; 3],
        half: 0,
    }
}
fn track() -> platform::Rules {
    platform::Rules {
        spawn: [500, 0, 500],
        radius: 100,
        height: 500,
        kill_y: -2500,
        pickups: 0,
        pendulums: 0,
        respawn_index: 0,
        combat: None,
        depth: false,
        jump: 300,
        speed: 250,
        gravity: 50,
        grace: 2,
        buffer: 2,
        blocks: vec![block(0, 0, 2000, Kind::Solid)],
    }
}
fn input(x: i16, z: i16, jump: bool) -> Action {
    Action::Platform(platform::Action {
        stick: [x, z],
        jump,
        drop: false,
        strike: false,
    })
}
fn walk(s: &mut Session, x: i16, jump: bool) {
    run(s, input(x, 0, jump))
}
fn actor(s: &Session) -> &platform::State {
    let Frame::Platform(p) = s.frame() else {
        panic!()
    };
    p
}
#[test]
fn variable_jump_and_coyote_windows_use_real_support() {
    let mut short = start(Rules::Platform(track()));
    let mut long = start(Rules::Platform(track()));
    for i in 0..5 {
        walk(&mut short, 0, i == 0);
        walk(&mut long, 0, true)
    }
    assert!(actor(&long).foot[1] > actor(&short).foot[1]);
    let mut edge = start(Rules::Platform(track()));
    for _ in 0..7 {
        walk(&mut edge, 1000, false)
    }
    assert_eq!(actor(&edge).support, None);
    assert!(actor(&edge).grace > 0);
    let mut late = reopen(&edge);
    walk(&mut edge, 1000, true);
    assert!(actor(&edge).vertical > 0);
    for _ in 0..3 {
        walk(&mut late, 0, false)
    }
    walk(&mut late, 0, true);
    assert!(actor(&late).vertical < 0);
}
#[test]
fn thin_wall_ceiling_and_dropping_through_a_one_way() {
    let mut r = track();
    r.blocks.push(Block {
        min: [680, 0, 0],
        max: [690, 1900, 1000],
        ..block(0, 0, 100, Kind::Solid)
    });
    r.blocks.push(block(0, 640, 650, Kind::Solid));
    let mut s = start(Rules::Platform(r));
    walk(&mut s, 1000, true);
    assert_eq!(actor(&s).foot, [580, 100, 500]);
    assert!(actor(&s).support.is_none());
    assert_eq!(actor(&s).vertical, 0);
    let mut r = track();
    r.blocks.push(block(0, 500, 1200, Kind::OneWay));
    let mut s = start(Rules::Platform(r));
    for _ in 0..10 {
        walk(&mut s, 0, true)
    }
    assert_eq!(actor(&s).support, Some(1));
    run(
        &mut s,
        Action::Platform(platform::Action {
            stick: [0, 0],
            jump: false,
            drop: true,
            strike: false,
        }),
    );
    assert!(actor(&s).foot[1] < 500);
    for _ in 0..5 {
        walk(&mut s, 0, false)
    }
    assert_eq!(actor(&s).support, Some(0));
}
#[test]
fn jump_buffer_fires_on_landing_and_is_not_repeated_while_held() {
    let mut s = start(Rules::Platform(track()));
    for _ in 0..8 {
        walk(&mut s, 0, true)
    }
    walk(&mut s, 0, false);
    walk(&mut s, 0, true);
    walk(&mut s, 0, true);
    assert_eq!(actor(&s).foot[1], 0);
    assert_eq!(actor(&s).vertical, 300);
    for _ in 0..14 {
        walk(&mut s, 0, true)
    }
    assert_eq!(actor(&s).support, Some(0));
}
#[test]
fn unlock_persists_across_fall_and_only_allows_one_air_jump() {
    let mut r = track();
    r.blocks.push(block(1500, 500, 2900, Kind::DoubleJump));
    let mut s = start(Rules::Platform(r));
    for _ in 0..9 {
        walk(&mut s, 1000, true)
    }
    assert!(actor(&s).double);
    for _ in 0..20 {
        walk(&mut s, 1000, false);
        if actor(&s).failures > 0 {
            break;
        }
    }
    assert_eq!(actor(&s).failures, 1);
    let mut s = reopen(&s);
    assert!(actor(&s).double);
    walk(&mut s, 0, true);
    walk(&mut s, 0, false);
    walk(&mut s, 0, true);
    assert!(actor(&s).air_used);
    walk(&mut s, 0, false);
    walk(&mut s, 0, true);
    assert!(actor(&s).vertical < 100);
}
#[test]
fn depth_control_moving_support_and_directional_stomp() {
    let mut r = track();
    r.depth = true;
    r.blocks.push(Block {
        travel: [0, 0, 600],
        half: 12,
        ..block(0, 500, 1800, Kind::OneWay)
    });
    let mut s = start(Rules::Platform(r));
    for _ in 0..9 {
        walk(&mut s, 0, true)
    }
    let z = actor(&s).foot[2];
    walk(&mut s, 0, false);
    assert_eq!(actor(&s).foot[2], z + 50);
    let mut s = reopen(&s);
    run(&mut s, input(0, 1000, false));
    assert_eq!(actor(&s).foot[2], z + 350);
    let mut s = start(Rules::Platform(track()));
    rejected(&mut s, input(0, 1000, false), "PLATFORM_INPUT");
    let mut r = track();
    r.blocks.push(block(1500, 500, 3000, Kind::Stomp));
    let mut s = start(Rules::Platform(r));
    for _ in 0..9 {
        walk(&mut s, 1000, true)
    }
    assert!(actor(&s).stomped.contains(&1));
    assert!(actor(&s).vertical > 0)
}
fn court() -> sports::Rules {
    sports::Rules {
        length: 10000,
        width: 6000,
        radius: 100,
        gravity: 100,
        ticks: 120,
        starter: 1,
        field: Field::Basket {
            inset: 1000,
            height: 2000,
            hoop: 300,
            arc: 4000,
            shot_clock: 5,
        },
        players: vec![
            Player {
                id: 1,
                team: 0,
                at: [3000, 3000],
            },
            Player {
                id: 2,
                team: 1,
                at: [9000, 3000],
            },
        ],
    }
}
fn kick(v: [i16; 3]) -> Action {
    Action::Sports(sports::Action::Tick {
        moves: vec![],
        contest: vec![],
        release: Some((1, v)),
    })
}
fn idle(ids: &[u16]) -> Action {
    Action::Sports(sports::Action::Tick {
        moves: vec![],
        contest: ids.to_vec(),
        release: None,
    })
}
fn score(s: &Session) -> &sports::State {
    let Frame::Sports(v) = s.frame() else {
        panic!()
    };
    v
}
fn pitch() -> sports::Rules {
    let mut r = court();
    r.field = Field::Soccer {
        half_goal: 1500,
        height: 2200,
    };
    r.players[0].at = [9700, 3000];
    r
}
#[test]
fn downward_buzzer_shot_scores_from_release_zone_only() {
    // y(n)=1500+300n-50n(n-1)，第 5 步向下到达 2000，按交点计分。
    let mut r = court();
    r.ticks = 1;
    let mut s = start(Rules::Sports(r));
    run(&mut s, kick([1200, 300, 0]));
    for _ in 0..4 {
        run(&mut s, idle(&[]))
    }
    assert_eq!(score(&s).score, [3, 0]);
    assert!(matches!(score(&s).ball, Ball::End));
    rejected(&mut s, idle(&[]), "MATCH_POSSESSION");
}
#[test]
fn upward_crossing_does_not_score_and_clock_turnover_checks_owner() {
    let mut r = court();
    r.players[0].at = [9000, 3000];
    let mut s = start(Rules::Sports(r));
    run(&mut s, kick([0, 600, 0]));
    assert_eq!(score(&s).score, [0, 0]);
    let mut s = start(Rules::Sports(court()));
    for _ in 0..5 {
        run(&mut s, idle(&[]))
    }
    assert!(matches!(
        score(&s).ball,
        Ball::Dead {
            reason: "shot_clock",
            team: 1
        }
    ));
    rejected(
        &mut s,
        Action::Sports(sports::Action::Restart { player: 1 }),
        "MATCH_POSSESSION",
    );
    run(
        &mut s,
        Action::Sports(sports::Action::Restart { player: 2 }),
    );
    assert_eq!(score(&s).clock, 5)
}
#[test]
fn full_ball_crossing_and_post_clearance() {
    let mut s = start(Rules::Sports(pitch()));
    run(&mut s, kick([200, 0, 0]));
    run(&mut s, idle(&[]));
    assert_eq!(score(&s).score, [0, 0]);
    let mut s = reopen(&s);
    run(&mut s, idle(&[]));
    assert_eq!(score(&s).score, [1, 0]);
    let mut r = pitch();
    r.players[0].at[1] = 4450;
    let mut struck = start(Rules::Sports(r.clone()));
    run(&mut struck, kick([500, 0, 0]));
    assert!(matches!(score(&struck).ball,Ball::Flight{velocity,..} if velocity[0]<0.));
    // 门柱中心 4500，球半径 100，柱半径 60，越过接触边界 1 mm 才是门球。
    r.players[0].at[1] = 4661;
    let mut s = start(Rules::Sports(r));
    run(&mut s, kick([500, 0, 0]));
    assert!(matches!(
        score(&s).ball,
        Ball::Dead {
            reason: "goal_kick",
            ..
        }
    ))
}
#[test]
fn pass_time_offside_and_single_winner_of_tied_contest() {
    let mut r = pitch();
    r.players[0].at = [5000, 3000];
    r.players[1].at = [5900, 3000];
    r.players.push(Player {
        id: 3,
        team: 0,
        at: [6100, 3000],
    });
    let mut s = start(Rules::Sports(r));
    run(&mut s, kick([500, 0, 0]));
    let mut other = reopen(&s);
    run(&mut s, idle(&[3]));
    assert!(matches!(
        score(&s).ball,
        Ball::Dead {
            reason: "offside",
            ..
        }
    ));
    run(&mut other, idle(&[3, 2]));
    assert!(matches!(score(&other).ball, Ball::Held(2)));
}
