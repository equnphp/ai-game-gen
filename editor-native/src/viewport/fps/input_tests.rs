use super::*;
use super::egui::TouchPhase::{Cancel, End, Move, Start};

#[test]
fn fire_hold_quick_tap_and_cancel_have_distinct_lifetimes() {
    let mut input = Input::default();
    let center = Pos2::new(100., 100.);
    assert!(!input.touch((1, 1), Start, center, Role::Fire, center));
    assert!(input.take_fire());
    assert!(input.take_fire());
    // 结束事件传入其他角色时，仍按开始时的触点归属释放开火。
    assert!(!input.touch((1, 1), End, center, Role::Look, center));
    assert!(!input.take_fire());

    assert!(!input.touch((1, 2), Start, center, Role::Fire, center));
    assert!(!input.touch((1, 2), End, center, Role::Stick, center));
    assert!(input.take_fire());
    assert!(!input.take_fire());

    assert!(!input.touch((1, 3), Start, center, Role::Fire, center));
    assert!(!input.touch((1, 3), Cancel, center, Role::Gun, center));
    assert!(!input.take_fire());
}

#[test]
fn stick_uses_43_pixel_scale_and_ignores_non_owner() {
    let mut input = Input::default();
    let center = Pos2::new(100., 100.);
    assert!(!input.touch((1, 7), Start, center, Role::Stick, center));
    assert!(!input.touch((2, 7), Start, center + Vec2::new(43., 0.), Role::Stick, center));
    assert!(!input.touch((2, 7), Move, center + Vec2::new(43., 0.), Role::Stick, center));
    assert_eq!(input.motion, Vec2::ZERO);
    assert!(!input.touch((1, 7), Move, center + Vec2::new(21.5, 0.), Role::Gun, center));
    assert_eq!(input.motion, Vec2::new(0.5, 0.));
    assert!(!input.touch((2, 7), End, center, Role::Stick, center));
    assert_eq!(input.motion, Vec2::new(0.5, 0.));
    assert!(!input.touch((1, 7), End, center, Role::Fire, center));
    assert_eq!(input.motion, Vec2::ZERO);
}

#[test]
fn look_owner_cannot_be_replaced_and_drag_return_does_not_tap() {
    let mut input = Input::default();
    let origin = Pos2::new(200., 100.);
    assert!(!input.touch((3, 1), Start, origin, Role::Look, origin));
    assert!(!input.touch((4, 1), Start, origin + Vec2::new(50., 0.), Role::Look, origin));
    assert!(!input.touch((4, 1), Move, origin + Vec2::new(80., 0.), Role::Look, origin));
    assert_eq!(input.look_delta, Vec2::ZERO);
    assert!(!input.touch((3, 1), Move, origin + Vec2::new(10., 0.), Role::Fire, origin));
    assert_eq!(input.look_delta, Vec2::new(10., 0.));
    assert!(!input.touch((4, 1), End, origin, Role::Look, origin));
    assert!(input.tap.is_none());
    assert!(!input.touch((3, 1), Move, origin, Role::Gun, origin));
    assert!(!input.touch((3, 1), End, origin, Role::Stick, origin));
    assert!(input.tap.is_none(), "拖出阈值再返回原点不能触发点按瞄准");
}

#[test]
fn look_tap_and_cancellation_are_distinguished() {
    let mut input = Input::default();
    let origin = Pos2::new(150., 90.);
    assert!(!input.touch((1, 1), Start, origin, Role::Look, origin));
    let end = origin + Vec2::new(1., 1.);
    assert!(!input.touch((1, 1), End, end, Role::Fire, origin));
    assert_eq!(input.tap, Some(end));
    input.tap = None;
    assert!(!input.touch((1, 2), Start, origin, Role::Look, origin));
    assert!(!input.touch((1, 2), Cancel, origin, Role::Look, origin));
    assert_eq!(input.tap, None);
}

#[test]
fn gun_switch_is_emitted_once_per_valid_start() {
    let mut input = Input::default();
    let p = Pos2::new(20., 20.);
    assert!(input.touch((1, 1), Start, p, Role::Gun, p));
    assert!(!input.touch((1, 1), Move, p, Role::Gun, p));
    assert!(!input.touch((1, 1), End, p, Role::Gun, p));
    assert!(!input.take_fire());
    assert!(input.touch((1, 2), Start, p, Role::Gun, p));
}

#[test]
fn four_fingers_control_independent_roles_by_device_and_id() {
    let mut input = Input::default();
    let stick = Pos2::new(100., 100.);
    let look = Pos2::new(300., 100.);
    let fire = Pos2::new(400., 100.);
    let gun = Pos2::new(500., 100.);
    // 四个设备的相同 id 仍是四个独立触点。
    assert!(!input.touch((1, 1), Start, stick, Role::Stick, stick));
    assert!(!input.touch((2, 1), Start, look, Role::Look, stick));
    assert!(!input.touch((3, 1), Start, fire, Role::Fire, stick));
    assert!(input.touch((4, 1), Start, gun, Role::Gun, stick));
    assert!(!input.touch((1, 1), Move, stick + Vec2::new(43., 0.), Role::Fire, stick));
    assert!(!input.touch((2, 1), Move, look + Vec2::new(8., 0.), Role::Stick, stick));
    assert_eq!(input.motion, Vec2::new(1., 0.));
    assert_eq!(input.look_delta, Vec2::new(8., 0.));
    assert!(input.take_fire());
    assert!(!input.touch((4, 1), End, gun, Role::Gun, stick));
    assert!(input.take_fire());
    assert!(!input.touch((3, 1), Cancel, fire, Role::Look, stick));
    assert!(!input.take_fire());
    assert!(!input.touch((1, 1), Cancel, stick, Role::Look, stick));
    assert_eq!(input.motion, Vec2::ZERO);
    assert!(!input.touch((2, 1), End, look, Role::Fire, stick));
    assert!(input.tap.is_none());
}

#[test]
fn disarm_owns_only_its_finger_and_stops_on_cancel(){
    use eframe::egui::{TouchPhase,Pos2};
    let mut controls=super::Input::default();
    let pos=Pos2::ZERO;
    controls.touch((7,1),TouchPhase::Start,pos,super::Role::Defuse,pos);
    controls.touch((7,2),TouchPhase::Start,pos,super::Role::Look,pos);
    controls.touch((7,2),TouchPhase::End,pos,super::Role::Look,pos);
    assert!(controls.defusing());
    controls.touch((7,1),TouchPhase::Cancel,pos,super::Role::Fire,pos);
    assert!(!controls.defusing() && !controls.take_fire());
}
