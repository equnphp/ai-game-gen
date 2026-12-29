//! 射击动作只消费本步碰撞后位移和确认的战斗事件。移动、受创与开火可同时发生。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Move,
    Cover,
    Fire,
    Hurt,
    Down,
}

#[derive(Clone, Debug)]
pub struct Motion {
    pub phase: Phase,
    pub stride: u16,
    pub shot_age: u8,
    pub hurt_age: u8,
    pub down_age: u8,
    pub delta: [f64; 2],
    pub crouched: bool,
}
impl Default for Motion {
    fn default() -> Self {
        Self {
            phase: Phase::Idle,
            stride: 0,
            shot_age: 255,
            hurt_age: 255,
            down_age: 255,
            delta: [0.; 2],
            crouched: false,
        }
    }
}
impl Motion {
    pub fn step(&mut self, delta: [f64; 2], shot: bool, hurt: bool, crouch: bool, down: bool) {
        self.down_age = if !down {
            255
        } else if self.phase == Phase::Down {
            self.down_age.saturating_add(1)
        } else {
            0
        };
        self.shot_age = if shot {
            0
        } else {
            self.shot_age.saturating_add(1)
        };
        self.hurt_age = if hurt {
            0
        } else {
            self.hurt_age.saturating_add(1)
        };
        self.crouched = crouch && !down;
        self.delta = if down { [0.; 2] } else { delta };
        let mm = self.delta[0].hypot(self.delta[1]).round() as u32;
        self.stride = ((u32::from(self.stride) + mm % 1440) % 1440) as u16;
        self.phase = if down {
            Phase::Down
        } else if self.hurt_age < 12 {
            Phase::Hurt
        } else if self.shot_age < 7 {
            Phase::Fire
        } else if crouch {
            Phase::Cover
        } else if mm > 0 {
            Phase::Move
        } else {
            Phase::Idle
        };
    }
    pub fn local(&self, [x, z]: [f64; 2]) -> [f32; 2] {
        // 角色朝向在开火时指向目标，脚步仍服从移动方向，能侧移和后退。
        let [dx, dz] = self.delta;
        [(x * dx + z * dz) as f32, (x * dz - z * dx) as f32]
    }
}
