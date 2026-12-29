//! 角色预览只消费系统选择器暂存的只读输入。原件仍由资源库的显式提交事务保存。
use super::*;

pub(crate) struct Performance {
    pub rig: Skin,
    clip: Option<retarget::Motion>,
}
impl Performance {
    pub fn import(obj: Option<&str>, bvh: Option<&str>) -> Result<Self, &'static str> {
        if obj.is_none() && bvh.is_none() {
            return Err("NO_ACTOR_SOURCE");
        }
        let rig = match obj {
            Some(data) => auto_rig::fit(obj_body::parse(data)?)?,
            None => walker_rig().clone(),
        };
        let clip = bvh
            .map(|text| retarget::Motion::load(text, &rig))
            .transpose()?;
        Ok(Self { rig, clip })
    }
    pub fn duration(&self) -> f32 {
        self.clip.as_ref().map_or(4., retarget::Motion::duration)
    }
    pub fn palette(&self, t: f32) -> Result<Vec<Matrix>, &'static str> {
        Ok(self.sample(t)?.0)
    }
    // 旧的十一骨矩阵表继续供玩法采样。渲染额外消费左右手和左右脚，不改变项目存档。
    pub(crate) fn sample(
        &self,
        t: f32,
    ) -> Result<(Vec<Matrix>, [crate::viewport::math::Quat; 4]), &'static str> {
        use crate::viewport::math::Quat;
        let mut tips = [Quat::IDENTITY; 4];
        if !t.is_finite() {
            return Err("SKIN_TIME");
        }
        let mut local = if let Some(clip) = &self.clip {
            let f = clip.sample(t)?;
            tips = f.tips.map(|[x, y, z, w]| Quat { x, y, z, w });
            f.body
        } else {
            // 未搭配动捕时做小幅关节活动检查，不生成持久动作。
            let mut pose: [Transform; 11] = std::array::from_fn(|i| self.rig.joints[i].rest);
            let wave = (t * std::f32::consts::TAU / 4.).sin();
            pose[1].rotation = axis_x(wave * 0.08);
            pose[4].rotation = [0., (0.37 * wave).sin(), 0., (0.37 * wave).cos()];
            pose[6].rotation = [0., (-0.37 * wave).sin(), 0., (-0.37 * wave).cos()];
            pose
        };
        // 只有预览镜头锁住水平根位移，源动作和目标骨长保持不变。
        for axis in [0, 2] {
            local[0].translation[axis] = self.rig.joints[0].rest.translation[axis];
        }
        Ok((self.rig.palette_validated(&local)?, tips))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fmt::Write;
    pub(crate) fn reference() -> String {
        // 密集的 T 形体使用独立截面而非骨骼标签，验证自动测量及权重归一化。
        let mut obj = String::new();
        let mut offset = 1;
        let mut part = |o: Vec3, run: Vec3, r: f32| {
            let n = 48;
            for k in 0..=100 {
                for i in 0..n {
                    let (s, c) = (std::f32::consts::TAU * i as f32 / n as f32).sin_cos();
                    let p: Vec3 = std::array::from_fn(|j| o[j] + run[j] * k as f32 / 100.);
                    let d = if run[0] == 0. {
                        [r * c, 0., r * s]
                    } else {
                        [0., r * c, r * s]
                    };
                    writeln!(obj, "v {} {} {}", p[0] + d[0], p[1] + d[1], p[2] + d[2]).unwrap();
                }
            }
            for k in 0..100 {
                for i in 0..n {
                    let a = offset + k * n + i;
                    let b = offset + k * n + (i + 1) % n;
                    writeln!(obj, "f {a} {b} {} {}", b + n, a + n).unwrap();
                }
            }
            offset += n * 101;
        };
        part([0., 0.83, 0.], [0., 0.62, 0.], 0.16);
        part([0., 1.45, 0.], [0., 0.31, 0.], 0.1);
        for side in [-1., 1.] {
            part([side * 0.108, 0., 0.], [0., 0.92, 0.], 0.075);
            part([side * 0.15, 1.39, 0.], [side * 0.72, 0., 0.], 0.054);
        }
        obj
    }
    #[test]
    fn generated_weights_follow_mesh_and_reject_unsuitable_shapes() {
        let obj = reference();
        let model = Performance::import(Some(&obj), None).unwrap();
        assert_eq!(model.rig.vertices.len(), 29088);
        assert_eq!(model.rig.indices.len() / 3, 57600);
        let rest = model.palette(0.).unwrap();
        let bend = model.palette(1.).unwrap();
        assert!(
            model
                .rig
                .vertices
                .iter()
                .all(|v| (v.weights.iter().sum::<f32>() - 1.).abs() < 1e-5)
        );
        assert_ne!(rest[4], bend[4]);
        assert!(
            model
                .rig
                .vertices
                .iter()
                .any(|v| v.joints[0] == 4 && v.weights[0] > 0.98)
        );
        assert!(Performance::import(Some("v 0 0 0\nv 0 1 0\nv 1 0 0\nf 1 2 3"), None).is_err());
        assert!(Performance::import(None, Some("HIERARCHY")).is_err());
    }
    #[test]
    #[ignore = "外部授权的动捕样本"]
    fn reference_file_on_two_bodies() {
        let text = std::fs::read_to_string(std::env::temp_dir().join("walk.bvh")).unwrap();
        let obj = reference();
        for mesh in [None, Some(obj.as_str())] {
            let perf = Performance::import(mesh, Some(&text)).unwrap();
            let d = perf.duration();
            assert!((2.85..2.87).contains(&d));
            let first = perf.palette(0.1).unwrap();
            let mut diff = [0f32; 11];
            for f in 0..344 {
                let matrices = perf.palette(f as f32 * d / 343.).unwrap();
                for (i, m) in matrices.iter().enumerate() {
                    assert!(finite(m));
                    diff[i] = diff[i].max(
                        m.iter()
                            .zip(first[i])
                            .map(|(a, b)| (a - b).abs())
                            .fold(0., f32::max),
                    );
                }
            }
            eprintln!(
                "mocap duration={d} vertices={} peak={diff:?}",
                perf.rig.vertices.len()
            );
            for i in [3, 4, 5, 6, 7, 8, 9, 10] {
                assert!(diff[i] > 0.03);
            }
        }
    }
}
