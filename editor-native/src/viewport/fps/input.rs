//! 每根手指只在按下时认领一个操作。后续移动即使越过其他控件也不能切换用途。
use super::{Pos2, Vec2, egui};

type Pointer = (u64, u64);
#[derive(Clone, Copy)]
pub(in crate::viewport) enum Role {
    Stick,
    Look,
    Fire,
    Gun,
    Defuse,
    Decoy,
    Frag,
}

struct Look {
    id: Pointer,
    origin: Pos2,
    last: Pos2,
    dragged: bool,
}

#[derive(Default)]
pub(in crate::viewport) struct Input {
    stick: Option<Pointer>,
    look: Option<Look>,
    gun: Option<Pointer>,
    held: Option<Pointer>,
    disarm: Option<Pointer>,
    press: bool,
    tap_fire: bool,
    pub motion: Vec2,
    pub throw:bool,
    pub frag:bool,
    pub look_delta: Vec2,
    pub tap: Option<Pos2>,
}

impl Input {
    /// 本帧无逻辑步时留下轻点，冷却门限在下一实际逻辑步只判断一次。
    pub fn take_fire(&mut self) -> bool {
        let pressed = std::mem::take(&mut self.tap_fire);
        self.press = false;
        self.held.is_some() || pressed
    }

    pub fn defusing(&self) -> bool {
        self.disarm.is_some()
    }

    pub fn touch(
        &mut self,
        id: Pointer,
        phase: egui::TouchPhase,
        pos: Pos2,
        role: Role,
        stick: Pos2,
    ) -> bool {
        use egui::TouchPhase::*;
        let own = Some(id);
        match phase {
            Start => {
                if self.stick == own
                    || self.gun == own
                    || self.disarm == own
                    || self.held == own
                    || self.look.as_ref().is_some_and(|l| l.id == id)
                {
                    return false;
                }
                match role {
                    Role::Decoy => self.throw=true,
                    Role::Frag => self.frag=true,
                    Role::Defuse if self.disarm.is_none() => self.disarm = own,
                    Role::Gun if self.gun.is_none() => {
                        self.gun = own;
                        return true;
                    }
                    Role::Fire if self.held.is_none() => {
                        self.held = own;
                        self.press = true;
                    }
                    Role::Stick if self.stick.is_none() => {
                        self.stick = own;
                        self.motion = (pos - stick) / 43.;
                    }
                    Role::Look if self.look.is_none() => {
                        self.look = Some(Look {
                            id,
                            origin: pos,
                            last: pos,
                            dragged: false,
                        });
                    }
                    _ => {}
                }
            }
            Move if self.stick == own => {
                self.motion = (pos - stick) / 43.;
            }
            Move | End | Cancel => {
                if phase != Move {
                    if self.held == own {
                        self.held = None;
                        self.tap_fire |= phase == End && self.press;
                        self.press = false;
                    }
                    if self.disarm == own {
                        self.disarm = None;
                    }
                    if self.gun == own {
                        self.gun = None;
                    }
                    if self.stick == own {
                        self.stick = None;
                        self.motion = Vec2::ZERO;
                    }
                }
                if let Some(look) = self.look.as_mut().filter(|l| l.id == id) {
                    look.dragged |= pos.distance(look.origin) > 3.;
                    if look.dragged && phase != Cancel {
                        self.look_delta += pos - look.last;
                        look.last = pos;
                    }
                    if phase == End && !look.dragged {
                        self.tap = Some(pos);
                    }
                    if phase != Move {
                        self.look = None;
                    }
                }
            }
        }
        false
    }
}

#[cfg(test)]
#[path = "input_tests.rs"]
mod tests;
