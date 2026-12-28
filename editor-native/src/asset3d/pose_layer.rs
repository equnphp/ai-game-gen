//! 局部骨骼姿态的分层混合器：把一层姿态按全局强度与每骨遮罩叠加到基础姿态上。
//! 复用父模块 skin 的 Transform / interpolate / transform_valid / MAX_JOINTS，不引入新依赖。
use super::*;

/// 逐骨混合 layer 到 base：每骨真实权重为 amount*mask[i]；
/// 旋转走 interpolate 的最短弧四元数插值，平移走线性插值。
/// 约束：三切片同长、非空且不超过 MAX_JOINTS；amount 与 mask 均须有限且在 [0,1]；
/// 非法输入（含权重为 0 的骨骼）整体拒绝，不做静默降级；输出逐骨复检合法性；
/// 非单位但有限非零的四元数沿用 transform_valid 的归一化语义。
/// 函数为纯计算：输入是只读切片，失败返回 Err 且不修改任何输入。
pub(super) fn blend(
    base: &[Transform],
    layer: &[Transform],
    mask: &[f32],
    amount: f32,
) -> Result<Vec<Transform>, &'static str> {
    if base.is_empty() || base.len() != layer.len() || base.len() != mask.len() {
        return Err("SKIN_POSE");
    }
    if base.len() > MAX_JOINTS {
        return Err("SKIN_LIMIT_OR_INDEX");
    }
    if !amount.is_finite() || !(0. ..=1.).contains(&amount) {
        return Err("SKIN_WEIGHT");
    }
    if !finite(mask) || mask.iter().any(|&m| !(0. ..=1.).contains(&m)) {
        return Err("SKIN_WEIGHT");
    }
    for (b, l) in base.iter().zip(layer) {
        transform_valid(*b)?;
        transform_valid(*l)?;
    }
    let mut out = Vec::with_capacity(base.len());
    for ((b, l), &m) in base.iter().zip(layer).zip(mask) {
        let blended = interpolate(*b, *l, amount * m)?;
        transform_valid(blended)?;
        out.push(blended);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(translation: Vec3, rotation: [f32; 4]) -> Transform {
        Transform {
            translation,
            rotation,
        }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    // 局部遮罩：mask=1 的骨骼取层姿态，mask=0 的骨骼保持基础姿态
    #[test]
    fn mask_selects_per_bone() {
        let base = [t([0., 0., 0.], [0., 0., 0., 1.]); 3];
        let layer = [t([1., 0., 0.], axis_x(0.5)); 3];
        let out = blend(&base, &layer, &[1., 0., 1.], 1.).unwrap();
        assert_eq!(out[0].translation, [1., 0., 0.]);
        assert_eq!(out[1].translation, [0., 0., 0.]);
        assert_eq!(out[2].translation, [1., 0., 0.]);
        assert!(close(out[0].rotation, axis_x(0.5)));
        assert!(close(out[1].rotation, [0., 0., 0., 1.]));
    }

    // 全局强度与遮罩相乘为每骨真实权重：0.5*0.5=0.25 的混合
    #[test]
    fn amount_multiplies_mask() {
        let base = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let layer = [t([4., 0., 0.], axis_x(std::f32::consts::FRAC_PI_2))];
        let out = blend(&base, &layer, &[0.5], 0.5).unwrap();
        assert_eq!(out[0].translation, [1., 0., 0.]);
        assert!(close(out[0].rotation, axis_x(std::f32::consts::FRAC_PI_8)));
    }

    // 最短弧：-q 与 q 表示同一旋转，混合结果一致且取半角中点而非绕远路
    #[test]
    fn slerp_takes_shortest_arc() {
        let base = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let q = axis_x(std::f32::consts::FRAC_PI_2);
        let mask = [1.];
        let mid = axis_x(std::f32::consts::FRAC_PI_4);
        let half_q = blend(&base, &[t([0., 0., 0.], q)], &mask, 0.5).unwrap();
        let half_nq = blend(&base, &[t([0., 0., 0.], q.map(|x| -x))], &mask, 0.5).unwrap();
        assert!(close(half_q[0].rotation, mid));
        assert!(close(half_nq[0].rotation, mid));
        // 结果与中点同向（点积为正），没有翻转到对侧长弧
        let dot = half_nq[0]
            .rotation
            .iter()
            .zip(mid)
            .map(|(x, y)| x * y)
            .sum::<f32>();
        assert!(dot > 0.99);
    }

    // 零权重：amount=0 或 mask 全 0 时输出保持基础姿态
    #[test]
    fn zero_weight_keeps_base() {
        let base = [
            t([0.25, -1., 3.], [0., 0., 0., 1.]),
            t([1., 2., 3.], [0., 0., 0., 1.]),
        ];
        let layer = [t([9., 9., 9.], axis_x(1.)), t([8., 8., 8.], axis_x(2.))];
        for (mask, amount) in [(&[0., 0.][..], 1.), (&[1., 1.][..], 0.)] {
            let out = blend(&base, &layer, mask, amount).unwrap();
            for (o, b) in out.iter().zip(&base) {
                assert_eq!(o.translation, b.translation);
                assert!(close(o.rotation, b.rotation));
            }
        }
    }

    // 有问题的维度：空输入、长度不一致、超过骨骼上限都拒绝；上限恰好可用
    #[test]
    fn rejects_bad_dimensions() {
        let ok = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let ones = [1.];
        assert!(blend(&[], &[], &[], 1.).is_err());
        assert!(blend(&ok, &[], &ones, 1.).is_err());
        assert!(blend(&ok, &ok, &[], 1.).is_err());
        let big = vec![ok[0]; MAX_JOINTS + 1];
        let big_mask = vec![1.; MAX_JOINTS + 1];
        assert!(blend(&big, &big, &big_mask, 1.).is_err());
        let max = vec![ok[0]; MAX_JOINTS];
        let max_layer = vec![t([1., 0., 0.], [0., 0., 0., 1.]); MAX_JOINTS];
        let max_mask = vec![0.5; MAX_JOINTS];
        assert!(blend(&max, &max_layer, &max_mask, 1.).is_ok());
    }

    // 非有限与越界输入一律拒绝；权重为 0 的非法姿态也不静默降级
    #[test]
    fn rejects_invalid_even_with_zero_weight() {
        let base = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let layer = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let ones = [1.];
        let zero = [0.];
        assert!(blend(&base, &layer, &ones, f32::NAN).is_err());
        assert!(blend(&base, &layer, &ones, f32::INFINITY).is_err());
        assert!(blend(&base, &layer, &ones, -0.5).is_err());
        assert!(blend(&base, &layer, &ones, 1.5).is_err());
        assert!(blend(&base, &layer, &[f32::NAN], 0.5).is_err());
        assert!(blend(&base, &layer, &[f32::INFINITY], 0.).is_err());
        assert!(blend(&base, &layer, &[-0.1], 1.).is_err());
        assert!(blend(&base, &layer, &[1.0001], 1.).is_err());
        // 平移非有限、零四元数、含 NaN 的旋转：即使权重为 0 也整体拒绝
        let bad_translation = [t([f32::NAN, 0., 0.], [0., 0., 0., 1.])];
        assert!(blend(&base, &bad_translation, &zero, 0.).is_err());
        let zero_rotation = [t([0., 0., 0.], [0., 0., 0., 0.])];
        assert!(blend(&base, &zero_rotation, &zero, 0.).is_err());
        assert!(blend(&zero_rotation, &layer, &zero, 0.).is_err());
        let nan_rotation = [t([0., 0., 0.], [f32::NAN, 0., 0., 1.])];
        assert!(blend(&base, &nan_rotation, &zero, 0.).is_err());
        assert!(blend(&nan_rotation, &layer, &zero, 0.).is_err());
    }

    // 非单位但有限非零的四元数有效：生产语义按归一化处理，输出为单位长度
    #[test]
    fn non_unit_rotation_normalizes() {
        let base = [t([0., 0., 0.], [0., 0., 0., 1.])];
        let layer = [t([0., 0., 0.], [1., 1., 0., 0.])];
        let out = blend(&base, &layer, &[1.], 1.).unwrap();
        let q = out[0].rotation;
        let len = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((len - 1.).abs() < 1e-5);
        assert!(close(
            q,
            [
                std::f32::consts::FRAC_1_SQRT_2,
                std::f32::consts::FRAC_1_SQRT_2,
                0.,
                0.
            ]
        ));
    }
}
