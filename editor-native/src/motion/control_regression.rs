//! 控制回归：手动接管失效、静止重规划、直角内角挤压。全部固定步确定性，无外部依赖。
use super::*;

fn params() -> Kinematics {
    Kinematics {
        speed_mm_s: 3000,
        accel_mm_s2: 12000,
        brake_mm_s2: 12000,
    }
}

/// 一、寻路途中手动方向接管后，Continue 不得复活已取消的路线。
#[test]
fn continue_after_manual_takeover_does_not_revive_route() {
    let map = Space::new(6, 6, &[true; 36], &[]).unwrap();
    let mut actor = Controller::new(&map, [500., 500.], 100, false, params()).unwrap();
    actor.follow_from_rest([5500., 500.], 1000).unwrap();
    for _ in 0..3 {
        actor.step(Drive::Continue).unwrap();
    }
    assert_eq!(actor.progress(), Progress::Following);
    assert!(actor.velocity()[0] > 0.);
    // 手动方向接管这一步就清空路线并回到 Idle。
    actor.step(Drive::Manual([1., 0.])).unwrap();
    assert_eq!(actor.progress(), Progress::Idle);
    // Continue 只允许残余速度制动，五个固定步内精确归零。
    for _ in 0..5 {
        actor.step(Drive::Continue).unwrap();
        assert_eq!(actor.progress(), Progress::Idle);
    }
    assert_eq!(actor.velocity(), [0., 0.]);
    let stopped = actor.position();
    for _ in 0..120 {
        actor.step(Drive::Continue).unwrap();
    }
    assert_eq!(actor.position(), stopped);
}

/// 二、静止角色取消目标、再对当前脚点重新规划，不得产生任何位移。
#[test]
fn replan_to_current_foot_point_does_not_move_resting_actor() {
    let map = Space::new(6, 6, &[true; 36], &[]).unwrap();
    let mut actor = Controller::new(&map, [500., 500.], 100, false, params()).unwrap();
    actor.follow_from_rest([5500., 5500.], 1000).unwrap();
    actor.cancel();
    assert_eq!(actor.progress(), Progress::Idle);
    let here = actor.position();
    // 对当前脚点规划只得到单点路线，直接进入 Arrived 而非 Following。
    actor.follow_from_rest(here, 1000).unwrap();
    assert_eq!(actor.progress(), Progress::Arrived);
    for _ in 0..120 {
        actor.step(Drive::Continue).unwrap();
        assert_eq!(actor.velocity(), [0., 0.]);
    }
    assert_eq!(actor.position(), here);
    assert_eq!(actor.progress(), Progress::Arrived);
}

/// 三、向两墙内角持续施力不得穿透；放开后速度精确归零并原地静止。
#[test]
fn corner_push_never_penetrates_and_rests_after_release() {
    // 竖墙左面 x=1550 与横墙底面 y=1550 在 (1550,1550) 围出朝左下的内角。
    let map = Space::new(
        4,
        4,
        &[true; 16],
        &[
            Shape::Box {
                center: [1600, 2600],
                size: [100, 2800],
                yaw_mdeg: 0,
            },
            Shape::Box {
                center: [2600, 1600],
                size: [2800, 100],
                yaw_mdeg: 0,
            },
        ],
    )
    .unwrap();
    let mut actor = Controller::new(&map, [500., 500.], 200, false, params()).unwrap();
    // 沿 (1,1) 持续施力挤入内角；每步足点都必须仍落在可站立位置，即未穿透任何阻挡。
    let mut contacts = 0;
    for _ in 0..120 {
        let motion = actor.step(Drive::Manual([1., 1.])).unwrap();
        assert!(map.fit(actor.position(), 200));
        if motion.first.is_some() {
            contacts += 1;
        }
    }
    assert!(contacts > 0);
    // 半径 200 的足点被两面挡在 1350，扣 0.1 贴边留量后两个分量都落在 [1349,1350]。
    let wedged = actor.position();
    assert!((1349. ..=1350.).contains(&wedged[0]) && (1349. ..=1350.).contains(&wedged[1]));
    // 放开后只剩制动，60 步内速度精确归零，此后位置冻结。
    for _ in 0..60 {
        actor.step(Drive::Continue).unwrap();
        assert!(map.fit(actor.position(), 200));
    }
    assert_eq!(actor.velocity(), [0., 0.]);
    let rest = actor.position();
    for _ in 0..60 {
        actor.step(Drive::Continue).unwrap();
    }
    assert_eq!(actor.position(), rest);
    assert_eq!(actor.velocity(), [0., 0.]);
}
