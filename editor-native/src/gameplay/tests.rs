//! 直接走和宿主相同的配置、指令、试算与回放入口，测试不依赖模型和网络。
use super::*;
#[test]
fn score_limit_is_not_a_victory_for_the_losing_team_or_a_tie() {
    for inputs in [
        vec![stick(2, Some(1))],
        vec![stick(1, Some(2)), stick(2, Some(1))],
    ] {
        let mut rules = chapters();
        let mut last = rules.scenes.pop().unwrap();
        last.exits[0].to = None;
        last.exits[0].requires = None;
        let mut s = start(Rules::Story(story::Rules {
            chain: None,
            encounters: None,
            guides: None,
            quest: None,
            scenes: vec![last],
        }));
        run(&mut s, play(0, tick(inputs)));
        let mut s = reopen(&s);
        rejected(&mut s, leave(0, 0), "STORY_LOCKED");
        run(&mut s, Action::Story(story::Action::Retry { scene: 0 }));
        run(&mut s, play(0, tick(vec![stick(1, Some(2))])));
        run(&mut s, leave(0, 0));
        assert!(matches!(s.frame(),Frame::Story(v) if v.complete));
    }
}

fn chapters() -> story::Rules {
    use story::{Exit, Goal, Scene};
    let mut b = board();
    b.units[0].cell = 2;
    let mut a = arena_rules();
    a.score_limit = Some(1);
    story::Rules {
        chain: None,
        encounters: None,
        guides: None,
        quest: None,
        scenes: vec![
            Scene {
                view: View::Top,
                rules: Rules::Campaign(campaign_rules()),
                exits: vec![
                    Exit {
                        goal: Goal::CampaignStage(2),
                        requires: None,
                        grant: Some(1),
                        to: Some(1),
                    },
                    Exit {
                        goal: Goal::CampaignStage(2),
                        requires: Some(3),
                        grant: None,
                        to: None,
                    },
                ],
            },
            Scene {
                view: View::Isometric,
                rules: Rules::Tactics(b),
                exits: vec![Exit {
                    goal: Goal::TacticsWin(0),
                    requires: Some(1),
                    grant: Some(2),
                    to: Some(2),
                }],
            },
            Scene {
                view: View::Spatial,
                rules: Rules::Arena(a),
                exits: vec![Exit {
                    goal: Goal::ArenaWin(1),
                    requires: Some(2),
                    grant: Some(3),
                    to: Some(0),
                }],
            },
        ],
    }
}
fn play(scene: u16, cmd: Action) -> Action {
    Action::Story(story::Action::Play {
        scene,
        input: Box::new(cmd),
    })
}
fn leave(scene: u16, index: u16) -> Action {
    Action::Story(story::Action::Exit { scene, index })
}
#[test]
fn chapter_change_drives_views_and_reenters_original_schedule_without_rebilling() {
    let mut s = start(Rules::Story(chapters()));
    rejected(&mut s, leave(0, 0), "STORY_LOCKED");
    run(&mut s, play(0, reserve(1)));
    run(&mut s, play(0, Action::Campaign(Job::Visit { index: 0 })));
    assert_eq!(s.view(), View::Top);
    let first = bytes(s.active().1).unwrap();
    rejected(&mut s, leave(0, 1), "STORY_LOCKED");
    run(&mut s, leave(0, 0));
    assert_eq!(s.view(), View::Isometric);
    assert_eq!(s.poses()[0].world, [2500., 0., 500.]);
    assert!(s.route(1, 6).is_ok());
    let mut s = reopen(&s);
    rejected(&mut s, play(0, reserve(2)), "STORY_LOCKED");
    run(
        &mut s,
        play(1, Action::Tactics(Cmd::Strike { unit: 1, target: 2 })),
    );
    run(&mut s, leave(1, 0));
    assert_eq!(s.view(), View::Spatial);
    assert!(s.route(1, 6).is_err());
    assert_eq!(s.poses()[0].projected, s.poses()[0].world);
    run(&mut s, play(2, tick(vec![stick(1, Some(2))])));
    let mut s = reopen(&s);
    run(&mut s, leave(2, 0));
    assert_eq!(s.view(), View::Top);
    assert_eq!(first, bytes(s.active().1).unwrap());
    run(&mut s, leave(0, 1));
    let mut s = reopen(&s);
    let Frame::Story(t) = s.frame() else { panic!() };
    assert!(t.complete);
    assert_eq!(t.transitions, 4);
    assert_eq!(t.facts.len(), 3);
    rejected(&mut s, leave(0, 1), "STORY_COMPLETE");
}
#[test]
fn chapters_deny_recursion_wrong_goals_and_unobtainable_exit_keys() {
    for i in 0..4 {
        let mut r = chapters();
        match i {
            0 => r.scenes[0].rules = Rules::Story(chapters()),
            1 => r.scenes[1].exits[0].goal = story::Goal::Laps(1),
            2 => r.scenes[0].exits[1].requires = Some(44),
            _ => r.scenes[0].exits[0].to = Some(44),
        }
        assert!(matches!(
            game(Rules::Story(r)).start(id(3)),
            Err("STORY_RULES")
        ));
    }
}
#[test]
fn chapter_retry_resets_only_the_current_game_and_never_replays_a_previous_exit() {
    let mut s = start(Rules::Story(chapters()));
    run(&mut s, play(0, Action::Campaign(Job::Visit { index: 0 })));
    let route = req(&s, leave(0, 0));
    s.advance(&route).unwrap();
    let p = bytes(s.active().1).unwrap();
    run(&mut s, play(1, Action::Tactics(Cmd::End { unit: 1 })));
    run(&mut s, Action::Story(story::Action::Retry { scene: 1 }));
    assert_eq!(bytes(s.active().1).unwrap(), p);
    let mut s = reopen(&s);
    assert!(s.advance(&route).unwrap().duplicate);
    let Frame::Story(t) = s.frame() else { panic!() };
    assert_eq!(t.transitions, 1);
    assert_eq!(t.facts.len(), 1)
}
#[test]
fn vehicle_fighting_and_physics_share_the_same_motion_replay_and_view_contract() {
    let (a, b) = road::sample();
    let (c, d) = duel::sample();
    let (e, f) = assembly::sample();
    for (r, action) in [
        (Rules::Road(a), Action::Road(b)),
        (Rules::Duel(c), Action::Duel(d)),
        (Rules::Assembly(e), Action::Assembly(f)),
    ] {
        let mut s = start(r);
        let before = bytes(s.frame()).unwrap();
        let result = s.preview(&req(&s, action.clone())).unwrap();
        assert_eq!(bytes(s.frame()).unwrap(), before);
        run(&mut s, action);
        assert_eq!(bytes(&result).unwrap(), bytes(s.frame()).unwrap());
        assert_ne!(before, bytes(&result).unwrap());
        let t = reopen(&s);
        for view in [View::Side, View::Top, View::Isometric, View::Spatial] {
            let poses = t.poses_for(view);
            assert!(!poses.is_empty());
            assert_eq!(poses, s.poses_for(view));
            for p in poses {
                assert_eq!(view.project(p.world), p.projected)
            }
        }
    }
}

#[test]
fn reserve_battle_loot_before_locking_the_social_branch() {
    let mut r = campaign_rules();
    r.capacity = 2;
    let mut s = start(Rules::Campaign(r));
    run(&mut s, Action::Campaign(Job::Visit { index: 0 }));
    rejected(
        &mut s,
        Action::Campaign(Job::Deploy {
            index: 0,
            party: vec![1],
        }),
        "INVENTORY_CAPACITY",
    );
    assert!(save_state(&s).encounter.is_none());
}
#[test]
fn deployment_rechecks_range_and_prevents_diagonal_shooting_through_corner() {
    let mut b = board();
    b.units[1].cell = 5;
    b.costs[1] = 0;
    let mut s = start(Rules::Tactics(b));
    rejected(
        &mut s,
        Action::Tactics(Cmd::Strike { unit: 1, target: 2 }),
        "BATTLE_BLOCKED",
    );
}
#[test]
fn partner_navigates_to_leader_and_front_actor_stops_a_shot() {
    let mut r = arena_rules();
    r.actors.push(Actor {
        id: 3,
        spawn: [1800, 500],
        role: Role::Partner { leader: 1 },
        ..r.actors[0].clone()
    });
    r.actors[2].sight = 1000;
    let mut s = start(Rules::Arena(r));
    run(&mut s, tick(vec![stick(1, Some(2))]));
    let a = arena_state(&s);
    assert_eq!(a.bodies[&3].mode, arena::Mode::Follow);
    assert!(a.bodies[&3].position[0] < 1800.);
    assert!(a.hits.is_empty());
    assert_eq!(s.poses().len(), 3);
}
#[test]
fn noncanonical_or_oversized_replay_runs_cannot_create_phantom_steps() {
    let mut s = start(Rules::Arena(arena_rules()));
    run(&mut s, tick(vec![]));
    let mut save: Save = serde_json::from_slice(&s.save().unwrap()).unwrap();
    for count in [0, MAX_STEPS + 1] {
        save.replay.entries[0].count = count;
        save.checksum = digest(&save.replay).unwrap();
        assert!(matches!(
            s.game
                .as_ref()
                .clone()
                .resume(s.cursor().run, &bytes(&save).unwrap()),
            Err(LIMIT)
        ));
    }
}
use crate::motion::{Shape, Space};
use arena::{Actor, Input, Role};
use campaign::{Action as Job, Stack};
use std::collections::BTreeMap;
use tactics::{Action as Cmd, Unit};

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}
fn game(rules: Rules) -> Game {
    Game {
        project: id(1),
        snapshot: id(2),
        view: View::Isometric,
        rules,
    }
}
pub(super) fn start(rules: Rules) -> Session {
    game(rules).start(id(3)).unwrap()
}
fn req(s: &Session, a: Action) -> Request {
    Request {
        expected: s.cursor(),
        action: a,
    }
}
pub(super) fn run(s: &mut Session, a: Action) {
    let r = req(s, a);
    assert!(!s.execute_json(&bytes(&r).unwrap()).unwrap().duplicate)
}
pub(super) fn rejected(s: &mut Session, a: Action, reason: &str) {
    let before = s.save().unwrap();
    let frame = bytes(s.frame()).unwrap();
    assert_eq!(s.advance(&req(s, a)).unwrap_err(), reason);
    assert_eq!(s.save().unwrap(), before);
    assert_eq!(bytes(s.frame()).unwrap(), frame);
}
pub(super) fn reopen(s: &Session) -> Session {
    let game = Game::decode(&bytes(s.game.as_ref()).unwrap()).unwrap();
    let t = game.resume(s.cursor().run, &s.save().unwrap()).unwrap();
    assert_eq!(s.cursor(), t.cursor());
    assert_eq!(bytes(s.frame()).unwrap(), bytes(t.frame()).unwrap());
    t
}
fn unit(id: u16, team: u8, cell: u16) -> Unit {
    Unit {
        id,
        team,
        cell,
        initiative: 5,
        hp: 10,
        ap: 6,
        strike_cost: 2,
        reach: 2,
        power: 10,
        affinity: 0,
    }
}
fn board() -> tactics::Rules {
    tactics::Rules {
        width: 4,
        costs: vec![1, 6, 1, 1, 1, 1, 1, 1],
        exits: vec![15; 8],
        elevation: vec![0; 8],
        units: vec![unit(1, 0, 0), unit(2, 1, 3)],
    }
}
fn walk() -> Action {
    Action::Tactics(Cmd::Move {
        unit: 1,
        to: 2,
        expected_cost: 4,
    })
}
#[test]
fn height_occupancy_and_real_thin_walls_apply_to_both_preview_and_commit() {
    let s = start(Rules::Tactics(board()));
    assert_eq!(s.route(1, 2).unwrap().path, [0, 4, 5, 6, 2]);
    assert!(!s.reachable(1).unwrap().contains(&(3, 5)));
    let mut b = board();
    b.elevation[5] = 5;
    assert!(start(Rules::Tactics(b)).route(1, 2).is_err());
    let space = Space::new(
        4,
        2,
        &[true; 8],
        &[Shape::Box {
            center: [1000, 1000],
            size: [50, 2000],
            yaw_mdeg: 0,
        }],
    )
    .unwrap();
    let b = tactics::Rules::from_space(&space, 200, 4, vec![1; 8], board().units).unwrap();
    assert!(start(Rules::Tactics(b)).route(1, 1).is_err());
}
#[test]
fn route_confirmation_is_atomic_and_late_retry_only_replies() {
    let mut s = start(Rules::Tactics(board()));
    rejected(
        &mut s,
        Action::Tactics(Cmd::Move {
            unit: 1,
            to: 2,
            expected_cost: 1,
        }),
        "BATTLE_PREVIEW_CHANGED",
    );
    let r = req(&s, walk());
    let f = s.preview(&r).unwrap();
    assert_eq!(s.cursor().sequence, 0);
    run(&mut s, walk());
    assert_eq!(bytes(&f).unwrap(), bytes(s.frame()).unwrap());
    let mut s = reopen(&s);
    run(&mut s, Action::Tactics(Cmd::Strike { unit: 1, target: 2 }));
    let late = s.advance(&r).unwrap();
    assert!(late.duplicate);
    assert_eq!(late.committed.sequence, 1);
    assert_eq!(s.cursor().sequence, 2);
    let mut conflict = r.clone();
    conflict.action = Action::Tactics(Cmd::End { unit: 1 });
    assert_eq!(
        s.advance(&conflict).unwrap_err(),
        "GAMEPLAY_REPLAY_CONFLICT"
    );
    assert!(matches!(s.frame(),Frame::Tactics(t) if t.winner==Some(0)));
}
#[test]
fn side_top_iso_and_spatial_project_the_same_rules_without_changing_cost() {
    let mut positions = vec![];
    for view in [View::Side, View::Top, View::Isometric, View::Spatial] {
        let mut g = game(Rules::Tactics(board()));
        g.view = view;
        let mut s = g.start(id(3)).unwrap();
        run(&mut s, walk());
        let s = reopen(&s);
        let Frame::Tactics(b) = s.frame() else {
            panic!()
        };
        assert_eq!(b.remaining, 2);
        let p = s.view().project([b.roster[0].cell as f64, 1., 3.]);
        assert!(!positions.contains(&p));
        positions.push(p)
    }
}
#[test]
fn saves_reject_other_runs_other_rules_damage_and_unknown_actions() {
    let mut s = start(Rules::Tactics(board()));
    run(&mut s, walk());
    let data = s.save().unwrap();
    let g = game(Rules::Tactics(board()));
    assert!(g.clone().resume(id(5), &data).is_err());
    let mut other = g.clone();
    other.snapshot = id(6);
    assert!(other.resume(id(3), &data).is_err());
    let mut b = board();
    b.costs[4] = 2;
    assert!(game(Rules::Tactics(b)).resume(id(3), &data).is_err());
    let mut corrupt: Save = serde_json::from_slice(&data).unwrap();
    corrupt.replay.entries[0].count += 1;
    assert!(g.resume(id(3), &bytes(&corrupt).unwrap()).is_err());
    rejected(
        &mut s,
        Action::Campaign(Job::Advance { minutes: 1 }),
        MISMATCH,
    );
    assert!(s.execute_json(br#"{"execute":"arbitrary"}"#).is_err());
}
fn campaign_rules() -> campaign::Rules {
    let mut b = board();
    b.units[0].cell = 2;
    b.units.push(Unit {
        affinity: 4,
        ..unit(3, 0, 4)
    });
    campaign::Rules {
        minute: 1430,
        stage: 1,
        capacity: 8,
        items: vec![Stack { item: 1, count: 2 }],
        workers: vec![1, 2],
        stations: vec![campaign::Station {
            id: 5,
            location: 7,
            open: 1320,
            close: 120,
            duration: 20,
            input: Stack { item: 1, count: 1 },
            output: Stack { item: 2, count: 2 },
        }],
        visits: vec![campaign::Visit {
            from: 1,
            to: 2,
            location: 1,
            travel: 11,
            start: 0,
            end: 30,
            cost: 10,
            affinity: 4,
            grant: None,
        }],
        battles: vec![campaign::Battle {
            from: 2,
            win: 3,
            loss: 4,
            player_team: 0,
            board: b,
            reward: Some(Stack { item: 4, count: 1 }),
        }],
    }
}
fn save_state(s: &Session) -> &campaign::State {
    let Frame::Campaign(c) = s.frame() else {
        panic!()
    };
    c
}
fn reserve(worker: u16) -> Action {
    Action::Campaign(Job::Reserve { worker, station: 5 })
}
#[test]
fn two_workers_finish_across_midnight_once_and_restore_queue() {
    let mut s = start(Rules::Campaign(campaign_rules()));
    run(&mut s, reserve(2));
    run(&mut s, reserve(1));
    rejected(&mut s, reserve(1), "SCHEDULE_BUSY");
    run(&mut s, Action::Campaign(Job::Advance { minutes: 17 }));
    let mut s = reopen(&s);
    run(&mut s, Action::Campaign(Job::Advance { minutes: 3 }));
    assert_eq!(save_state(&s).inventory[&2], 2);
    assert_eq!(save_state(&s).stations[&5].job.as_ref().unwrap().worker, 1);
    run(&mut s, Action::Campaign(Job::Advance { minutes: 40 }));
    assert_eq!(save_state(&reopen(&s)).inventory, BTreeMap::from([(2, 4)]));
}
#[test]
fn full_bag_cancel_close_and_time_conflict_leave_no_reservations() {
    let mut r = campaign_rules();
    r.capacity = 2;
    let mut s = start(Rules::Campaign(r));
    rejected(&mut s, reserve(1), "INVENTORY_CAPACITY");
    let mut s = start(Rules::Campaign(campaign_rules()));
    run(&mut s, reserve(1));
    run(&mut s, reserve(2));
    run(&mut s, Action::Campaign(Job::Cancel { worker: 1 }));
    run(&mut s, Action::Campaign(Job::Close { station: 5 }));
    assert_eq!(save_state(&s).inventory[&1], 2);
    assert!(save_state(&s).stations[&5].line.is_empty());
    run(&mut s, Action::Campaign(Job::Advance { minutes: 60 }));
    rejected(
        &mut s,
        Action::Campaign(Job::Visit { index: 0 }),
        "SCHEDULE_LOCKED",
    );
}
#[test]
fn social_branch_affects_deployment_and_battle_rewards_only_once() {
    let mut r = campaign_rules();
    r.visits.push(campaign::Visit {
        affinity: 0,
        ..r.visits[0].clone()
    });
    let mut low = start(Rules::Campaign(r.clone()));
    let mut high = start(Rules::Campaign(r));
    let deploy = Action::Campaign(Job::Deploy {
        index: 0,
        party: vec![1, 3],
    });
    run(&mut low, Action::Campaign(Job::Visit { index: 1 }));
    rejected(&mut low, deploy.clone(), "SCHEDULE_LOCKED");
    run(&mut high, Action::Campaign(Job::Visit { index: 0 }));
    run(&mut high, deploy);
    let mut s = reopen(&high);
    assert!(!s.reachable(1).unwrap().is_empty());
    rejected(&mut s, reserve(2), "SCHEDULE_BUSY");
    let a = Action::Campaign(Job::Turn(Cmd::Strike { unit: 1, target: 2 }));
    let cmd = req(&s, a.clone());
    run(&mut s, a);
    let mut s = reopen(&s);
    assert!(s.advance(&cmd).unwrap().duplicate);
    assert_eq!(save_state(&s).stage, 3);
    assert_eq!(save_state(&s).inventory[&4], 1);
}
fn arena_rules() -> arena::Rules {
    let player = Actor {
        id: 1,
        role: Role::Player { slot: 0 },
        team: 1,
        spawn: [500, 500],
        hp: 10,
        power: 10,
        cooldown: 4,
        sight: 5000,
        hearing: 8000,
        speed: 100,
    };
    let enemy = Actor {
        id: 2,
        role: Role::Player { slot: 1 },
        team: 2,
        spawn: [3500, 500],
        ..player.clone()
    };
    arena::Rules {
        width: 4,
        open: vec![true; 8],
        actors: vec![player, enemy],
        checkpoints: vec![],
        memory: 4,
        respawn: Some(2),
        score_limit: None,
        squad: None,
        arena_xp: None,
    }
}
fn stick(id: u16, shoot: Option<u16>) -> Input {
    Input {
        slot: (id - 1) as u8,
        actor: id,
        stick: [0, 0],
        shoot,
    }
}
fn tick(inputs: Vec<Input>) -> Action {
    Action::Arena(arena::Action { inputs })
}
fn arena_state(s: &Session) -> &arena::State {
    let Frame::Arena(a) = s.frame() else { panic!() };
    a
}
#[test]
fn simultaneous_fire_and_respawn_have_unique_owner_and_score() {
    let mut s = start(Rules::Arena(arena_rules()));
    rejected(
        &mut s,
        tick(vec![Input {
            slot: 1,
            ..stick(1, None)
        }]),
        "ARENA_INPUT",
    );
    rejected(
        &mut s,
        tick(vec![stick(1, None), stick(1, None)]),
        "ARENA_INPUT",
    );
    run(&mut s, tick(vec![stick(2, Some(1)), stick(1, Some(2))]));
    assert_eq!(arena_state(&s).scores, BTreeMap::from([(1, 1), (2, 1)]));
    run(&mut s, tick(vec![]));
    let mut s = reopen(&s);
    run(&mut s, tick(vec![]));
    assert!(arena_state(&s).bodies.values().all(|b| b.hp == 10));
}
#[test]
fn solid_cover_blocks_hits_but_last_sound_can_trigger_investigation() {
    let mut r = arena_rules();
    r.open[1] = false;
    r.actors[1].role = Role::Guard;
    let mut s = start(Rules::Arena(r));
    run(&mut s, tick(vec![stick(1, Some(2))]));
    assert!(arena_state(&s).hits.is_empty());
    run(&mut s, tick(vec![]));
    let b = &arena_state(&s).bodies[&2];
    assert_eq!(b.mode, arena::Mode::Investigate);
    assert_eq!(b.last_known.unwrap().0, [500., 500.]);
    assert_ne!(b.position, [3500., 500.]);
    for _ in 0..5 {
        run(&mut s, tick(vec![]))
    }
    assert!(arena_state(&s).bodies[&2].last_known.is_none());
}
#[test]
fn pad_occupancy_resets_when_one_player_leaves_and_resumes_mid_hold() {
    let mut r = arena_rules();
    r.actors[1].team = 1;
    r.checkpoints.push(arena::Checkpoint {
        pads: vec![[500, 500], [3500, 500]],
        radius: 250,
        hold: 2,
        require_clear: false,
    });
    let mut s = start(Rules::Arena(r));
    let both = tick(vec![stick(1, None), stick(2, None)]);
    run(&mut s, both.clone());
    run(&mut s, tick(vec![stick(1, None)]));
    assert_eq!(arena_state(&s).held, 0);
    run(&mut s, both.clone());
    let mut s = reopen(&s);
    run(&mut s, both);
    assert!(arena_state(&s).complete);
    rejected(&mut s, tick(vec![]), "ARENA_COMPLETE");
}
#[test]
fn repeated_steps_are_compressed_and_bad_ticks_do_not_advance() {
    let mut s = start(Rules::Arena(arena_rules()));
    for _ in 0..128 {
        run(&mut s, tick(vec![]))
    }
    assert_eq!(s.entries.len(), 1);
    let mut s = reopen(&s);
    let mut bad = req(&s, tick(vec![]));
    bad.expected.sequence += 1;
    assert_eq!(s.advance(&bad).unwrap_err(), ORDER);
    assert_eq!(s.cursor().sequence, 128);
}
