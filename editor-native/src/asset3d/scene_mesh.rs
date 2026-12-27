//! 把已验证模型的现有网格和动画取样映射到视口，不读取外部资源。
use super::{Model, motion::Pose};

pub(crate) struct ScenePart {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub color: [f32; 3],
    pub emission: [f32; 3],
}

impl Model {
    /// 顶点和法线沿用预览的同一姿态；无效时间回到首帧以保证输出有限。
    pub(crate) fn scene_parts(&self, seconds: f32) -> Vec<ScenePart> {
        let time = if seconds.is_finite() { seconds } else { 0.0 };
        self.parts
            .iter()
            .enumerate()
            .map(|(index, part)| {
                let pose = Pose::new(self, index, time);
                ScenePart {
                    positions: part.mesh.positions.iter().map(|&p| pose.point(p)).collect(),
                    normals: part.mesh.normals.iter().map(|&n| pose.vector(n)).collect(),
                    indices: part.mesh.indices.clone(),
                    color: part.material.color,
                    emission: part.material.emission,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn model(animated: bool) -> Model {
        let fx = if animated {
            json!([["spin", 0, 1], ["bob", 1, 1]])
        } else {
            json!([])
        };
        let source = json!({"name":"Bridge", "parts":[
            ["box","ff8000",100,50,-200,80,40,60,"matte",0,30,0],
            ["box","00ff00",-100,50,100,60,60,60,"glow",0,0,0]
        ],"fx":fx});
        super::super::compile(&source.to_string()).unwrap()
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.0001, "{a} != {b}");
    }

    #[test]
    fn static_geometry_and_linear_material_are_preserved() {
        let m = model(false);
        let parts = m.scene_parts(0.5);
        assert_eq!(parts.len(), 2);
        for (output, input) in parts.iter().zip(&m.parts) {
            assert_eq!(output.indices, input.mesh.indices);
            assert_eq!(output.color, input.material.color);
            assert_eq!(output.emission, input.material.emission);
            for (actual, expected) in output.positions.iter().zip(&input.mesh.positions) {
                for axis in 0..3 {
                    near(actual[axis], expected[axis]);
                }
            }
            for (actual, expected) in output.normals.iter().zip(&input.mesh.normals) {
                for axis in 0..3 {
                    near(actual[axis], expected[axis]);
                }
            }
        }
        assert_eq!(parts[0].emission, [0.0; 3]);
        assert_eq!(parts[1].emission, parts[1].color);
        assert!(parts[0].color[1] < 0.3); // 线性色值不是直接使用 sRGB 的 128/255。
    }

    #[test]
    fn animated_pose_rotates_around_center_and_moves_bob() {
        let m = model(true);
        let start = m.scene_parts(0.0);
        let moved = m.scene_parts(0.5);
        let center = m.recipe.parts[0].center();
        let point = start[0].positions[0];
        let normal = start[0].normals[0];
        // 四分之一循环为绕 Y 轴转九十度，中心之外的顶点与法线都应旋转。
        near(moved[0].positions[0][0], center[0] + point[2] - center[2]);
        near(moved[0].positions[0][1], point[1]);
        near(moved[0].positions[0][2], center[2] - (point[0] - center[0]));
        near(moved[0].normals[0][0], normal[2]);
        near(moved[0].normals[0][1], normal[1]);
        near(moved[0].normals[0][2], -normal[0]);
        near(moved[1].positions[0][0], start[1].positions[0][0]);
        assert!(moved[1].positions[0][1] > start[1].positions[0][1]);
        near(moved[1].positions[0][2], start[1].positions[0][2]);
    }

    #[test]
    fn samples_repeat_and_nonfinite_times_use_first_frame() {
        let m = model(true);
        let at = m.scene_parts(0.5);
        let cycle = m.scene_parts(2.5);
        let first = m.scene_parts(0.0);
        for time in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let fallback = m.scene_parts(time);
            for (actual, expected) in fallback.iter().zip(&first) {
                assert_eq!(actual.positions, expected.positions);
                assert_eq!(actual.normals, expected.normals);
            }
        }
        for (a, b) in at.iter().zip(&cycle) {
            assert_eq!(a.indices, b.indices);
            for (p, q) in a.positions.iter().zip(&b.positions) {
                for axis in 0..3 {
                    assert!(p[axis].is_finite());
                    near(p[axis], q[axis]);
                }
            }
            for (n, q) in a.normals.iter().zip(&b.normals) {
                for axis in 0..3 {
                    assert!(n[axis].is_finite());
                    near(n[axis], q[axis]);
                }
            }
        }
    }
}
