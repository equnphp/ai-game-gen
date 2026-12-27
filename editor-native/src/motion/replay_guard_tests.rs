//! Playback 输入控制回归：同一帧未用令牌在暂停恢复、成功重新选路后必须失效；
//! 上一局跨区前的遗留令牌不得干预新一局。两种拒绝都不得改变 frame/progress/token。
use super::gate_tests::{body, load, named_id, sample};
use super::*;
use crate::motion::Drive;

// 沿 +X 真实穿过传送入口，返回跨入目标区那一步的已发布帧；预算内未跨区则直接失败。
fn walk_into_arrival(game: &mut Playback, target_zone: &str) -> Frame {
    for _ in 0..500 {
        let frame = game
            .step(game.token(), Drive::Manual([1., 0.]))
            .unwrap()
            .clone();
        if frame.zone_id == target_zone {
            return frame;
        }
    }
    panic!("未在预算内跨入目标区");
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn same_frame_unused_token_cannot_input_after_pause_resume_or_replanning() {
    let sample = sample("GG_MOTION_GATE=");
    let body = body(&sample);
    let actor = named_id(body, "actors", "小角色");
    let sensor = named_id(body, "shapes", "开门感应");
    let goal = [
        body["shapes"][&sensor]["xMm"].as_f64().unwrap(),
        body["shapes"][&sensor]["zMm"].as_f64().unwrap(),
    ];
    let map = load(&sample).unwrap();
    let mut game = map.start(&actor).unwrap();
    // 尚未发生任何输入时先取一枚令牌；其后帧身份不变，只有暂停恢复和成功选路会废弃它。
    let stale = game.token();
    game.set_paused(true);
    game.set_paused(false);
    let before = game.frame().clone();
    let progress = game.progress();
    let current = game.token();
    // 暂停与恢复各废弃一次令牌：同一帧的未用令牌既不能发起选路也不能步进。
    assert_eq!(
        game.follow_from_rest(stale, goal, 100_000),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), progress);
    assert_eq!(game.token(), current);
    assert_eq!(game.step(stale, Drive::Continue), Err("MOVE_INPUT_STALE"));
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), progress);
    assert_eq!(game.token(), current);
    // 拒绝不消耗控制序号：当前令牌随后成功重新选路。
    game.follow_from_rest(current, goal, 100_000).unwrap();
    assert_eq!(game.frame(), &before);
    let routed = game.token();
    let following = game.progress();
    assert_ne!(routed, current);
    // current 在暂停恢复后仍有效，它随后的失效只能来自这次成功的选路：两路都被拒绝。
    assert_eq!(
        game.follow_from_rest(current, goal, 100_000),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), following);
    assert_eq!(game.token(), routed);
    assert_eq!(game.step(current, Drive::Continue), Err("MOVE_INPUT_STALE"));
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), following);
    assert_eq!(game.token(), routed);
    // 拒绝全程未动路线：当前令牌按已接受路线继续下一步。
    let frame = game.step(game.token(), Drive::Continue).unwrap();
    assert_eq!(frame.tick, before.tick + 1);
}

#[test]
#[ignore = "需提供当次 gg-motion-authoring-tests --emit-snapshots 标准输出"]
fn leftover_token_from_a_previous_run_cannot_interfere_with_a_new_run() {
    let sample = sample("GG_MOTION_TRANSFER=");
    let body = body(&sample);
    let actor = named_id(body, "actors", "小角色");
    let entrance = named_id(body, "shapes", "传送入口");
    let arrival = named_id(body, "anchors", "传送落点");
    let target_zone = body["anchors"][&arrival]["zoneId"]
        .as_str()
        .unwrap()
        .to_owned();
    let goal = [
        body["shapes"][&entrance]["xMm"].as_f64().unwrap(),
        body["shapes"][&entrance]["zMm"].as_f64().unwrap(),
    ];
    let map = load(&sample).unwrap();
    // 上一局在跨区前先取一枚未用令牌，随后真实穿过传送入口进入新区域并就此结束。
    let mut previous = map.start(&actor).unwrap();
    let leftover = previous.token();
    walk_into_arrival(&mut previous, &target_zone);
    // 跨区换代后，上一局自己也只剩当前令牌可用。
    assert_eq!(
        previous.step(leftover, Drive::Manual([1., 0.])),
        Err("MOVE_INPUT_STALE")
    );
    drop(previous);
    // 新一局从同一出生点开始：此刻它的令牌与遗留令牌除运行身份外完全一致，拒绝只能来自跨局校验。
    let mut game = map.start(&actor).unwrap();
    let before = game.frame().clone();
    let progress = game.progress();
    let fresh = game.token();
    assert_eq!(
        game.step(leftover, Drive::Manual([1., 0.])),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), progress);
    assert_eq!(game.token(), fresh);
    assert_eq!(
        game.follow_from_rest(leftover, goal, 100_000),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(game.frame(), &before);
    assert_eq!(game.progress(), progress);
    assert_eq!(game.token(), fresh);
    // 新令牌继续把新一局真实带进同一目标区；遗留令牌在那里同样无法干预。
    let crossed = walk_into_arrival(&mut game, &target_zone);
    assert!(crossed.generation > before.generation, "跨区必须换代");
    assert_eq!(
        game.step(leftover, Drive::Manual([1., 0.])),
        Err("MOVE_INPUT_STALE")
    );
    assert_eq!(game.frame(), &crossed);
    // 拒绝后新一局仍能继续输入。
    let frame = game.step(game.token(), Drive::Manual([1., 0.])).unwrap();
    assert_eq!(frame.tick, crossed.tick + 1);
    assert_eq!(frame.zone_id, target_zone);
}
