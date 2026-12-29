//! 测试专用 BVH 夹具：由 skin.rs 以 `#[cfg(test)] #[path = "motion_fixture.rs"] mod motion_fixture;` 接线。
//! [`human`] 把每帧 8 个角度（度）写成符合 `bvh_motion` 解析约定的可重复文本，依次为
//! Chest Y、LeftForeArm X、LeftHand Z、LeftFoot X、LeftUpLeg X、RightUpLeg X、
//! LeftLeg X、RightLeg X 旋转，其余通道全 0。体轴 Y 朝上、+Z 正面，骨盆 0.9 米，
//! 直立 T 形：左臂沿 -X、左大腿位于负 X、腿向 -Y。要过 retarget 校验需 frames ≥ 2、
//! period ∈ (0.0001, 1]、角度为有限值。
// 双保险：即使被误按非测试方式接线，本模块在正常构建中也不产生任何生产代码。
#![cfg(test)]

/// 骨架表，按深度优先输出顺序：(名称, 父索引, OFFSET, 叶端 End Site OFFSET)；索引即 MOTION 行的关节顺序。
const SKELETON: [(&str, Option<usize>, [f32; 3], Option<[f32; 3]>); 16] = [
    ("Hips", None, [0., 0.9, 0.], None),
    ("Spine", Some(0), [0., 0.1, 0.], None),
    ("Chest", Some(1), [0., 0.25, 0.], None),
    ("Head", Some(2), [0., 0.25, 0.], Some([0., 0.12, 0.])),
    ("LeftArm", Some(2), [-0.1, 0.15, 0.], None),
    ("LeftForeArm", Some(4), [-0.28, 0., 0.], None),
    ("LeftHand", Some(5), [-0.25, 0., 0.], Some([-0.08, 0., 0.])),
    ("RightArm", Some(2), [0.1, 0.15, 0.], None),
    ("RightForeArm", Some(7), [0.28, 0., 0.], None),
    ("RightHand", Some(8), [0.25, 0., 0.], Some([0.08, 0., 0.])),
    ("LeftUpLeg", Some(0), [-0.09, 0., 0.], None),
    ("LeftLeg", Some(10), [0., -0.45, 0.], None),
    (
        "LeftFoot",
        Some(11),
        [0., -0.43, 0.],
        Some([0., -0.09, 0.09]),
    ),
    ("RightUpLeg", Some(0), [0.09, 0., 0.], None),
    ("RightLeg", Some(13), [0., -0.45, 0.], None),
    (
        "RightFoot",
        Some(14),
        [0., -0.43, 0.],
        Some([0., -0.09, 0.09]),
    ),
];

/// 每个输入角度的落点：(关节索引, 旋转通道 0/1/2 = X/Y/Z)。
const DRIVEN: [(usize, usize); 8] = [
    (2, 1),  // Chest Y
    (5, 0),  // LeftForeArm X
    (6, 2),  // LeftHand Z
    (12, 0), // LeftFoot X
    (10, 0), // LeftUpLeg X
    (13, 0), // RightUpLeg X
    (11, 0), // LeftLeg X
    (14, 0), // RightLeg X
];

/// 生成人形 BVH 文本；ROOT 位移恒 0（骨盆保持 0.9 米），每行数值个数与通道数严格一致。
pub(crate) fn human(frames: &[[f32; 8]], period: f32) -> String {
    debug_assert!(
        frames.len() >= 2
            && frames.len() * (6 + 3 * (SKELETON.len() - 1)) <= 500_000
            && (0.0001..=1.).contains(&period),
        "夹具输入需满足 bvh_motion 与 retarget 的帧数、周期边界",
    );
    let mut depths = [0usize; SKELETON.len()];
    let mut text = String::from("HIERARCHY\n");
    let mut open = 0usize;
    for (i, &(name, parent, offset, tip)) in SKELETON.iter().enumerate() {
        depths[i] = parent.map_or(0, |p| depths[p] + 1);
        // 深度优先：进入下一个关节前先闭合更深的兄弟分支
        while open > depths[i] {
            open -= 1;
            text += &format!("{}{}\n", "  ".repeat(open), "}");
        }
        let pad = "  ".repeat(depths[i]);
        let kind = if parent.is_none() { "ROOT" } else { "JOINT" };
        let channels = if parent.is_none() {
            "CHANNELS 6 Xposition Yposition Zposition Xrotation Yrotation Zrotation"
        } else {
            "CHANNELS 3 Xrotation Yrotation Zrotation"
        };
        text += &format!(
            "{pad}{kind} {name}\n{pad}{{\n{pad}  OFFSET {} {} {}\n{pad}  {channels}\n",
            offset[0], offset[1], offset[2]
        );
        if let Some(tip) = tip {
            text += &format!(
                "{pad}  End Site {{ OFFSET {} {} {} }}\n",
                tip[0], tip[1], tip[2]
            );
        }
        open += 1;
    }
    while open > 0 {
        open -= 1;
        text += &format!("{}{}\n", "  ".repeat(open), "}");
    }
    text += &format!("MOTION\nFrames: {}\nFrame Time: {period}\n", frames.len());
    for frame in frames {
        let mut row = String::new();
        for i in 0..SKELETON.len() {
            let mut angle = [0f32; 3];
            if let Some((k, &(_, axis))) = DRIVEN.iter().enumerate().find(|&(_, &(j, _))| j == i) {
                angle[axis] = frame[k];
            }
            if SKELETON[i].1.is_none() {
                row += "0 0 0 ";
            }
            row += &format!("{} {} {} ", angle[0], angle[1], angle[2]);
        }
        text += row.trim_end();
        text += "\n";
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{DRIVEN, human};

    /// 解析成功即证明每行数值个数与通道数一致：多一词报 BVH_TRAILING，少一词报 BVH_TRUNCATED。
    #[test]
    fn channels_land_on_named_bones() {
        let angles = [10., 20., 30., 40., -25., 25., 15., -15.];
        let clip = super::super::bvh_motion::parse(&human(&[[0.; 8], angles], 0.02)).unwrap();
        assert_eq!(clip.names.len(), 16);
        assert_eq!(clip.frames.len(), 2);
        assert_eq!(clip.frame_time, 0.02);
        let id = |name: &str| clip.names.iter().position(|s| *s == name).unwrap();
        let rest = |mut j: usize| -> [f32; 3] {
            let mut p = clip.offsets[j];
            while let Some(a) = clip.parents[j] {
                j = a;
                for k in 0..3 {
                    p[k] += clip.offsets[j][k];
                }
            }
            p
        };
        // T 形朝向：左手在负 X、右手在正 X，头高于骨盆
        assert!(rest(id("LeftHand"))[0] < 0. && rest(id("RightHand"))[0] > 0.);
        assert!(rest(id("Head"))[1] > rest(id("Hips"))[1]);
        // 8 个角精确落在指定骨的指定轴，其余分量与未驱动骨保持 0
        for (f, driven) in [(0usize, false), (1, true)] {
            for (k, &(j, axis)) in DRIVEN.iter().enumerate() {
                let [x, y, z, w] = clip.frames[f][j].rotation;
                let (s, c) =
                    (driven.then_some(angles[k]).unwrap_or(0.).to_radians() * 0.5).sin_cos();
                let mut expect = [0.; 4];
                expect[axis] = s;
                expect[3] = c;
                for (i, &got) in [x, y, z].iter().enumerate() {
                    assert!((got - expect[i]).abs() < 1e-5, "joint {j} axis {i}");
                }
                assert!((w - c).abs() < 1e-5);
            }
        }
        assert_eq!(clip.frames[1][id("Spine")].rotation, [0., 0., 0., 1.]);
        assert_eq!(clip.frames[1][0].translation, [0., 0.9, 0.]);
    }
}
