//! 远景只提供视觉延伸，不能把粗网格当作碰撞、拾取或通行凭据。
//! 四个独立网格让剔除器直接跳过镜头外、近场光线范围外的整条边。
use super::super::budget::Tier;
use super::{Cell, DrawObject, Mesh, SIDE, Spec, object, terrain};
use std::collections::BTreeMap;

const EXTENT: i32 = 5;
#[derive(Clone, Copy)]
struct Sample {
    y: f32,
    normal: [f32; 3],
}
#[derive(Default)]
pub(super) struct Horizon {
    key: Option<(Cell, i32)>,
    samples: BTreeMap<Cell, Sample>,
    parts: Vec<DrawObject>,
}

#[derive(Default)]
struct Strip {
    mesh: Mesh,
    ids: BTreeMap<Cell, u32>,
}

impl Strip {
    fn index(&mut self, c: Cell, sample: &mut impl FnMut(Cell) -> Sample) -> u32 {
        *self.ids.entry(c).or_insert_with(|| {
            let s = sample(c);
            let id = self.mesh.positions.len() as u32;
            self.mesh.positions.push([c.0 as f32, s.y, c.1 as f32]);
            self.mesh.normals.push(s.normal);
            id
        })
    }

    // 远景方格最多一条边与活动圈相邻。将这条边细分到一米，避免粗三角形
    // 与活动圈之间形成 T 型裂缝，其余三边保持与相邻粗网格一致。
    fn patch(
        &mut self,
        corners: [Cell; 4],
        detailed: Option<usize>,
        sample: &mut impl FnMut(Cell) -> Sample,
    ) {
        let start = detailed.unwrap_or(0);
        let [a, b, c, d]: [Cell; 4] = std::array::from_fn(|i| corners[(i + start) % 4]);
        let [mut last, end, far, pivot] = [a, b, c, d].map(|p| self.index(p, sample));
        if detailed.is_some() {
            let dx = b.0 - a.0;
            let dz = b.1 - a.1;
            for t in 1..(dx.abs() + dz.abs()) {
                let p = (a.0 + t * dx.signum(), a.1 + t * dz.signum());
                let id = self.index(p, sample);
                self.mesh.indices.extend([last, id, pivot]);
                last = id;
            }
        }
        self.mesh
            .indices
            .extend([last, end, pivot, pivot, end, far]);
    }
}

fn cuts(k: i32, bound: i32, step: i32) -> Vec<i32> {
    // 负向边界与正向边界都按原世界整数格裁剪，不把半径向上取整到整块。
    let lo = (k - EXTENT) * SIDE;
    let hi = (k + EXTENT + 1) * SIDE;
    let mut values: Vec<_> = (lo..=hi)
        .step_by(step as usize)
        .map(|p| p.clamp(-bound, bound))
        .collect();
    values.dedup();
    values
}

impl Horizon {
    pub fn parts(&mut self, w: &Spec, center: Cell, tier: Tier) -> &[DrawObject] {
        let step = if tier == Tier::Full { SIDE / 2 } else { SIDE };
        let key = Some((center, step));
        if self.key == key {
            return &self.parts;
        }
        self.key = key;
        let (a, b) = center;
        let (left, right) = ((a - 2) * SIDE, (a + 3) * SIDE);
        let (top, bottom) = ((b - 2) * SIDE, (b + 3) * SIDE);
        let xs = cuts(a, w.bound(), step);
        let zs = cuts(b, w.bound(), step);
        let mut strips: [Strip; 4] = std::array::from_fn(|_| Strip::default());
        let mut samples = BTreeMap::new();
        // 只保留新窗口使用的采样。折返或换档可复用同一配方的顶点，不按走过的距离累积。
        let mut sample = |c: Cell| {
            *samples.entry(c).or_insert_with(|| {
                self.samples.get(&c).copied().unwrap_or_else(|| Sample {
                    y: terrain::height(w.seed, c.0 as f32, c.1 as f32),
                    normal: terrain::normal(w.seed, c.0 as f32, c.1 as f32),
                })
            })
        };
        for x in xs.windows(2) {
            let (x0, x1) = (x[0], x[1]);
            for z in zs.windows(2) {
                let (z0, z1) = (z[0], z[1]);
                let aligned = x0 >= left && x1 <= right;
                let (part, edge) = if z1 <= top {
                    (0, (z1 == top && aligned).then_some(1))
                } else if z0 >= bottom {
                    (1, (z0 == bottom && aligned).then_some(3))
                } else if x1 <= left {
                    (2, (x1 == left).then_some(2))
                } else if x0 >= right {
                    (3, (x0 == right).then_some(0))
                } else {
                    continue;
                };
                strips[part].patch([(x0, z0), (x0, z1), (x1, z1), (x1, z0)], edge, &mut sample);
            }
        }
        self.samples = samples;
        self.parts = strips
            .into_iter()
            .filter(|s| !s.mesh.indices.is_empty())
            .map(|s| {
                let mut o = object(s.mesh, [0.55, 0.76, 0.40]);
                o.kind = "soil".into();
                o
            })
            .collect();
        &self.parts
    }
}
#[cfg(test)]
mod tests {
    use super::super::super::data::fixture;
    use super::*;

    #[test]
    fn projected_area_covers_exact_annulus_even_at_clipped_negative_coordinates() {
        for radius in [16, 17, 35, 81, 128, 511, 512] {
            let mut w = fixture();
            w.radius = radius;
            let r = w.bound();
            let mut far = Horizon::default();
            for (a, b) in [
                (0, 0),
                (-1, 2),
                ((-r + 1).div_euclid(SIDE), (r - 1).div_euclid(SIDE)),
                (1, 0),
            ] {
                if a * SIDE > r || b * SIDE > r {
                    continue;
                }
                for tier in [Tier::Full, Tier::Balanced, Tier::Lean] {
                    let mut surface = 0;
                    let mut faces = 0;
                    for part in far.parts(&w, (a, b), tier) {
                        let mesh = part.shape.mesh().unwrap();
                        assert!(mesh.is_valid());
                        for &[x, h, z] in &mesh.positions {
                            assert!(x.abs() <= r as f32 && z.abs() <= r as f32);
                            assert_eq!(h, terrain::height(w.seed, x, z));
                        }
                        for tri in mesh.indices.chunks_exact(3) {
                            let [p, q, s] =
                                [tri[0], tri[1], tri[2]].map(|n| mesh.positions[n as usize]);
                            let twice =
                                (q[2] - p[2]) * (s[0] - p[0]) - (q[0] - p[0]) * (s[2] - p[2]);
                            assert!(twice > 0.);
                            surface += twice as i32;
                            faces += 1;
                        }
                    }
                    let span =
                        |k: i32, n: i32| ((k + n + 1) * SIDE).min(r) - ((k - n) * SIDE).max(-r);
                    assert_eq!(
                        surface,
                        2 * (span(a, EXTENT) * span(b, EXTENT) - span(a, 2) * span(b, 2))
                    );
                    assert!(faces <= 1048);
                    assert!(far.samples.len() <= 768);
                }
            }
        }
    }
}
