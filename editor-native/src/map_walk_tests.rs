use super::*;
use crate::map_adoption::{AdoptionState, Observation, playback::Terrain};
use crate::map_draft_store::Scope;
use crate::text_map::{self, Draft};

fn example() -> (Draft, Preview) {
    let mut draft = Draft::new("r1".into());
    draft.source = text_map::EXAMPLE.into();
    let preview = Preview::read(&draft);
    assert!(preview.issue.is_none());
    (draft, preview)
}

fn finish(play: &mut Play) {
    for _ in 0..3000 {
        if play.actor.state != Travel::Moving {
            break;
        }
        play.step(1.0 / 60.0);
    }
    assert_ne!(play.actor.state, Travel::Moving);
}

#[test]
fn orthogonal_route_collects_key_before_door_and_arrives() {
    let (draft, preview) = example();
    let mut play = Play::start(&preview, false, &draft.source, None).unwrap();
    assert_eq!(play.label(1), "点地移动");
    play.click((12, 1));
    assert_eq!(play.actor.state, Travel::Moving);
    assert!(!play.actor.has_key());
    assert!(play.actor.remaining().contains(&(4, 5)));
    assert!(play.actor.remaining().contains(&(9, 3)));
    // 钥匙在走到对应格时生效，行走中的文案也随之变化。
    let mut saw_key_while_moving = false;
    for _ in 0..3000 {
        if play.actor.state != Travel::Moving {
            break;
        }
        play.step(1.0 / 60.0);
        if play.actor.has_key() && play.actor.state == Travel::Moving {
            assert_eq!(play.label(1), "已取钥匙 · 自动寻路");
            saw_key_while_moving = true;
        }
    }
    assert!(saw_key_while_moving);
    assert_eq!(play.actor.state, Travel::Arrived);
    assert_eq!(play.actor.cell(), (12, 1));
    assert!(play.actor.has_key());
    assert_eq!(play.label(0), "Arrived");
    assert_eq!(play.label(1), "已到达");
}

#[test]
fn retarget_to_chest_stops_at_adjacent_cell() {
    let (draft, preview) = example();
    let mut play = Play::start(&preview, false, &draft.source, None).unwrap();
    play.click((12, 1));
    play.step(0.1);
    let before = play.actor.segment();
    assert!(before.2 > 0.0);
    play.click((6, 3));
    assert_eq!(play.actor.cell(), (1, 6));
    finish(&mut play);
    assert_eq!(play.actor.state, Travel::Adjacent);
    let (x, y) = play.actor.cell();
    assert_eq!(x.abs_diff(6) + y.abs_diff(3), 1);
    assert_eq!(play.label(1), "已到交互位置");
}

#[test]
fn wall_is_blocked_and_pause_discards_elapsed_time() {
    let (draft, preview) = example();
    let mut play = Play::start(&preview, false, &draft.source, None).unwrap();
    play.click((0, 0));
    assert_eq!(play.actor.state, Travel::Blocked);
    assert_eq!(play.label(1), "前方阻挡，无可行路线");
    play.click((4, 5));
    let before = play.actor.segment();
    for dt in [0.3, 1.0, f32::NAN, f32::INFINITY, -1.0] {
        play.step(dt);
    }
    assert_eq!(play.actor.segment(), before);
    assert_eq!(play.actor.cell(), (1, 6));
    play.step(1.0 / 60.0);
    assert!(play.actor.segment().2 > 0.0);
}

#[test]
fn isometric_diagonal_cannot_cut_blocked_corners() {
    let mut draft = Draft::new("r1".into());
    draft.source = "#####\n#S#E#\n##..#\n#####".into();
    let preview = Preview::read(&draft);
    assert!(preview.issue.is_none());
    let mut play = Play::start(&preview, true, &draft.source, None).unwrap();
    play.click((2, 2));
    assert_eq!(play.actor.state, Travel::Blocked);
    assert_eq!(play.actor.cell(), (1, 1));
    // 两侧均畅通时允许走对角线，确认该模式并非退化为四方向。
    draft.source = "#####\n#S..#\n#..E#\n#####".into();
    let preview = Preview::read(&draft);
    let mut open = Play::start(&preview, true, &draft.source, None).unwrap();
    open.click((2, 2));
    assert_eq!(open.actor.remaining(), &[(2, 2)]);
    finish(&mut open);
    assert_eq!(open.actor.cell(), (2, 2));
}

#[test]
fn adopted_terrain_is_used_without_changing_author_data() {
    let (draft, preview) = example();
    let source = Observation {
        scope: Scope {
            project: "p".into(),
            branch: "b".into(),
            draft: "d".into(),
        },
        token: "draft-token".into(),
        head: "r2".into(),
        state: AdoptionState::Current {
            revision: "r2".into(),
        },
    };
    let cells: Vec<u8> = preview
        .rows
        .iter()
        .flatten()
        .map(|tile| u8::from(!matches!(tile, Tile::Wall | Tile::Door | Tile::Chest)))
        .collect();
    let terrain = Terrain {
        source: source.clone(),
        manifest: "sha256:fixture".into(),
        cells,
    };
    let mut play = Play::start(&preview, false, &draft.source, Some(terrain)).unwrap();
    assert!(play.from_project());
    assert!(play.matches(&preview, false, &draft.source, Some(&source)));
    play.click((12, 1));
    finish(&mut play);
    assert_eq!(play.actor.cell(), (12, 1));
    assert!(play.actor.has_key());
    assert_eq!(draft.source, text_map::EXAMPLE);
}
