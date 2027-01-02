//! 只推进已提交的 60 Hz 游戏步。警示、伤害、爆点及声音共同引用投掷实例，不走独立计时器。
use super::{
    blast_fx, combat,
    gun_audio::GunAudio,
    math::{self, add, length, scale, sub},
    scene,
};
use crate::viewport::effects::{Batch, V};
pub(super) const FUSE: u64 = 148;
const R: f32 = 0.085;
struct Live {
    at: V,
    v: V,
    due: u64,
    notified: u8,
}
#[derive(Default)]
pub(super) struct Frags {
    walls: Vec<[V; 2]>,
    live: Vec<Live>,
    flashes: Vec<(V, u64)>,
    pub enabled: bool,
    pub left: u8,
    ready: u64,
}
fn obstructed(start: V, end: V, boxes: &[[V; 2]]) -> bool {
    boxes.iter().any(|[lo, hi]| {
        let (mut a, mut b) = (0.001f32, 0.999f32);
        for k in 0..3 {
            let speed = end[k] - start[k];
            if speed.abs() < 1e-6 {
                if start[k] < lo[k] || start[k] > hi[k] {
                    return false;
                }
            } else {
                let x = (lo[k] - start[k]) / speed;
                let y = (hi[k] - start[k]) / speed;
                a = a.max(x.min(y));
                b = b.min(x.max(y));
                if a > b {
                    return false;
                }
            }
        }
        true
    })
}
fn axes(dir: V) -> (V, V) {
    let f = math::normalize([dir[0], 0., dir[2]]).unwrap_or([0., 0., -1.]);
    ([-f[2], 0., f[0]], f)
}
impl Live {
    fn step(&mut self, boxes: &[[V; 2]]) {
        // 小步扫掠进入的面，贴墙释放时不会直接跨到墙外。按材质无关的游戏反弹系数耗散。
        self.v[1] -= 9.81 / 60.;
        for axis in [0, 2, 1] {
            let old = self.at[axis];
            let mut next = old + self.v[axis] / 60.;
            let mut hit = false;
            for [lo, hi] in boxes {
                if (0..3).any(|k| k != axis && (self.at[k] <= lo[k] - R || self.at[k] >= hi[k] + R))
                {
                    continue;
                }
                if old <= lo[axis] && next > lo[axis] - R && next > old {
                    next = lo[axis] - R;
                    hit = true
                } else if old >= hi[axis] && next < hi[axis] + R && next < old {
                    next = hi[axis] + R;
                    hit = true
                }
            }
            if axis == 1 && next < R {
                next = R;
                hit = true
            }
            if hit {
                self.v[axis] *= -0.31;
                if axis == 1 {
                    if self.v[1].abs() < 0.3 {
                        self.v[1] = 0.
                    }
                    self.v[0] *= 0.70;
                    self.v[2] *= 0.70;
                }
            }
            self.at[axis] = next;
        }
    }
}
impl Frags {
    pub fn setup(scene: &scene::Scene, enabled: bool) -> Result<Self, String> {
        let walls = scene
            .objects
            .iter()
            .filter(|o| matches!(o.kind.as_str(), "range-wall" | "range-cover"))
            .map(combat::bounds)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            walls,
            enabled,
            left: if enabled { 2 } else { 0 },
            ..Self::default()
        })
    }
    pub fn player(&mut self, eye: V, dir: V, tick: u64) -> bool {
        if !self.enabled || self.left == 0 || tick < self.ready {
            return false;
        }
        self.left -= 1;
        self.ready = tick + 54;
        let v = add(scale(dir, 11.5), [0., 3.3, 0.]);
        self.live.push(Live {
            at: eye,
            v,
            due: tick + FUSE,
            notified: 0,
        });
        true
    }
    pub fn enemy(&mut self, origin: V, target: V, tick: u64) {
        let delta = sub(target, origin);
        let t = (length(delta) / 9.8).clamp(0.86, 1.50);
        let mut v = scale(delta, 0.84 / t);
        v[1] = (delta[1] - 1.45) / t + 4.905 * t;
        self.live.push(Live {
            at: origin,
            v,
            due: tick + FUSE,
            notified: 0,
        });
    }
    // 只报告此刻已能感知的投掷物，不向 AI 提供投掷者、目标位置或预演后的爆点。
    // 只在引信后半程进入避险，刚出手的投掷物不能立刻令投手逃跑。
    pub(super) fn active(&self) -> bool { !self.live.is_empty() }

    pub(super) fn dangers(&self, chest: V, tick: u64) -> impl Iterator<Item = (V, u64)> + '_ {
        self.live.iter().filter_map(move |g| {
            let remaining = g.due.checked_sub(tick)?;
            (remaining <= FUSE / 2 && length(sub(chest, g.at)) < 6.
                && !obstructed(chest, g.at, &self.walls)).then_some((g.at, remaining))
        })
    }
    pub fn spatial(&self, eye: V, dir: V, at: V) -> (f32, f32, bool) {
        let delta = sub(at, eye);
        let d = length(delta);
        (
            d,
            (math::dot(axes(dir).0, delta) / d.max(0.5)).clamp(-1., 1.),
            obstructed(eye, at, &self.walls),
        )
    }
    pub fn advance(&mut self, tick: u64, eye: V, dir: V, audio: &mut GunAudio) -> Vec<V> {
        self.flashes.retain(|(_, t)| tick.saturating_sub(*t) < 90);
        let mut blasts = Vec::new();
        let right = axes(dir).0;
        self.live.retain_mut(|g| {
            g.step(&self.walls);
            if tick >= g.due {
                blasts.push(g.at);
                return false;
            }
            let delta = sub(g.at, eye);
            let d = length(delta);
            let urgency = if g.due - tick <= 40 { 2 } else { 1 };
            if d <= 7. && g.notified < urgency {
                g.notified = urgency;
                audio.warn(d, math::dot(delta, right) / d.max(0.1));
            }
            true
        });
        for &p in &blasts {
            let (d, pan, wall) = self.spatial(eye, dir, p);
            audio.blast(d, pan, wall);
            self.flashes.push((p, tick));
        }
        blasts
    }
    pub fn draw(&self, b: &mut Batch, eye: V, tick: u64) {
        for &(at, t) in &self.flashes {
            blast_fx::explosion(b, eye, at, tick.saturating_sub(t));
        }
        for g in &self.live {
            blast_fx::grenade(b, eye, g.at, g.v, g.due.saturating_sub(tick));
        }
    }
    // 屏幕外也可见。优先提示即将爆炸的一枚，保留自己反弹回来的手雷。
    pub fn warning(&self, eye: V, dir: V, tick: u64) -> Option<([f32; 2], u64, f32)> {
        let near = self
            .live
            .iter()
            .filter(|g| length(sub(g.at, eye)) <= 7.)
            .min_by_key(|g| g.due)?;
        let delta = sub(near.at, eye);
        let (right, front) = axes(dir);
        Some((
            [math::dot(delta, right), -math::dot(delta, front)],
            near.due.saturating_sub(tick),
            length(delta),
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fuse_and_warning_share_one_fixed_clock() {
        let mut f = Frags::default();
        let eye = [0., 1.6, 0.];
        let dir = [0., 0., -1.];
        f.enemy([0., 1.6, -8.], eye, 0);
        let mut audio = GunAudio::default();
        for t in 1..FUSE {
            assert!(f.advance(t, eye, dir, &mut audio).is_empty());
        }
        assert_eq!(f.warning(eye, dir, FUSE - 1).unwrap().1, 1);
        assert_eq!(f.advance(FUSE, eye, dir, &mut audio).len(), 1);
        assert!(f.warning(eye, dir, FUSE).is_none());
        assert!(f.advance(FUSE + 1, eye, dir, &mut audio).is_empty());
    }
    #[test]
    fn throw_is_bounded_and_never_crosses_thin_cover() {
        let eye = [0., 1.6, 0.];
        let dir = [0., 0., -1.];
        let mut f = Frags {
            enabled: true,
            left: 2,
            walls: vec![[[-3., 0., -2.], [3., 5., -1.97]]],
            ..Frags::default()
        };
        assert!(f.player(eye, dir, 5));
        assert!(!f.player(eye, dir, 6));
        assert!(f.spatial(eye, dir, [0., 1., -3.]).2);
        assert!(f.spatial(eye, dir, [-1., 1., 0.]).1 < 0.);
        for _ in 1..70 {
            f.live[0].step(&f.walls);
            assert!(f.live[0].at[2] > -2.)
        }
        assert!(f.player(eye, dir, 80));
        assert!(!f.player(eye, dir, 180));
    }
}
