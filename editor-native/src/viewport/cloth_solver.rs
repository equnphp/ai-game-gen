//! 以米为单位的三角布片。固定点由绑定姿态控制，速度来自前两帧位置。
//! 拓扑只在绑定时构造。单步使用调用方的暂存空间，全部约束成功后才发布位置。
use super::super::math::{Mat4, add, cross, dot, length, normalize, scale, sub};
use std::collections::{BTreeMap, BTreeSet};

type V = [f32; 3];
type Tri = [usize; 3];
const ITERATIONS: usize = 5;
const WORK: usize = 1_500_000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Capsule {
    pub a: V,
    pub b: V,
    pub radius: f32,
}

fn valid(p: V) -> bool {
    p.iter().all(|x| x.abs() <= 256.)
}

impl Capsule {
    // 两端重合即球体。落在中轴上时沿入射侧推出，避免零长度向量导致跳过碰撞。
    fn project(self, p: V, old: V, gap: f32) -> V {
        let ab = sub(self.b, self.a);
        let axis = dot(ab, ab);
        let t = if axis > 1e-12 {
            (dot(sub(p, self.a), ab) / axis).clamp(0., 1.)
        } else {
            0.
        };
        let center = add(self.a, scale(ab, t));
        let d = sub(p, center);
        let r = self.radius + gap;
        if dot(d, d) >= r * r {
            return p;
        }
        let n = normalize(d).unwrap_or_else(|| {
            let v = sub(old, center);
            let side = if axis > 1e-12 {
                sub(v, scale(ab, dot(v, ab) / axis))
            } else {
                v
            };
            normalize(side)
                .or_else(|| normalize(cross(ab, [1., 0., 0.])))
                .or_else(|| normalize(cross(ab, [0., 1., 0.])))
                .unwrap_or([1., 0., 0.])
        });
        add(center, scale(n, r))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Spring {
    i: usize,
    j: usize,
    rest: f32,
    stiffness: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Cloth {
    rest: Vec<V>,
    pinned: Vec<bool>,
    triangles: Vec<Tri>,
    neighbors: Vec<Vec<usize>>,
    springs: Vec<Spring>,
    gap: f32,
}

fn edge(i: usize, j: usize) -> [usize; 2] {
    [i.min(j), i.max(j)]
}

impl Cloth {
    /// 顶点序号与渲染网格一致。拒绝悬空顶点、退化面、重复面和三面共边。
    pub(crate) fn bind(rest: &[V], tris: &[Tri], pinned: &[bool], gap: f32) -> Option<Self> {
        let n = rest.len();
        if !(3..=2048).contains(&n)
            || pinned.len() != n
            || !(1..=4096).contains(&tris.len())
            || !(0.0001..=0.1).contains(&gap)
            || !rest.iter().copied().all(valid)
        {
            return None;
        }
        let mut seen = BTreeSet::new();
        let mut edges = BTreeMap::<[usize; 2], Option<usize>>::new();
        let mut neighbors = vec![Vec::new(); n];
        let mut springs = Vec::new();
        for &[a, b, c] in tris {
            let mut ids = [a, b, c];
            ids.sort_unstable();
            if ids[2] >= n
                || !seen.insert(ids)
                || length(cross(sub(rest[b], rest[a]), sub(rest[c], rest[a]))) < 1e-8
            {
                return None;
            }
            for (i, j, k) in [(a, b, c), (b, c, a), (c, a, b)] {
                let key = edge(i, j);
                if let Some(opp) = edges.get_mut(&key) {
                    // 两面共享一条边时，以两个对顶点之间的弦长近似弯曲阻力。
                    let l = opp.take()?;
                    if !pinned[l] || !pinned[k] {
                        springs.push(Spring {
                            i: l,
                            j: k,
                            rest: length(sub(rest[l], rest[k])),
                            stiffness: 0.055,
                        });
                    }
                } else {
                    edges.insert(key, Some(k));
                    neighbors[i].push(j);
                    neighbors[j].push(i);
                }
            }
        }
        for adj in &mut neighbors {
            if adj.is_empty() {
                return None;
            }
            adj.sort_unstable();
        }
        for ([i, j], _) in edges {
            if pinned[i] && pinned[j] {
                continue;
            }
            let d = sub(rest[i], rest[j]);
            let len = length(d);
            if len < 1e-5 {
                return None;
            }
            // 锚点间的斜向拉条放软，避免一步把悬挂布片拉回绑定姿态。
            let stiffness = if pinned[i] != pinned[j] && d[1].abs() < len * 0.93 {
                0.14
            } else {
                0.78
            };
            springs.push(Spring {
                i,
                j,
                rest: len,
                stiffness,
            });
        }
        Some(Self {
            rest: rest.to_vec(),
            pinned: pinned.to_vec(),
            triangles: tris.to_vec(),
            neighbors,
            springs,
            gap,
        })
    }
    fn weight(&self, i: usize) -> f32 {
        if self.pinned[i] { 0. } else { 1. }
    }
    fn adjacent(&self, i: usize, j: usize) -> bool {
        i == j || self.neighbors[i].binary_search(&j).is_ok()
    }

    fn relax(&self, p: &mut [V], s: Spring) {
        let d = sub(p[s.j], p[s.i]);
        let len = length(d);
        let Some(dir) = normalize(d).or_else(|| normalize(sub(self.rest[s.j], self.rest[s.i])))
        else {
            return;
        };
        let (wi, wj) = (self.weight(s.i), self.weight(s.j));
        let correction = scale(dir, (len - s.rest) * s.stiffness / (wi + wj));
        p[s.i] = add(p[s.i], scale(correction, wi));
        p[s.j] = sub(p[s.j], scale(correction, wj));
    }

    /// 60 Hz 固定步。输入位置、惯性和碰撞体都在同一局部坐标系，固定点位置可随骨架更新。
    /// order 为排序暂存，old 与 next 为候选步，失败不写回当前帧。
    pub(crate) fn step(
        &self,
        points: &mut [V],
        previous: &mut [V],
        delta: Mat4,
        gravity: V,
        bodies: &[Capsule],
        next: &mut [V],
        old: &mut [V],
        order: &mut [usize],
    ) -> Option<()> {
        let n = self.rest.len();
        if [
            points.len(),
            previous.len(),
            next.len(),
            old.len(),
            order.len(),
        ]
        .iter()
        .any(|&m| m != n)
            || !valid(gravity)
            || !delta.is_finite()
            || delta.0[3] != 0.
            || delta.0[7] != 0.
            || delta.0[11] != 0.
            || (delta.0[15] - 1.).abs() > 1e-5
            || delta.inverse().is_none()
            || bodies.len() > 24
            || bodies
                .iter()
                .any(|b| !valid(b.a) || !valid(b.b) || !(0.0001..=16.).contains(&b.radius))
            || !points.iter().chain(previous.iter()).copied().all(valid)
        {
            return None;
        }
        for i in 0..n {
            if self.pinned[i] {
                old[i] = points[i];
                next[i] = points[i];
            } else {
                old[i] = delta.transform_point(points[i]);
                let v = delta.transform_dir(sub(points[i], previous[i]));
                next[i] = add(old[i], add(scale(v, 0.84), scale(gravity, 1. / 3600.)));
                if !valid(old[i]) || !valid(next[i]) {
                    return None;
                }
            }
        }
        let mut budget = WORK;
        for round in 0..ITERATIONS {
            for k in 0..self.springs.len() {
                let index = if round % 2 == 0 {
                    k
                } else {
                    self.springs.len() - 1 - k
                };
                self.relax(next, self.springs[index]);
            }
            self.contacts(next, old, order, &mut budget)?;
            for (i, p) in next.iter_mut().enumerate() {
                if self.pinned[i] {
                    continue;
                }
                for body in bodies {
                    *p = body.project(*p, old[i], self.gap);
                }
                if !valid(*p) {
                    return None;
                }
            }
        }
        points.copy_from_slice(next);
        previous.copy_from_slice(old);
        Some(())
    }

    /// 选择跨度最大的轴划分空间。只检查投影区间相交的候选，最坏情况达到预算时弃帧。
    fn contacts(
        &self,
        p: &mut [V],
        old: &[V],
        order: &mut [usize],
        work: &mut usize,
    ) -> Option<()> {
        let mut low = p[0];
        let mut high = p[0];
        for (i, v) in p.iter().enumerate() {
            order[i] = i;
            for d in 0..3 {
                low[d] = low[d].min(v[d]);
                high[d] = high[d].max(v[d]);
            }
        }
        let size = sub(high, low);
        let axis = (0..3).max_by(|&i, &j| size[i].total_cmp(&size[j]))?;
        order.sort_unstable_by(|&i, &j| p[i][axis].total_cmp(&p[j][axis]).then(i.cmp(&j)));
        let gap = 2. * self.gap;
        // 保存本轮投影快照。接触修正后位置会变化，不能再按修正后的值对旧排序做二分。
        let mut projection = [0.; 2048];
        for (k, &i) in order.iter().enumerate() {
            projection[k] = p[i][axis];
        }
        let projection = &projection[..order.len()];
        for (k, &i) in order.iter().enumerate() {
            for l in k + 1..order.len() {
                if projection[l] > projection[k] + gap {
                    break;
                }
                *work = work.checked_sub(1)?;
                let j = order[l];
                let d = sub(p[i], p[j]);
                if dot(d, d) >= gap * gap || self.adjacent(i, j) {
                    continue;
                }
                let (wi, wj) = (self.weight(i), self.weight(j));
                if wi + wj == 0. {
                    continue;
                }
                let normal = normalize(d)
                    .or_else(|| normalize(sub(old[i], old[j])))
                    .unwrap_or([1., 0., 0.]);
                let correction = scale(normal, (gap - length(d)) / (wi + wj));
                p[i] = add(p[i], scale(correction, wi));
                p[j] = sub(p[j], scale(correction, wj));
            }
        }
        // 末帧投影排序沿用静态快照，最大位移仅作粗筛，精筛核对两侧的扫掠范围。
        let travel = order
            .iter()
            .enumerate()
            .map(|(k, &i)| (projection[k] - old[i][axis]).abs())
            .fold(0., f32::max);
        for &[a, b, c] in &self.triangles {
            let lo: V = std::array::from_fn(|d| {
                p[a][d]
                    .min(p[b][d])
                    .min(p[c][d])
                    .min(old[a][d])
                    .min(old[b][d])
                    .min(old[c][d])
                    - gap
            });
            let hi: V = std::array::from_fn(|d| {
                p[a][d]
                    .max(p[b][d])
                    .max(p[c][d])
                    .max(old[a][d])
                    .max(old[b][d])
                    .max(old[c][d])
                    + gap
            });
            let start = projection.partition_point(|&v| v < lo[axis] - travel);
            let end = projection.partition_point(|&v| v <= hi[axis] + travel);
            for &i in &order[start..end] {
                *work = work.checked_sub(1)?;
                if (0..3).any(|d| p[i][d].max(old[i][d]) < lo[d] || p[i][d].min(old[i][d]) > hi[d])
                    || [a, b, c].iter().any(|&j| self.adjacent(i, j))
                {
                    continue;
                }
                if self.face_crossing(p, old, [i, a, b, c], work)? {
                    continue;
                }
                let Some(bary) = closest(p[i], p[a], p[b], p[c]) else {
                    continue;
                };
                let blend = |x: &[V]| {
                    add(
                        add(scale(x[a], bary[0]), scale(x[b], bary[1])),
                        scale(x[c], bary[2]),
                    )
                };
                let diff = sub(p[i], blend(p));
                if dot(diff, diff) >= gap * gap {
                    continue;
                }
                let Some(normal) = normalize(cross(sub(p[b], p[a]), sub(p[c], p[a]))) else {
                    continue;
                };
                let old_side = dot(sub(old[i], blend(old)), normal);
                // 一步内轻微穿过面时保留来侧。边缘接触仍按最近点分开。
                let side = if old_side < 0. {
                    scale(normal, -1.)
                } else {
                    normal
                };
                let n = if old_side.abs() > 1e-6 && bary.iter().all(|&x| x > 1e-5) {
                    side
                } else {
                    normalize(diff).unwrap_or(side)
                };
                // 最近点按重心系数分摊反作用，固定端的逆质量为零。
                let ids = [i, a, b, c];
                let g = [1., -bary[0], -bary[1], -bary[2]];
                self.separate(p, ids, g, scale(n, gap - dot(n, diff)));
            }
        }
        self.edge_contacts(p, old, axis, order, work)
    }
    // 顶点在一步内穿透整片三角形，即使末端距离超过厚度，也要将它推回来侧。
    fn face_crossing(
        &self,
        p: &mut [V],
        old: &[V],
        ids: [usize; 4],
        work: &mut usize,
    ) -> Option<bool> {
        let pose = |t: f32| ids.map(|i| add(old[i], scale(sub(p[i], old[i]), t)));
        let plane = |[q, a, b, c]: [V; 4]| {
            let n = normalize(cross(sub(b, a), sub(c, a)))?;
            Some((dot(n, sub(q, a)), n))
        };
        let (Some((before, n0)), Some((after, n1))) = (plane(pose(0.)), plane(pose(1.))) else {
            return Some(false);
        };
        if before * after >= 0. || before.abs() < 1e-7 || dot(n0, n1) <= 0. {
            return Some(false);
        }
        *work = work.checked_sub(10)?;
        let (mut lo, mut hi) = (0., 1.);
        for _ in 0..10 {
            let mid = (lo + hi) * 0.5;
            let Some((s, _)) = plane(pose(mid)) else {
                return Some(false);
            };
            if s * before > 0. { lo = mid } else { hi = mid }
        }
        let [q, a, b, c] = pose((lo + hi) * 0.5);
        let Some(w) = closest(q, a, b, c) else {
            return Some(false);
        };
        if w.iter().any(|&x| x <= 1e-5) {
            return Some(false);
        }
        let g = [1., -w[0], -w[1], -w[2]];
        self.separate(
            p,
            ids,
            g,
            scale(n1, before.signum() * self.gap * 2. - after),
        );
        Some(true)
    }

    /// 长边从中间交叉时，端点可能全部远离另一块布。每条边只从投影较小的端点进入扫描。
    fn edge_contacts(
        &self,
        p: &mut [V],
        old: &[V],
        axis: usize,
        order: &mut [usize],
        work: &mut usize,
    ) -> Option<()> {
        let gap = self.gap * 2.;
        let mut ranges = [[0.; 2]; 2048];
        let mut rank = [0u16; 2048];
        for i in 0..p.len() {
            ranges[i] = [old[i][axis].min(p[i][axis]), old[i][axis].max(p[i][axis])];
        }
        order.sort_unstable_by(|&a, &b| ranges[a][0].total_cmp(&ranges[b][0]).then(a.cmp(&b)));
        for (k, &i) in order.iter().enumerate() {
            rank[i] = k as u16;
        }
        for (k, &a) in order.iter().enumerate() {
            for &b in &self.neighbors[a] {
                if rank[b] < rank[a] {
                    continue;
                }
                let end = ranges[a][1].max(ranges[b][1]) + gap;
                for &c in &order[k + 1..] {
                    if ranges[c][0] > end {
                        break;
                    }
                    *work = work.checked_sub(1)?;
                    if self.adjacent(a, c) || self.adjacent(b, c) {
                        continue;
                    }
                    for &d in &self.neighbors[c] {
                        *work = work.checked_sub(1)?;
                        if rank[d] < rank[c] || self.adjacent(a, d) || self.adjacent(b, d) {
                            continue;
                        }
                        let ids = [a, b, c, d];
                        if ids.iter().all(|&i| self.pinned[i]) {
                            continue;
                        }
                        if (0..3).any(|k| {
                            let extent = |x: usize, y: usize| {
                                let v = [old[x][k], p[x][k], old[y][k], p[y][k]];
                                [
                                    v.into_iter().fold(f32::INFINITY, f32::min),
                                    v.into_iter().fold(f32::NEG_INFINITY, f32::max),
                                ]
                            };
                            let x = extent(a, b);
                            let y = extent(c, d);
                            x[1] + gap < y[0] || y[1] + gap < x[0]
                        }) {
                            continue;
                        }
                        self.edge_pair(p, old, ids, work)?;
                    }
                }
            }
        }
        Some(())
    }

    fn edge_pair(&self, p: &mut [V], old: &[V], ids: [usize; 4], work: &mut usize) -> Option<()> {
        let gap = self.gap * 2.;
        let pose = |t: f32| ids.map(|i| add(old[i], scale(sub(p[i], old[i]), t)));
        let line = |[a, b, c, d]: [V; 4]| {
            let n = normalize(cross(sub(b, a), sub(d, c)))?;
            Some((dot(n, sub(a, c)), n))
        };
        let Some((dist, n)) = line(pose(1.)) else {
            return Some(());
        };
        let first = line(pose(0.));
        // 单步穿越检测。用实际相交时刻的线段参数做约束，排除只在延长线上相交的情形。
        let mut contact = 1.;
        if let Some((before, previous_normal)) = first
            && before * dist < 0.
            && dot(n, previous_normal) > 0.
            && before.abs() > 1e-7
        {
            *work = work.checked_sub(10)?;
            let (mut lo, mut hi) = (0., 1.);
            for _ in 0..10 {
                let mid = (lo + hi) * 0.5;
                let Some((s, _)) = line(pose(mid)) else {
                    return Some(());
                };
                if s * before > 0. { lo = mid } else { hi = mid }
            }
            contact = (lo + hi) * 0.5;
        } else if dist.abs() >= gap {
            return Some(());
        }
        let [a, b, c, d] = pose(contact);
        let u = sub(b, a);
        let v = sub(d, c);
        let w = cross(u, v);
        let area = dot(w, w);
        if area < 1e-14 {
            return Some(());
        }
        let s = dot(cross(sub(c, a), v), w) / area;
        let t = dot(cross(sub(c, a), u), w) / area;
        if !(0.00001..0.99999).contains(&s) || !(0.00001..0.99999).contains(&t) {
            return Some(());
        }
        let g = [1. - s, s, t - 1., -t];
        let blend = |x: &[V]| (0..4).fold([0.; 3], |sum, j| add(sum, scale(x[ids[j]], g[j])));
        let mut normal = normalize(w)?;
        let prior = dot(normal, blend(old));
        if prior < 0. || (prior == 0. && dist < 0.) {
            normal = scale(normal, -1.)
        }
        let correction = gap - dot(normal, blend(p));
        if correction > 0. {
            self.separate(p, ids, g, scale(normal, correction))
        }
        Some(())
    }

    fn separate(&self, p: &mut [V], ids: [usize; 4], g: [f32; 4], displacement: V) {
        let mass = (0..4)
            .map(|j| self.weight(ids[j]) * g[j] * g[j])
            .sum::<f32>();
        if mass <= 1e-8 {
            return;
        }
        let fix = scale(displacement, 1. / mass);
        for j in 0..4 {
            let i = ids[j];
            p[i] = add(p[i], scale(fix, self.weight(i) * g[j]));
        }
    }
}
// 点到三角形的最近点重心坐标。包括三条边、三个顶点和内部投影。
fn closest(p: V, a: V, b: V, c: V) -> Option<V> {
    let (ab, ac) = (sub(b, a), sub(c, a));
    if length(cross(ab, ac)) < 1e-9 {
        return None;
    }
    let project = |v| [dot(ab, sub(v, a)), dot(ac, sub(v, a))];
    let [u, v] = project(p);
    let (x, y) = (u - dot(ab, ab), v - dot(ab, ac));
    let (s, t) = (u - dot(ac, ab), v - dot(ac, ac));
    if u <= 0. && v <= 0. {
        return Some([1., 0., 0.]);
    }
    if x >= 0. && y <= x {
        return Some([0., 1., 0.]);
    }
    if t >= 0. && s <= t {
        return Some([0., 0., 1.]);
    }
    let (wa, wb, wc) = (x * t - s * y, s * v - u * t, u * y - x * v);
    if wc <= 0. && u >= 0. && x <= 0. {
        let q = u / (u - x);
        return Some([1. - q, q, 0.]);
    }
    if wb <= 0. && v >= 0. && t <= 0. {
        let q = v / (v - t);
        return Some([1. - q, 0., q]);
    }
    if wa <= 0. && y >= x && s >= t {
        let q = (y - x) / (y - x + s - t);
        return Some([0., 1. - q, q]);
    }
    Some(scale([wa, wb, wc], 1. / (wa + wb + wc)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn solve<const N: usize>(
        c: &Cloth,
        p: &mut [V; N],
        v: &mut [V; N],
        b: &[Capsule],
    ) -> Option<()> {
        c.step(
            p,
            v,
            Mat4::IDENTITY,
            [0., -9.81, 0.],
            b,
            &mut [[0.; 3]; N],
            &mut [[0.; 3]; N],
            &mut [0; N],
        )
    }

    #[test]
    fn gravity_pin_and_bend() {
        let mut p = [[0., 0., 0.], [0.2, 0., 0.], [0., 0., 0.2], [0.2, 0., 0.2]];
        let mut v = p;
        let cloth = Cloth::bind(
            &p,
            &[[0, 1, 2], [1, 3, 2]],
            &[true, true, false, false],
            0.002,
        )
        .unwrap();
        assert!(cloth.springs.iter().any(|s| edge(s.i, s.j) == [0, 3]));
        let fixed = [p[0], p[1]];
        for _ in 0..90 {
            solve(&cloth, &mut p, &mut v, &[]).unwrap();
        }
        assert_eq!(fixed, [p[0], p[1]]);
        assert!(p[2][1] < -0.01 && p[3][1] < -0.01);
        assert!((length(sub(p[0], p[2])) - 0.2).abs() < 0.01);
    }

    #[test]
    fn sphere_capsule_and_reject_without_publication() {
        let mut p = [[0., 0., 0.], [0.1, 0., 0.], [0., 0., 0.1]];
        let mut v = p;
        let c = Cloth::bind(&p, &[[0, 1, 2]], &[false; 3], 0.002).unwrap();
        let ball = Capsule {
            a: [0.; 3],
            b: [0.; 3],
            radius: 0.03,
        };
        let tube = Capsule {
            a: [0.1, -0.1, 0.],
            b: [0.1, 0.1, 0.],
            radius: 0.02,
        };
        solve(&c, &mut p, &mut v, &[ball, tube]).unwrap();
        assert!(length(p[0]) > 0.0319);
        assert!(length([p[1][0] - 0.1, 0., p[1][2]]) > 0.0219);
        let before = (p, v);
        assert!(
            solve(
                &c,
                &mut p,
                &mut v,
                &[Capsule {
                    radius: f32::NAN,
                    ..tube
                }]
            )
            .is_none()
        );
        assert_eq!(before, (p, v));
        assert!(Cloth::bind(&p, &[[0, 1, 3]], &[true; 3], 0.002).is_none());
        assert!(Cloth::bind(&p, &[[0, 1, 2], [2, 1, 0]], &[true; 3], 0.002).is_none());
    }

    #[test]
    fn nonadjacent_layers_touch_face_and_vertex() {
        let mut p = [
            [-0.15, 0., -0.1],
            [0.15, 0., -0.1],
            [0., 0., 0.15],
            [0., 0.001, 0.],
            [0.15, 0.001, -0.1],
            [0.12, 0.001, 0.15],
        ];
        let c = Cloth::bind(
            &p,
            &[[0, 1, 2], [3, 4, 5]],
            &[true, true, true, false, false, false],
            0.004,
        )
        .unwrap();
        let old = p;
        let mut v = p;
        solve(&c, &mut p, &mut v, &[]).unwrap();
        assert_eq!(&p[..3], &old[..3]);
        assert!(p[3][1] > 0.0079);
        assert!(length(sub(p[4], p[1])) > 0.0079);
        assert!(c.contacts(&mut p, &old, &mut [0; 6], &mut 0usize).is_none());
    }

    #[test]
    fn long_crossed_edges_separate_even_with_stationary_endpoints_on_one_edge() {
        let old = [
            [-1., 0., 0.],
            [1., 0., 0.],
            [0., 0., -0.3],
            [0., 0.06, -1.],
            [0., 0.06, 1.],
            [0.2, 0.06, 0.],
        ];
        let cloth = Cloth::bind(
            &old,
            &[[0, 1, 2], [3, 4, 5]],
            &[true, true, true, false, false, false],
            0.004,
        )
        .unwrap();
        for h in [0., 0.001, -0.07] {
            let mut p = old;
            for v in &mut p[3..] {
                v[1] = h;
            }
            let mut budget = WORK;
            cloth
                .edge_contacts(&mut p, &old, 0, &mut [0, 1, 2, 3, 4, 5], &mut budget)
                .unwrap();
            assert_eq!(p[..3], old[..3]);
            assert!((p[3][1] + p[4][1]) * 0.5 >= 0.00799);
            assert!(budget < WORK);
        }
        let mut p = old;
        p[3][0] = 2.;
        p[4][0] = 2.;
        p[3][1] = -0.01;
        p[4][1] = -0.01;
        let mut v = p;
        v[3][1] = 0.01;
        v[4][1] = 0.01;
        let unchanged = p;
        cloth
            .edge_pair(&mut p, &v, [0, 1, 3, 4], &mut WORK.clone())
            .unwrap();
        assert_eq!(p, unchanged);
    }
    #[test]
    fn point_crossing_full_triangle_in_one_tick_keeps_entry_side() {
        let old = [
            [0., -0.1, -0.1],
            [0., 0.2, -0.1],
            [0., 0., 0.2],
            [0.4, 0., 0.],
            [0.4, 0.5, 0.],
            [0.4, 0., 0.5],
        ];
        let cloth = Cloth::bind(
            &old,
            &[[0, 1, 2], [3, 4, 5]],
            &[true, true, true, false, false, false],
            0.004,
        )
        .unwrap();
        let mut p = old;
        p[3][0] = -0.4;
        let mut budget = WORK;
        cloth
            .contacts(&mut p, &old, &mut [0; 6], &mut budget)
            .unwrap();
        assert!(p[3][0] >= 0.00799);
        assert_eq!(&p[..3], &old[..3]);
        assert!(
            cloth
                .face_crossing(
                    &mut {
                        let mut q = old;
                        q[3][0] = -0.4;
                        q
                    },
                    &old,
                    [3, 0, 1, 2],
                    &mut 3
                )
                .is_none()
        );
    }
}
