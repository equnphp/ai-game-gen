//! 仅提交给 GPU 的短时效果。实例既不占场景槽位，也不改动拾取、阴影与物理列表。
pub(super) const STRIDE: usize = 80;
// 16 个材质接触点和最多 32 条弹道各自保留预算，避免密集交火挤掉曳光。
pub(super) const LIMIT: usize = 16 * 16 + 32 * 6;
pub(super) type V = [f32; 3];

#[repr(u8)]
#[derive(Clone, Copy)]
pub(super) enum Style {
    Concrete,
    Metal,
    Spark,
    Chip,
    Flash,
    Mist,
    Flame,
}

pub(super) struct Quad {
    pub origin: V,
    pub u: V,
    pub v: V,
    pub clip: [f32; 4],
    pub color: V,
    pub alpha: f32,
    pub style: Style,
    pub seed: f32,
}

pub(super) struct Batch(Vec<u8>);

impl Default for Batch {
    fn default() -> Self {
        Self(Vec::with_capacity(STRIDE * LIMIT))
    }
}
impl Batch {
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn push(&mut self, quad: Quad) {
        if self.0.len() >= LIMIT * STRIDE || quad.alpha <= 0. {
            return;
        }
        // 与 WGSL 的五个 vec4 同序，始终完整写入或整体丢弃一个实例。
        let row = |v: V, w| [v[0], v[1], v[2], w];
        let fields = [
            row(quad.origin, quad.style as u8 as f32),
            row(quad.u, quad.alpha),
            row(quad.v, quad.seed),
            quad.clip,
            row(quad.color, 0.),
        ];
        if fields.iter().flatten().all(|v| v.is_finite()) {
            for value in fields.into_iter().flatten() {
                self.0.extend_from_slice(&value.to_le_bytes());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_capacity_and_full_rows() {
        let mut batch = Batch::default();
        let q = |alpha| Quad {
            origin: [0.; 3],
            u: [1., 0., 0.],
            v: [0., 1., 0.],
            clip: [-1., -1., 1., 1.],
            color: [1.; 3],
            alpha,
            style: Style::Metal,
            seed: 0.,
        };
        batch.push(q(f32::NAN));
        batch.push(q(0.));
        assert!(batch.bytes().is_empty());
        for _ in 0..LIMIT + 1 {
            batch.push(q(1.));
        }
        assert_eq!(batch.bytes().len(), LIMIT * STRIDE);
        assert_eq!(&batch.bytes()[12..16], &1f32.to_le_bytes());
        batch.clear();
        assert!(batch.bytes().is_empty());
    }
}
