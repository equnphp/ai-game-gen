use super::*;

fn base() -> Skin {
    let mut bind = identity();
    bind[13] = -1.;
    Skin {
        joints: vec![
            Joint {
                parent: None,
                rest: rest([0., 0., 0.]),
                inverse_bind: identity(),
            },
            Joint {
                parent: Some(0),
                rest: rest([0., 1., 0.]),
                inverse_bind: bind,
            },
        ],
        vertices: [[0., 1., 0.], [1., 1., 0.], [0., 1., 1.]]
            .into_iter()
            .map(|position| Vertex {
                position,
                normal: [0., 1., 0.],
                joints: [0, 1, 0, 0],
                weights: [0.5, 0.5, 0., 0.],
            })
            .collect(),
        indices: vec![0, 1, 2],
        tracks: vec![],
        duration: 2.,
    }
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1e-4, "{a} != {b}");
}

#[test]
fn bind_and_two_bone_blend() {
    let skin = base();
    let local: Vec<_> = skin.joints.iter().map(|j| j.rest).collect();
    let (vertices, normals) = skin.deform_pose(&local).unwrap();
    for (v, original) in vertices.iter().zip(&skin.vertices) {
        for axis in 0..3 {
            near(v[axis], original.position[axis]);
        }
    }
    near(normals[0][1], 1.);
    let mut moved = local;
    moved[1].translation[0] = 2.;
    let (vertices, _) = skin.deform_pose(&moved).unwrap();
    near(vertices[0][0], 1.);
    near(vertices[0][1], 1.);
}

#[test]
fn parent_order_and_normal_inverse_transpose() {
    let mut skin = base();
    skin.joints.swap(0, 1);
    skin.joints[0].parent = Some(1);
    skin.joints[1].parent = None;
    for vertex in &mut skin.vertices {
        vertex.joints = [1, 0, 1, 1];
    }
    let (vertices, _) = skin
        .deform_pose(&skin.joints.iter().map(|j| j.rest).collect::<Vec<_>>())
        .unwrap();
    near(vertices[1][0], 1.);
    let mut scaled = base();
    scaled.joints[0].inverse_bind[0] = 2.;
    for v in &mut scaled.vertices {
        v.weights = [1., 0., 0., 0.];
        v.normal = [1., 1., 0.];
    }
    let (_, n) = scaled
        .deform_pose(&scaled.joints.iter().map(|j| j.rest).collect::<Vec<_>>())
        .unwrap();
    near(n[0][0], 1. / 5_f32.sqrt());
    near(n[0][1], 2. / 5_f32.sqrt());
}

#[test]
fn interpolate_wrap_and_reject_discontinuous_full_period() {
    let mut skin = base();
    skin.tracks.push(Track {
        joint: 0,
        keys: vec![
            Key {
                time: 0.,
                transform: rest([0., 0., 0.]),
            },
            Key {
                time: 1.,
                transform: Transform {
                    translation: [2., 0., 0.],
                    rotation: [0., 0., 0., -1.],
                },
            },
        ],
    });
    near(skin.pose(0.5, true).unwrap()[0].translation[0], 1.);
    near(skin.pose(1.5, true).unwrap()[0].translation[0], 1.);
    near(skin.pose(2., true).unwrap()[0].translation[0], 0.);
    near(skin.pose(2., false).unwrap()[0].translation[0], 2.);
    near(skin.pose(0.5, true).unwrap()[0].rotation[3].abs(), 1.);
    skin.tracks[0].keys[1].time = 2.;
    assert_eq!(skin.pose(0.5, true).unwrap_err(), "SKIN_LOOP_DISCONTINUITY");
}

#[test]
fn reject_invalid_graph_vertices_tracks_and_pose() {
    let mut skin = base();
    skin.joints[0].parent = Some(1);
    assert_eq!(skin.validate().unwrap_err(), "SKIN_CYCLE");
    let mut skin = base();
    skin.vertices[0].joints[0] = 2;
    assert_eq!(skin.validate().unwrap_err(), "SKIN_VERTEX");
    skin.vertices[0].joints[0] = 0;
    skin.vertices[0].weights[0] = f32::NAN;
    assert_eq!(skin.validate().unwrap_err(), "SKIN_VERTEX");
    let mut skin = base();
    skin.indices[2] = 3;
    assert_eq!(skin.validate().unwrap_err(), "SKIN_LIMIT_OR_INDEX");
    let mut skin = base();
    skin.tracks.push(Track {
        joint: 0,
        keys: vec![
            Key {
                time: 1.,
                transform: rest([0.; 3]),
            },
            Key {
                time: 1.,
                transform: rest([0.; 3]),
            },
        ],
    });
    assert_eq!(skin.validate().unwrap_err(), "SKIN_KEY_TIME");
    assert_eq!(base().deform_pose(&[]).unwrap_err(), "SKIN_POSE");
    assert_eq!(base().pose(f32::INFINITY, true).unwrap_err(), "SKIN_TIME");
}

#[test]
fn walker_has_actual_blending_ground_and_continuous_cycle() {
    let rig = walker_skin();
    rig.validate().unwrap();
    for pair in [[0, 1], [3, 4], [7, 8]] {
        assert!(
            rig.vertices
                .iter()
                .any(|v| v.joints[..2] == pair && v.weights[0] > 0. && v.weights[1] > 0.)
        );
    }
    let (p, n, indices) = walker(0., 1.);
    assert!(!p.is_empty() && p.len() == n.len() && !indices.is_empty());
    assert!(indices.iter().all(|&i| (i as usize) < p.len()));
    near(p.iter().map(|v| v[1]).fold(f32::INFINITY, f32::min), 0.);
    near(
        p.iter().map(|v| v[1]).fold(f32::NEG_INFINITY, f32::max),
        1.7,
    );
    assert!(n.iter().all(|v| v.iter().all(|x| x.is_finite())));
    assert_ne!(p, walker(0.5, 1.).0);
    assert_eq!(p, walker(2., 1.).0);
    assert_eq!(walker(0., 0.).0, walker(0.5, 0.).0);
    assert!(walker(f32::NAN, 1.).0.is_empty());
}
