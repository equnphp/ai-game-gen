use super::*;
use crate::gameplay::{self, blueprint};

fn platform_scene(exits: Vec<Exit>) -> Scene {
    let spec = blueprint::parse(
        r#"{"title":"驻留","genre":5,"view":"Side","seed":2,"difficulty":1,"length":2}"#,
    )
    .unwrap();
    let gameplay::Rules::Story(mut story) = spec.single_rules().unwrap() else {
        panic!("第 5 类应生成平台场景")
    };
    Scene {
        exits,
        ..story.scenes.remove(0)
    }
}

fn exit(to: Option<u16>, requires: Option<u16>, grant: Option<u16>) -> Exit {
    Exit {
        goal: Goal::OnPlatform(0),
        to,
        requires,
        grant,
    }
}

fn advance(state: &mut State, rules: &Rules, index: u16) {
    let scene = state.scene;
    assert!(state.available.contains(&index));
    state.apply(rules, &Action::Exit { scene, index }).unwrap();
}

fn idle(state: &mut State, rules: &Rules) {
    let scene = state.scene;
    state
        .apply(
            rules,
            &Action::Play {
                scene,
                input: Box::new(gameplay::Action::Platform(platform::Action {
                    stick: [0, 0],
                    jump: false,
                    drop: false,
                    strike: false,
                })),
            },
        )
        .unwrap();
}

fn tick(state: &State) -> u32 {
    let Frame::Platform(value) = state.current.as_ref() else {
        panic!("应处于平台场景")
    };
    value.tick
}

fn cyclic() -> Rules {
    Rules {
        chain: None,
        encounters: None,
        guides: None,
        quest: None,
        scenes: vec![
            // 可选择不领取或领取事实后前往同一幕，检查返程的真实条件。
            platform_scene(vec![
                exit(Some(1), None, None),
                exit(Some(1), None, Some(7)),
            ]),
            platform_scene(vec![
                exit(Some(0), Some(7), None),
                exit(Some(2), None, None),
            ]),
            platform_scene(vec![exit(None, None, None)]),
        ],
    }
}

#[test]
fn linear_32_scenes_release_every_departed_frame() {
    let rules = Rules {
        chain: None,
        encounters: None,
        guides: None,
        quest: None,
        scenes: (0..32)
            .map(|i| {
                platform_scene(vec![exit(
                    if i < 31 { Some(i + 1) } else { None },
                    None,
                    None,
                )])
            })
            .collect(),
    };
    let mut state = State::start(&rules).unwrap();
    assert!(state.archive.is_empty());
    for scene in 0..32 {
        assert_eq!(state.scene, scene);
        idle(&mut state, &rules);
        advance(&mut state, &rules, 0);
        assert!(state.archive.is_empty(), "无返程的第 {scene} 幕不应驻留");
    }
    assert!(state.complete);
}

#[test]
fn conditional_return_keeps_both_frames_then_releases_them_after_cycle() {
    let rules = cyclic();
    let mut locked = State::start(&rules).unwrap();
    advance(&mut locked, &rules, 0);
    assert!(!locked.available.contains(&0));
    assert!(
        locked
            .apply(&rules, &Action::Exit { scene: 1, index: 0 })
            .is_err()
    );
    assert_eq!(locked.scene, 1);

    let mut state = State::start(&rules).unwrap();
    idle(&mut state, &rules);
    let first = serde_json::to_vec(state.current.as_ref()).unwrap();
    assert_eq!(tick(&state), 1);
    advance(&mut state, &rules, 1);
    assert!(state.facts.contains(&7));
    assert!(state.archive.contains_key(&0));
    idle(&mut state, &rules);
    idle(&mut state, &rules);
    let second = serde_json::to_vec(state.current.as_ref()).unwrap();
    advance(&mut state, &rules, 0);
    assert_eq!(state.scene, 0);
    assert_eq!(serde_json::to_vec(state.current.as_ref()).unwrap(), first);
    assert!(state.archive.contains_key(&1));
    advance(&mut state, &rules, 0);
    assert_eq!(state.scene, 1);
    assert_eq!(serde_json::to_vec(state.current.as_ref()).unwrap(), second);
    advance(&mut state, &rules, 1);
    assert_eq!(state.scene, 2);
    assert!(state.archive.is_empty(), "离开环后旧幕均不可返回");
    advance(&mut state, &rules, 0);
    assert!(state.complete && state.archive.is_empty());
}

#[test]
fn terminal_exit_inside_cycle_releases_already_archived_frames() {
    let mut rules = cyclic();
    rules.scenes.pop();
    rules.scenes[1].exits[1].to = None;
    let mut state = State::start(&rules).unwrap();
    idle(&mut state, &rules);
    advance(&mut state, &rules, 1);
    assert!(state.archive.contains_key(&0));
    advance(&mut state, &rules, 1);
    assert!(state.complete);
    assert!(state.archive.is_empty(), "终局不能留下可返回场景的休眠帧");
}
