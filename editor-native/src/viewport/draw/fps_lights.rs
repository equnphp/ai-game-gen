//! 从真实枪口和命中闪光采集有限数量的短时点光；不维护独立时钟。
use crate::viewport::effects::{Batch, STRIDE, Style};

const COUNT: usize = 4;
pub(super) const LIGHT_BYTES: usize = COUNT * 8 * 4;

// 每盏灯为两个 vec4：世界坐标与半径、线性色调与强度。
pub(super) fn append(out: &mut Vec<u8>, effects: Option<&Batch>, muzzle: Option<([f32; 3], f32)>) -> [[f32; 8]; COUNT] {
    let mut lights = [[0.0_f32; 8]; COUNT];
    if let Some((p, power)) = muzzle {
        if p.iter().all(|v| v.is_finite()) && power.is_finite() && power > 0. {
            lights[0] = [
                p[0],
                p[1],
                p[2],
                2.8,
                1.,
                0.58,
                0.24,
                5.0 * power.clamp(0., 1.),
            ];
        }
    }
    if let Some(batch) = effects {
        for row in batch.bytes().chunks_exact(STRIDE) {
            let get =
                |offset: usize| f32::from_le_bytes(row[offset..offset + 4].try_into().unwrap());
            // 贴痕和火花粒子不创建光源；命中面闪光的 alpha 已按原动画衰减。
            if get(12) != Style::Flash as u8 as f32 {
                continue;
            }
            let p = [get(0), get(4), get(8)];
            let alpha = get(28);
            let color = [get(64), get(68), get(72)];
            if !p.iter().chain(color.iter()).all(|v| v.is_finite())
                || !alpha.is_finite()
                || alpha <= 0.
            {
                continue;
            }
            let strength = alpha.clamp(0., 1.) * 3.5;
            let Some(index) = (1..COUNT).min_by(|&a, &b| lights[a][7].total_cmp(&lights[b][7]))
            else {
                continue;
            };
            if strength > lights[index][7] {
                lights[index] = [
                    p[0],
                    p[1],
                    p[2],
                    1.65,
                    color[0].clamp(0., 1.),
                    color[1].clamp(0., 1.),
                    color[2].clamp(0., 1.),
                    strength,
                ];
            }
        }
    }
    for value in lights.into_iter().flatten() {
        out.extend_from_slice(&value.to_le_bytes());
    }
    lights
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::effects::{Quad, Style};

    #[test]
    fn only_real_finite_flashes_are_bounded_and_decay() {
        let mut batch = Batch::default();
        for (style, alpha) in [(Style::Metal, 1.), (Style::Flash, 0.4), (Style::Flash, 1.)] {
            batch.push(Quad {
                origin: [1., 2., 3.],
                u: [1., 0., 0.],
                v: [0., 1., 0.],
                clip: [-1., -1., 1., 1.],
                color: [1., 0.5, 0.2],
                alpha,
                style,
                seed: 0.,
            });
        }
        let mut out = Vec::new();
        append(&mut out, Some(&batch), Some(([0., 1., 2.], 0.5)));
        assert_eq!(out.len(), LIGHT_BYTES);
        let at = |i: usize| f32::from_le_bytes(out[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!(at(7), 2.5);
        assert_eq!(at(15), 1.4);
        assert_eq!(at(23), 3.5);
        assert_eq!(at(31), 0.);
        out.clear();
        append(&mut out, None, Some(([f32::NAN, 0., 0.], 1.)));
        assert!(out.iter().all(|x| *x == 0));
    }
}
