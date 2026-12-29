//! 标准十一骨仍负责主体。四个独立末端只扩展运行时蒙皮矩阵，不改变 OBJ、BVH 或工程合同。
use super::{Influence, Mat4, V};
use crate::{
    asset3d::skin::{Skin, Vertex},
    viewport::math::{self, Quat, add, sub},
};
#[path = "fps/sentinel/palm_fit.rs"]
mod palm_fit;
pub(in crate::viewport) const PARENT: [usize; 4] = [4, 6, 8, 10];
pub(in crate::viewport) const COUNT: usize = 11 + PARENT.len();
pub(in crate::viewport) struct Ends {
    pub(in crate::viewport) pivot: [V; 4],
    direction: [V; 4],
}
impl Ends {
    pub(in crate::viewport) fn fit(rig: &Skin) -> Option<Self> {
        if rig.joints.len() != 11 {
            return None;
        }
        let mut base = [[0.; 3]; 11];
        for (i, j) in rig.joints.iter().enumerate() {
            base[i] = add(j.parent.map_or([0.; 3], |p| base[p]), j.rest.translation)
        }
        let mut pivot = [[0.; 3]; 4];
        let mut direction = [[0.; 3]; 4];
        for (i, &k) in PARENT.iter().enumerate() {
            pivot[i] = if i < 2 {
                let points: Vec<_> = rig
                    .vertices
                    .iter()
                    .filter(|v| v.joints[0] == k)
                    .map(|v| v.position)
                    .collect();
                palm_fit::center(&points, base[k], if i == 0 { -1. } else { 1. })?
            } else {
                [base[k][0], 0.13, 0.]
            };
            direction[i] = math::normalize(sub(pivot[i], base[k]))?;
        }
        Some(Self { pivot, direction })
    }
    pub(in crate::viewport) fn influence(&self, v: &Vertex) -> Influence {
        let mut out = Influence {
            joints: v.joints.map(|k| k as u8),
            weights: v.weights,
        };
        let Some(i) = PARENT.iter().position(|&j| j == v.joints[0]) else {
            return out;
        };
        // 在腕踝附近连续分配主骨权重。共用顶点只由绑定位置决定，不依赖所属命中分区。
        let t = math::dot(sub(v.position, self.pivot[i]), self.direction[i]);
        let k = if i < 2 {
            (t + 0.09) / 0.08
        } else {
            (t + 0.05) / 0.08
        }
        .clamp(0., 1.);
        if k <= 0. {
            return out;
        }
        let w = out.weights[0] * k * k * (3. - 2. * k);
        out.weights[0] -= w;
        // 自动绑定已按权重降序。让最弱的第四个影响归到原来的主骨，维持四影响上限。
        out.weights[0] += out.weights[3];
        out.weights[3] = w;
        out.joints[3] = (11 + i) as u8;
        out
    }
}
pub(in crate::viewport) fn rotate_tip(parent: Mat4, anchor: V, delta: Quat) -> Mat4 {
    let p = parent.transform_point(anchor);
    Mat4::translation(p) * delta.to_mat4() * Mat4::translation(math::scale(p, -1.)) * parent
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::asset3d::skin::{Performance, rig_fixture};
    #[test]
    fn fitted_tips_share_pivots_and_preserve_weight() {
        let mut rig = Performance::import(Some(&rig_fixture()), None).unwrap().rig;
        let fit = Ends::fit(&rig).unwrap();
        rig.vertices.reverse();
        let reverse = Ends::fit(&rig).unwrap();
        for i in 0..4 {
            let p = fit.pivot[i];
            assert!(math::length(sub(p, reverse.pivot[i])) < 0.0001);
            let parent = Mat4::translation([3., -2., 4.]) * Quat::from_axis_x(1.).to_mat4();
            let rotated = rotate_tip(parent, p, Quat::from_axis_x(0.7));
            assert!(
                math::length(sub(parent.transform_point(p), rotated.transform_point(p))) < 0.00001
            );
        }
        let mut counts = [0; 4];
        for v in &rig.vertices {
            let inf = fit.influence(v);
            assert!((inf.weights.iter().sum::<f32>() - 1.).abs() < 0.00001);
            if inf.joints[3] >= 11 && inf.weights[3] > 0.8 {
                counts[inf.joints[3] as usize - 11] += 1;
            }
        }
        assert!(counts.into_iter().all(|n| n > 100), "{counts:?}");
    }
}
