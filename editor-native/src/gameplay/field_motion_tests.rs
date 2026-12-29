//! 场地动作状态机的外部承诺：初始相位、步幅按实际位移累计、同帧事件优先级与年龄饱和。
use super::field_motion::{Motion, Phase};

const STILL: [f64; 2] = [0.0, 0.0];

#[test]
fn default_and_still_steps_keep_idle_stride_and_saturated_ages() {
    // 初始即待机，步幅归零，两条年龄以 255 表示“久未发生”。
    let mut m = Motion::default();
    assert_eq!(m.phase, Phase::Idle);
    assert_eq!(m.stride, 0u16);
    assert_eq!(m.shot_age, 255u8);
    assert_eq!(m.hurt_age, 255u8);
    // 静止且无事件：步幅不增、相位待机，255 饱和加 1 不得回绕成 0。
    for _ in 0..3 {
        m.step(STILL, false, false, false, false);
        assert_eq!(m.phase, Phase::Idle);
        assert_eq!(m.stride, 0);
        assert_eq!(m.shot_age, 255);
        assert_eq!(m.hurt_age, 255);
    }
}

#[test]
fn stride_follows_euclidean_displacement_wrapped_at_1440() {
    let mut m = Motion::default();
    // 3-4-5 直角位移按实际距离 5mm 计，不是分量相加的 7；方向符号不影响距离。
    m.step([3.0, 4.0], false, false, false, false);
    assert_eq!(m.stride, 5);
    assert_eq!(m.phase, Phase::Move);
    m.step([-3.0, -4.0], false, false, false, false);
    assert_eq!(m.stride, 10);
    // 步幅跨步累计并以 1440 取模：10 + 1435 = 1445 → 5。
    m.step([1435.0, 0.0], false, false, false, false);
    assert_eq!(m.stride, 5);
    // 同帧下蹲优先于移动；原地无位移下蹲同样是掩体而非待机。
    m.step([3.0, 4.0], false, false, true, false);
    assert_eq!(m.phase, Phase::Cover);
    assert_eq!(m.stride, 10);
    m.step(STILL, false, false, true, false);
    assert_eq!(m.phase, Phase::Cover);
}

#[test]
fn same_frame_events_pick_highest_priority_and_ages_saturate() {
    let mut m = Motion::default();
    // 同帧受创并开火：相位只显示受创，但两件事都算刚发生，两条年龄都归零。
    m.step(STILL, true, true, false, false);
    assert_eq!(m.phase, Phase::Hurt);
    assert_eq!((m.shot_age, m.hurt_age), (0, 0));
    // 事件之后的每一步两条年龄各加 1。
    m.step(STILL, false, false, false, false);
    assert_eq!((m.shot_age, m.hurt_age), (1, 1));
    // 视觉阻尼需持续到受击满十二步；第七步结束后仍可见受击，枪口已复位。
    for _ in 1..12 {
        assert_eq!(m.phase, Phase::Hurt);
        m.step(STILL, false, false, false, false);
    }
    assert_eq!(m.phase, Phase::Idle);
    // 开火压过掩体。
    m.step(STILL, true, false, true, false);
    assert_eq!(m.phase, Phase::Fire);
    assert_eq!(m.shot_age, 0);
    for _ in 0..7 {
        assert_eq!(m.phase, Phase::Fire);
        m.step(STILL, false, false, true, false);
    }
    assert_eq!(m.phase, Phase::Cover);
    // 倒地压过同帧的受创、开火和掩体。
    m.step(STILL, true, true, true, true);
    assert_eq!(m.phase, Phase::Down);
    assert_eq!((m.shot_age, m.hurt_age), (0, 0));
    // 其后无事件时年龄逐级饱和到 255 并停住，不得回绕。
    for _ in 0..300 {
        m.step(STILL, false, false, false, false);
    }
    assert_eq!(m.phase, Phase::Idle);
    assert_eq!((m.shot_age, m.hurt_age), (255, 255));
}
