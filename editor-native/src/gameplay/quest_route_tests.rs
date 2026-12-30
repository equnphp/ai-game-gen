//! 用 Game::start 验证委托容量必须属于同一条实际可走的路线。
use super::story::{self, Exit, Goal, Scene};
use super::*;

#[derive(Clone, Copy)]
enum Content {
    Empty,
    Guard,
    Letter,
}

fn scene(content: Content, exits: Vec<Exit>) -> Scene {
    match content {
        Content::Guard => {
            let spec = blueprint::parse(
                r#"{"title":"守卫","genre":7,"view":"Top","seed":1,"difficulty":1,"length":2}"#,
            )
            .unwrap();
            let Rules::Arena(mut arena) = spec.single_rules().unwrap() else {
                panic!()
            };
            // 保留一名真实守卫，令每个分支的容量精确为一。
            let guard = arena
                .actors
                .iter()
                .find(|a| matches!(a.role, arena::Role::Guard))
                .unwrap()
                .id;
            arena
                .actors
                .retain(|a| !matches!(a.role, arena::Role::Guard) || a.id == guard);
            Scene {
                view: View::Top,
                rules: Rules::Arena(arena),
                exits,
            }
        }
        Content::Empty | Content::Letter => {
            let spec = blueprint::parse(
                r#"{"title":"信台","genre":5,"view":"Side","seed":1,"difficulty":1,"length":2}"#,
            )
            .unwrap();
            let Rules::Story(mut course) = spec.single_rules().unwrap() else {
                panic!()
            };
            let mut scene = course.scenes.remove(0);
            let Rules::Platform(platform) = &mut scene.rules else {
                panic!()
            };
            platform.pickups = if matches!(content, Content::Letter) {
                1
            } else {
                0
            };
            scene.exits = exits;
            scene
        }
    }
}

fn edge(content: Content, to: Option<u16>, requires: Option<u16>, grant: Option<u16>) -> Exit {
    Exit {
        goal: match content {
            Content::Guard => Goal::ArenaClear,
            Content::Empty | Content::Letter => Goal::OnPlatform(0),
        },
        to,
        requires,
        grant,
    }
}

fn game(scenes: Vec<Scene>, kills: u16, letters: u16) -> Game {
    Game {
        project: Uuid::from_u128(1),
        snapshot: Uuid::from_u128(2),
        view: View::Side,
        rules: Rules::Story(story::Rules {
            scenes,
            chain: None,
            encounters: None,
            guides: None,
            quest: Some(quest::Plan {
                kills,
                letters,
                xp: 100,
            }),
        }),
    }
}

fn exclusive(left: Content, right: Content) -> Vec<Scene> {
    vec![
        scene(
            Content::Empty,
            vec![
                edge(Content::Empty, Some(1), None, None),
                edge(Content::Empty, Some(2), None, None),
            ],
        ),
        scene(left, vec![edge(left, None, None, None)]),
        scene(right, vec![edge(right, None, None, None)]),
    ]
}

#[test]
fn mutually_exclusive_kill_and_letter_cannot_complete_one_quest() {
    let result = game(exclusive(Content::Guard, Content::Letter), 1, 1).start(Uuid::from_u128(3));
    assert!(matches!(result, Err("STORY_RULES")));
}

#[test]
fn mutually_exclusive_targets_of_each_kind_do_not_sum() {
    for (content, kills, letters) in [(Content::Guard, 2, 0), (Content::Letter, 0, 2)] {
        let result = game(exclusive(content, content), kills, letters).start(Uuid::from_u128(3));
        assert!(matches!(result, Err("STORY_RULES")));
    }
}

#[test]
fn conditional_return_allows_kill_then_letter_in_one_run() {
    let scenes = vec![
        // 完成守卫分支后带事实返回，才能进入信件分支。
        scene(
            Content::Empty,
            vec![
                edge(Content::Empty, Some(1), None, None),
                edge(Content::Empty, Some(2), Some(7), None),
            ],
        ),
        scene(
            Content::Guard,
            vec![edge(Content::Guard, Some(0), None, Some(7))],
        ),
        scene(
            Content::Letter,
            vec![edge(Content::Letter, None, None, None)],
        ),
    ];
    assert!(game(scenes, 1, 1).start(Uuid::from_u128(3)).is_ok());
}

#[test]
fn revisiting_the_same_scene_does_not_multiply_either_capacity() {
    for (content, kills, letters) in [(Content::Guard, 2, 0), (Content::Letter, 0, 2)] {
        let scenes = vec![
            scene(
                Content::Empty,
                vec![
                    edge(Content::Empty, Some(1), None, None),
                    edge(Content::Empty, None, None, None),
                ],
            ),
            scene(content, vec![edge(content, Some(0), None, None)]),
        ];
        let result = game(scenes, kills, letters).start(Uuid::from_u128(3));
        assert!(matches!(result, Err("STORY_RULES")));
    }
}

#[test]
fn mission_needs_a_finish_and_cannot_unlock_itself() {
    // 另一条边可以提供相同的高位事实号，但无法把它跨到这条路线。
    let mut scenes = exclusive(Content::Guard, Content::Letter);
    scenes[1].exits[0].grant = Some(65535);
    scenes[2].exits[0].requires = Some(65535);
    scenes[2].exits[0].grant = Some(65535);
    assert!(matches!(
        game(scenes.clone(), 0, 1).start(Uuid::from_u128(3)),
        Err("STORY_RULES")
    ));
    scenes[1].exits[0].to = Some(0);
    assert!(game(scenes, 1, 1).start(Uuid::from_u128(3)).is_ok());
}

#[test]
fn branch_search_exhaustion_is_explicit_and_does_not_affect_legacy_rules() {
    // 14 条可回访分支有大量访问组合，必须报告搜索超限，不能退回简单求和。
    let mut choices = vec![edge(Content::Empty, None, None, None)];
    let mut scenes = vec![scene(Content::Empty, vec![])];
    for id in 1..=14 {
        choices.push(edge(Content::Empty, Some(id), None, None));
        scenes.push(scene(
            Content::Letter,
            vec![edge(Content::Letter, Some(0), None, None)],
        ));
    }
    scenes[0].exits = choices;
    let mut g = game(scenes, 0, 14);
    assert!(matches!(
        g.clone().start(Uuid::from_u128(3)),
        Err("GAMEPLAY_LIMIT")
    ));
    let Rules::Story(r) = &mut g.rules else {
        unreachable!()
    };
    r.quest = None;
    assert!(g.start(Uuid::from_u128(3)).is_ok());
}
