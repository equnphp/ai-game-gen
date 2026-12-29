//! 摆锤按固定步确定相位。轨迹与视口共用，预演、读档和重试不依赖墙上时间。
use super::{P, Rules};
pub(crate) const HEAD_RADIUS: i32 = 185;
const LENGTH: i32 = 1880;

// 横向正弦用分段抛物线近似，再以固定绳长求纵向分量。一个周期 144 步。
pub(crate) fn pose(r: &Rules, i: usize, tick: u32) -> (P, P) {
    let (a, b) = (&r.blocks[i - 1], &r.blocks[i]);
    let anchor = [
        (a.max[0] + b.min[0]) / 2,
        a.max[1].max(b.max[1]) + 3340,
        (a.min[2] + a.max[2] + b.min[2] + b.max[2]) / 4,
    ];
    let t = ((tick % 144 + i as u32 * 41) % 144) as i32;
    let half = t % 72;
    let dx = (if t < 72 { 1 } else { -1 }) * 1740 * half * (72 - half) / (36 * 36);
    let dy = ((LENGTH * LENGTH - dx * dx) as u32).isqrt() as i32;
    (anchor, [anchor[0] + dx, anchor[1] - dy, anchor[2]])
}

// 以玩家脚底为参考系，扫过上一帧和本帧之间的相对运动。只判锤头，绳索不伤人。
fn crosses(r: &Rules, old: P, now: P) -> bool {
    let width = r.radius + HEAD_RADIUS;
    let mut enter = 0.0f64;
    let mut exit = 1.0f64;
    for axis in 0..if r.depth { 3 } else { 2 } {
        let (lo, hi) = if axis == 1 {
            (-HEAD_RADIUS, r.height + HEAD_RADIUS)
        } else {
            (-width, width)
        };
        let x = old[axis];
        let d = now[axis] - x;
        if d == 0 {
            if x < lo || x > hi {
                return false;
            }
        } else {
            let a = f64::from(lo - x) / f64::from(d);
            let b = f64::from(hi - x) / f64::from(d);
            enter = enter.max(a.min(b));
            exit = exit.min(a.max(b));
            if enter > exit {
                return false;
            }
        }
    }
    true
}

pub(super) fn hit(r: &Rules, from: P, to: P, tick: u32) -> bool {
    (1..=usize::from(r.pendulums)).any(|i| {
        let old = pose(r, i, tick - 1).1;
        let head = pose(r, i, tick).1;
        crosses(
            r,
            std::array::from_fn(|k| old[k] - from[k]),
            std::array::from_fn(|k| head[k] - to[k]),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gameplay::{Rules as GameRules, blueprint::parse};
    #[test]
    fn real_landing_can_wait_out_a_swing_and_never_bypasses_a_hit() {
        use crate::gameplay::{
            platform::{Action, State},
            tap_jump::plan,
        };
        let mut saw_hit = false;
        let mut saw_wait = false;
        for view in ["Side", "Isometric", "Spatial"] {
            let mut s=parse(r#"{"title":"隘口","genre":5,"view":"Side","seed":2024,"difficulty":1,"length":2,"parameters":{"pickups":3,"pendulums":1,"platformGap":500}}"#).unwrap();
            s.view = serde_json::from_value(serde_json::Value::String(view.into())).unwrap();
            let GameRules::Story(st) = s.rules().unwrap() else {
                panic!()
            };
            let GameRules::Platform(r) = &st.scenes[0].rules else {
                panic!()
            };
            let mut clear = r.clone();
            clear.pendulums = 0;
            let mut start = State::start(r).unwrap();
            let direct = plan(&clear, &start, 1).unwrap();
            let idle = Action {
                stick: [0, 0],
                jump: false,
                drop: false,
                strike: false,
            };
            for phase in 0..144 {
                let mut reckless = start.clone();
                for action in &direct {
                    reckless.apply(r, action).unwrap();
                    if reckless.failures > 0 {
                        saw_hit = true;
                        assert!(reckless.collected.is_empty());
                        assert_eq!(reckless.foot, r.spawn);
                        break;
                    }
                }
                let actions = plan(r, &start, 1).unwrap_or_else(|| panic!("无解 {view} {phase}"));
                saw_wait |= !actions[0].jump;
                let mut safe = start.clone();
                for action in &actions {
                    safe.apply(r, action).unwrap()
                }
                assert_eq!(safe.failures, 0);
                assert_eq!(safe.support, Some(1));
                assert!(safe.collected.contains(&1));
                start.apply(r, &idle).unwrap()
            }
        }
        assert!(saw_hit && saw_wait, "必须实际触发伤害与等待");
    }
    #[test]
    fn swing_envelope_has_a_period_and_respects_depth() {
        let s=parse(r#"{"title":"峡谷","genre":5,"view":"Isometric","seed":9,"difficulty":2,"length":2,"parameters":{"pendulums":2}}"#).unwrap();
        let GameRules::Story(st) = s.rules().unwrap() else {
            panic!()
        };
        let GameRules::Platform(r) = &st.scenes[0].rules else {
            panic!()
        };
        let mut r = r.clone();
        for n in 0..144 {
            let (a, b) = pose(&r, 1, n);
            assert_eq!((a, b), pose(&r, 1, n + 144));
            let span = (a[0] - b[0]).pow(2) + (a[1] - b[1]).pow(2);
            assert!((LENGTH * LENGTH - span).abs() <= LENGTH * 2);
        }
        assert!(crosses(&r, [-500, 280, 0], [500, 280, 0]));
        assert!(!crosses(&r, [-500, 280, 1000], [500, 280, 1000]));
        r.depth = false;
        assert!(crosses(&r, [-500, 280, 1000], [500, 280, 1000]));
        assert!(!crosses(&r, [-500, 900, 0], [500, 900, 0]));
    }
}
