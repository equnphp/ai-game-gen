//! 世界运动与存档回归；使用固定通路和地图边界，避免依赖随机障碍位置。
use super::{
    data::{self, View},
    progress::Slot,
    sim::{self, Sim, State},
};

#[test]
fn rock_and_trunk_collide_at_their_rotated_faces() {
    let spec = data::fixture();
    let mut found = [false; 2];
    for x in -30..=30 {
        for z in -30..=30 {
            let Some(shape) = super::footprint::at(&spec, (x, z)) else {
                continue;
            };
            let (s, c) = shape.yaw.sin_cos();
            // 与绘制矩阵相同的局部 +X 方向。一次位移穿越整个盒时必须停在迎面一侧。
            let offset = |d: f32| [x as f32 + c * d, z as f32 - s * d];
            let edge = shape.half[0] + super::contact::RADIUS;
            let start = offset(0.99);
            let end = super::contact::slide(&spec, start, [-c * 1.98, s * 1.98]);
            assert!(
                sim::distance(end, offset(edge)) < 0.001,
                "{shape:?} {start:?} {end:?}"
            );
            assert!(super::contact::blocked(&spec, offset(edge - 0.001)));
            assert!(!super::contact::blocked(&spec, end));
            assert!(
                sim::distance(
                    super::contact::slide(&spec, end, [c * 0.08, -s * 0.08]),
                    end
                ) > 0.079
            );
            assert!(
                Sim::new(
                    spec.clone(),
                    State {
                        pos: offset(edge - 0.001),
                        ..State::default()
                    }
                )
                .is_err()
            );
            found[usize::from(shape.rock)] = true;
        }
    }
    assert_eq!(found, [true, true]);
}

#[test]
fn edge_and_trunk_side_positions_can_join_astar() {
    let mut spec = data::fixture();
    spec.radius = 17;
    spec.goal = 128;
    let mut game = Sim::new(
        spec.clone(),
        State {
            pos: [-16.69, 1.],
            ..State::default()
        },
    )
    .unwrap();
    assert!(!game.plan((-17, 1)));
    assert!(
        game.goals
            .iter()
            .all(|&(x, z)| x.abs() <= 15 && z.abs() <= 15)
    );
    for goal in game.goals.clone() {
        assert!(game.plan(goal))
    }
    reach(&mut game, (-15, 1));

    for x in -14..=14 {
        for z in -14..=14 {
            let Some(shape) = super::footprint::at(&spec, (x, z)) else {
                continue;
            };
            if shape.rock {
                continue;
            }
            let (s, c) = shape.yaw.sin_cos();
            let pos = [x as f32 + c * 0.47, z as f32 - s * 0.47];
            // 位置恰在树所在格内，但身体与树干有间隙，不能从树干中心接入。
            assert_eq!(sim::cell(pos), (x, z));
            spec.goal = 5;
            let mut game = Sim::new(
                spec,
                State {
                    pos,
                    ..State::default()
                },
            )
            .unwrap();
            assert!(!game.plan((x, z)));
            reach(&mut game, (x + 1, z + 1));
            return;
        }
    }
    panic!("缺少树干测试样本");
}

fn close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < 0.001, "{actual} != {expected}");
}

fn reach(simulation: &mut Sim, target: sim::Cell) {
    assert!(simulation.plan(target));
    // 上限只防止错误实现卡住测试，不要求固定路线长度或帧数。
    for _ in 0..1200 {
        if simulation.route.is_empty() {
            break;
        }
        simulation.step([0.0, 0.0]);
    }
    assert!(simulation.route.is_empty(), "自动行走未结束");
    assert!(sim::distance(simulation.state.pos, sim::point(target)) < 0.001);
}

#[test]
fn off_center_replan_and_manual_reversal() {
    let mut game = Sim::new(
        data::fixture(),
        State {
            pos: [0.2, 0.1],
            ..State::default()
        },
    )
    .unwrap();
    assert!(game.plan((3, 1)));
    assert_eq!(game.route.front(), Some(&(0, 0)));
    let before = sim::distance(game.state.pos, [0.0, 0.0]);
    game.step([0.0, 0.0]);
    assert!(sim::distance(game.state.pos, [0.0, 0.0]) < before);
    // 尚未走到中心时更换目标，仍应从当前位置连续行走。
    let at = game.state.pos;
    assert!(game.plan((-3, 1)));
    game.step([0.0, 0.0]);
    assert!(sim::distance(at, game.state.pos) <= 5.2 * sim::STEP + 0.001);
    reach(&mut game, (-3, 1));

    let mut game = Sim::new(data::fixture(), State::default()).unwrap();
    assert!(game.plan((3, 1)));
    for _ in 0..10 {
        game.step([1.0, 0.0]);
    }
    assert!(game.route.is_empty(), "手动输入必须取消自动路径");
    let before_reverse = game.state.pos[0];
    for _ in 0..5 {
        game.step([-1.0, 0.0]);
    }
    assert!(game.state.pos[0] < before_reverse);
}

#[test]
fn boundary_radius_allows_sliding_and_escape() {
    let mut spec = data::fixture();
    spec.radius = 16;
    let mut game = Sim::new(
        spec,
        State {
            pos: [15.69, 1.0],
            ..State::default()
        },
    )
    .unwrap();
    // 边界向内预留角色半径；沿墙的另一坐标仍可前进。
    assert!(!game.blocked([15.69, 1.0]));
    assert!(game.blocked([15.71, 1.0]));
    let start = game.state.pos;
    game.step([1.0, 1.0]);
    // 连续检测允许先接近到接触点，再把剩余位移投到墙的切线。
    close(game.state.pos[0], 15.70);
    assert!(game.state.pos[1] > start[1]);
    assert!(!game.blocked(game.state.pos));
    let before = game.state.pos[0];
    game.step([-1.0, 0.0]);
    assert!(game.state.pos[0] < before);
}

#[test]
fn negative_chunk_crossing_and_reverse_remain_continuous() {
    let mut game = Sim::new(
        data::fixture(),
        State {
            pos: [-15.9, 1.0],
            ..State::default()
        },
    )
    .unwrap();
    assert_eq!(sim::chunk(game.state.pos), (-1, 0));
    for _ in 0..5 {
        let before = game.state.pos;
        game.step([-1.0, 0.0]);
        assert!(game.state.pos[0] < before[0]);
        assert!(sim::distance(before, game.state.pos) <= 5.2 * sim::STEP + 0.001);
    }
    assert_eq!(sim::chunk(game.state.pos), (-2, 0));
    for _ in 0..5 {
        game.step([1.0, 0.0]);
    }
    assert_eq!(sim::chunk(game.state.pos), (-1, 0));
    close(game.state.pos[0], -15.9);
}

#[test]
fn projections_keep_identical_simulation_for_same_inputs() {
    let mut expected = None;
    for view in [View::Flat, View::Iso, View::Third] {
        let mut spec = data::fixture();
        spec.view = view;
        let mut game = Sim::new(spec, State::default()).unwrap();
        for _ in 0..8 {
            game.step([0.5, 0.0]);
        }
        assert!(game.plan((3, 1)));
        for _ in 0..80 {
            game.step([0.0, 0.0]);
        }
        game.step([-1.0, 0.0]);
        if let Some(state) = &expected {
            assert_eq!(&game.state, state);
        } else {
            expected = Some(game.state.clone());
        }
    }
}

// 测试失败时也只清理该测试创建的临时目录。
struct Temp(std::path::PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn save_reopen_and_replan_preserve_motion_state() {
    let root = Temp(std::env::temp_dir().join(format!("gg-world-move-{}", uuid::Uuid::new_v4())));
    std::fs::create_dir(&root.0).unwrap();
    let spec = data::fixture();
    let (mut slot, mut original) = Slot::open(&root.0, "movement", spec.clone()).unwrap();
    for _ in 0..9 {
        original.step([1.0, 0.0]);
    }
    assert!(original.plan((3, 1)));
    for _ in 0..3 {
        original.step([0.0, 0.0]);
    }
    slot.save(&original).unwrap();
    let saved = original.state.clone();
    let (_, mut restored) = Slot::open(&root.0, "movement", spec).unwrap();
    assert_eq!(restored.state, saved);
    assert!(restored.route.is_empty(), "存档不保存临时路径");
    // 重开后重新规划同一目标，两侧按相同输入继续。
    assert!(original.plan((-3, 1)));
    assert!(restored.plan((-3, 1)));
    for _ in 0..80 {
        original.step([0.0, 0.0]);
        restored.step([0.0, 0.0]);
        assert_eq!(original.state, restored.state);
    }
}
