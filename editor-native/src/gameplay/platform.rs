//! 平台跳跃。Y 向上，脚底为原点。限深模式复用相同的着地、跳跃和检查点语义。
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLATFORM_RULES";
type P = [i32; 3];
#[path = "pendulum.rs"]
pub(crate) mod swing;
fn zero(n: &u16) -> bool {
    *n == 0
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Kind {
    Solid,
    OneWay,
    Spring,
    Checkpoint,
    DoubleJump,
    Stomp,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub min: P,
    pub max: P,
    pub kind: Kind,
    /// 以 half 个固定步从原点到达偏移终点，再等速返回。0 只允许静止。
    pub travel: P,
    pub half: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub combat: Option<super::deck::Combat>,
    pub spawn: P,
    pub radius: i32,
    pub height: i32,
    pub kill_y: i32,
    pub depth: bool,
    pub jump: i32,
    pub speed: i32,
    pub gravity: i32,
    pub grace: u8,
    pub buffer: u8,
    pub blocks: Vec<Block>,
    // 仅以非零扩展参与绑定，旧关卡的规则字节保持不变。
    #[serde(default, skip_serializing_if = "zero")]
    pub pickups: u16,
    #[serde(default, skip_serializing_if = "zero")]
    pub pendulums: u16,
    // 0 保留历史检查点含义。中途旗须位于非首尾、静止且能容纳角色的台面。
    #[serde(default, skip_serializing_if = "zero")]
    pub respawn_index: u16,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub stick: [i16; 2],
    pub jump: bool,
    pub drop: bool,
    // 关闭时保持旧回放的指令字节和链摘要。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub strike: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct State {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub battle: Option<super::deck::Battle>,
    pub tick: u32,
    pub foot: P,
    pub vertical: i32,
    pub support: Option<usize>,
    pub grace: u8,
    pub buffer: u8,
    pub jump_held: bool,
    pub double: bool,
    pub air_used: bool,
    pub checkpoint: P,
    pub failures: u32,
    pub stomped: BTreeSet<usize>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub collected: BTreeSet<usize>,
    pub ignored: Option<usize>,
    // 只用于试玩姿态与预测线，从输入重放恢复，不参与存档哈希或碰撞。
    #[serde(skip)]
    pub stride: u32,
    // 离地时维持上一次真正站稳的平台编号，落到新台或回档后再更新。
    #[serde(skip)]
    pub last_support: usize,
    #[serde(skip)]
    pub moving: bool,
    #[serde(skip)]
    pub facing: i8,
    #[serde(skip)]
    pub stick: [i16; 2],
}
#[derive(Clone, Copy)]
struct Bounds {
    lo: P,
    hi: P,
}
impl Bounds {
    fn overlap(self, b: Self, i: usize) -> bool {
        self.hi[i] > b.lo[i] && self.lo[i] < b.hi[i]
    }
    fn sides(self, b: Self, axis: usize) -> bool {
        (0..3).all(|i| i == axis || self.overlap(b, i))
    }
    fn inside(self, b: Self) -> bool {
        self.sides(b, 1) && self.overlap(b, 1)
    }
}
impl Block {
    pub(crate) fn origin(&self, tick: u32) -> P {
        self.at(tick).lo
    }
    fn at(&self, t: u32) -> Bounds {
        if self.half == 0 || self.travel == [0; 3] {
            return Bounds {
                lo: self.min,
                hi: self.max,
            };
        }
        let h = u32::from(self.half);
        let phase = t % (2 * h);
        let offset = phase.min(2 * h - phase);
        let shift = |p: P| {
            std::array::from_fn(|i| {
                p[i] + (i64::from(self.travel[i]) * i64::from(offset) / i64::from(h)) as i32
            })
        };
        Bounds {
            lo: shift(self.min),
            hi: shift(self.max),
        }
    }
}
impl Rules {
    fn body(&self, [x, y, z]: P) -> Bounds {
        Bounds {
            lo: [x - self.radius, y, z - self.radius],
            hi: [x + self.radius, y + self.height, z + self.radius],
        }
    }
    fn validate(&self) -> Result<()> {
        if self.blocks.is_empty()
            || self.blocks.len() > 512
            || usize::from(self.pickups.max(self.pendulums)) >= self.blocks.len()
            || self.pickups.max(self.pendulums) > 7
            || !(1..=2000).contains(&self.radius)
            || !(1..=8000).contains(&self.height)
            || !(1..=2000).contains(&self.jump)
            || !(1..=1000).contains(&self.speed)
            || !(1..=500).contains(&self.gravity)
            || !(-5_000_000..=5_000_000).contains(&self.kill_y)
            || self.spawn[1] <= self.kill_y
            || self.spawn.iter().any(|n| n.unsigned_abs() > 5_000_000)
        {
            return Err(BAD);
        }
        if self.respawn_index != 0 {
            let i = usize::from(self.respawn_index);
            if i + 1 >= self.blocks.len() {
                return Err(BAD);
            }
            let b = &self.blocks[i];
            if b.kind != Kind::Checkpoint
                || b.max[1] <= self.kill_y
                || [0, 2]
                    .into_iter()
                    .any(|a| i64::from(b.max[a]) - i64::from(b.min[a]) < i64::from(self.radius) * 2)
            {
                return Err(BAD);
            }
        }
        for b in &self.blocks {
            if (0..3).any(|i| {
                b.min[i] >= b.max[i]
                    || b.min[i].unsigned_abs() > 5_000_000
                    || b.max[i].unsigned_abs() > 5_000_000
                    || b.travel[i].unsigned_abs() > u32::from(b.half) * 500
                    || b.travel[i].unsigned_abs() > 1_000_000
            }) || !self.depth && b.travel[2] != 0
                || b.kind == Kind::Checkpoint && b.travel != [0; 3]
            {
                return Err(BAD);
            }
        }
        if self.combat.as_ref().is_some_and(|c| !c.valid(self)) {
            return Err(BAD);
        }
        Ok(())
    }
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        r.validate()?;
        let mut s = Self {
            battle: r.combat.as_ref().map(|c| super::deck::Battle::start(c, r)),
            tick: 0,
            foot: r.spawn,
            vertical: 0,
            support: None,
            grace: 0,
            buffer: 0,
            jump_held: false,
            double: false,
            air_used: false,
            checkpoint: r.spawn,
            failures: 0,
            stomped: BTreeSet::new(),
            collected: BTreeSet::new(),
            ignored: None,
            stride: 0,
            last_support: 0,
            moving: false,
            facing: 1,
            stick: [0; 2],
        };
        let body = r.body(s.foot);
        for (i, b) in r.blocks.iter().enumerate() {
            let area = b.at(0);
            // 单向板只阻挡从上方落下的脚底。头部可与下表面重叠，出生和复位同样处理。
            if b.kind != Kind::OneWay && body.inside(area) {
                return Err(BAD);
            }
            if s.foot[1] == area.hi[1]
                && body.sides(area, 1)
                && b.kind == Kind::Solid
                && b.travel == [0; 3]
            {
                s.last_support = i;
                s.support = Some(i)
            }
        }
        if s.support.is_none() {
            return Err(BAD);
        }
        Ok(s)
    }
    fn restore(&mut self, r: &Rules) -> Result<()> {
        if let (Some(b), Some(c)) = (&mut self.battle, &r.combat) {
            b.reset(c);
            self.facing = 1;
        }
        self.moving = false;
        self.stick = [0; 2];
        self.failures = self.failures.checked_add(1).ok_or(BAD)?;
        self.vertical = 0;
        self.air_used = false;
        self.buffer = 0;
        self.grace = 0;
        self.ignored = None;
        // 升降台可能盖住旧旗点。只选当前可站立的静态落点，拒绝把玩家送进实体。
        for p in [self.checkpoint, r.spawn] {
            if p[1] <= r.kill_y {
                continue;
            }
            let body = r.body(p);
            if r.blocks.iter().enumerate().any(|(i, b)| {
                !self.stomped.contains(&i) && b.kind != Kind::OneWay && body.inside(b.at(self.tick))
            }) {
                continue;
            }
            for (i, b) in r.blocks.iter().enumerate() {
                if b.travel == [0; 3]
                    && matches!(b.kind, Kind::Solid | Kind::Checkpoint)
                    && p[1] == b.max[1]
                    && body.sides(b.at(self.tick), 1)
                {
                    self.foot = p;
                    self.last_support = i;
                    self.support = Some(i);
                    return Ok(());
                }
            }
        }
        Err("PLATFORM_NO_SAFE_SPAWN")
    }
    // 固定步依次解 X、Z、Y。用旧面确定角色原来在哪侧，再用新面约束位移。
    // 即使薄墙一步跨过整个角色，也必须把人推向原来所在的一侧。
    fn horizontal(&mut self, r: &Rules, axis: usize, delta: i32) -> bool {
        let body = r.body(self.foot);
        let (mut low, mut high) = (i32::MIN, i32::MAX);
        for (i, b) in r.blocks.iter().enumerate() {
            if b.kind == Kind::OneWay || self.stomped.contains(&i) {
                continue;
            }
            let old = b.at(self.tick - 1);
            // 解 X 时 Z 尚未移动；解 Z 时 X 已到新位置。Y 均取步首，
            // 避免把正在上升的脚下平台当作横向障碍。
            if !body.overlap(old, 1) || (axis == 0 && !body.overlap(old, 2)) {
                continue;
            }
            let now = b.at(self.tick);
            if axis == 2 && !body.overlap(now, 0) {
                continue;
            }
            if body.hi[axis] <= old.lo[axis] {
                high = high.min(now.lo[axis] - body.hi[axis]);
            } else if body.lo[axis] >= old.hi[axis] {
                low = low.max(now.hi[axis] - body.lo[axis]);
            }
        }
        // 载台的切向携带可以被墙截短；只有相向实体间已无容身空间时才算挤压。
        if low > high {
            return false;
        }
        self.foot[axis] += delta.clamp(low, high);
        true
    }
    fn launch(&mut self, r: &Rules) {
        self.vertical = r.jump;
        self.buffer = 0;
        self.grace = 0;
        self.support = None;
    }
    fn land(&mut self, r: &Rules, i: usize) {
        self.vertical = 0;
        self.support = Some(i);
        self.grace = r.grace;
        self.air_used = false;
        match r.blocks[i].kind {
            // 历史关卡继续按接触点恢复。带中途旗时不能让终点覆盖尚未收齐信件的重生位置。
            Kind::Checkpoint if r.respawn_index == 0 && r.combat.is_none() => {
                self.checkpoint = self.foot
            }
            Kind::DoubleJump => self.double = true,
            Kind::Stomp => {
                self.stomped.insert(i);
                self.launch(r)
            }
            Kind::Spring => {
                self.launch(r);
                self.vertical += r.jump / 2
            }
            _ => {}
        }
        if self.buffer > 0 {
            self.launch(r)
        }
    }
    fn vertical(&mut self, r: &Rules, carry: i32) -> bool {
        let body = r.body(self.foot);
        let wanted = self.vertical + carry;
        let (mut floor, mut ceiling) = (i32::MIN, i32::MAX);
        let mut landing = None;
        // 分开求脚下最高的面与头顶最低的面。不能让后枚举的升降台覆盖先前的顶棚约束。
        for (i, b) in r.blocks.iter().enumerate() {
            if self.stomped.contains(&i) || self.ignored == Some(i) {
                continue;
            }
            let now = b.at(self.tick);
            if !body.sides(now, 1) {
                continue;
            }
            let old = b.at(self.tick - 1);
            if body.lo[1] >= old.hi[1] {
                let rise = now.hi[1] - body.lo[1];
                if rise > floor {
                    floor = rise;
                    landing = Some(i);
                }
            } else if b.kind != Kind::OneWay && body.hi[1] <= old.lo[1] {
                ceiling = ceiling.min(now.lo[1] - body.hi[1]);
            }
        }
        if floor > ceiling {
            return false;
        }
        let grounded = self.support.take().is_some();
        self.foot[1] += wanted.clamp(floor, ceiling);
        if wanted >= ceiling {
            self.vertical = 0;
        }
        if let Some(i) = landing.filter(|_| wanted <= floor) {
            self.land(r, i)
        } else if grounded {
            self.grace = r.grace
        } else {
            self.grace = self.grace.saturating_sub(1)
        }
        true
    }
    pub(super) fn apply(&mut self, r: &Rules, input: &Action) -> Result<()> {
        if input.stick.iter().any(|n| n.unsigned_abs() > 1000)
            || !r.depth && input.stick[1] != 0
            || input.jump && input.drop
            || input.strike && r.combat.is_none()
        {
            return Err("PLATFORM_INPUT");
        }
        self.tick = self.tick.checked_add(1).ok_or(BAD)?;
        let previous_contact = (self.support, self.foot);
        let stunned = self.battle.as_ref().is_some_and(|b| b.stun != 0);
        let push = self.battle.as_ref().map_or(0, |b| b.displacement());
        let locked = Action {
            stick: [0, 0],
            jump: false,
            drop: false,
            strike: false,
        };
        let input = if stunned { &locked } else { input };
        if input.drop
            && self
                .support
                .is_some_and(|i| r.blocks[i].kind == Kind::OneWay)
        {
            self.ignored = self.support.take();
            self.buffer = 0;
            self.grace = 0;
        }
        let carry = if let Some(i) = self.support {
            let b = &r.blocks[i];
            let now = b.at(self.tick);
            let old = b.at(self.tick - 1);
            std::array::from_fn(|a| now.lo[a] - old.lo[a])
        } else {
            [0; 3]
        };
        let start = self.foot;
        self.stick = input.stick;
        let pressed = input.jump && !self.jump_held;
        if pressed {
            self.buffer = r.buffer.saturating_add(1)
        }
        if self.buffer > 0 && (self.support.is_some() || self.grace > 0) {
            self.launch(r)
        } else if pressed && self.double && !self.air_used {
            self.launch(r);
            self.air_used = true
        } else if !input.jump && self.jump_held && self.vertical > 0 {
            self.vertical /= 2
        }
        self.jump_held = input.jump;
        let v = input.stick.map(f64::from);
        let factor = f64::from(r.speed) / v[0].hypot(v[1]).max(1000.);
        self.vertical = (self.vertical - r.gravity).max(-3000);
        if !self.horizontal(r, 0, carry[0] + push + (v[0] * factor).round() as i32)
            || !self.horizontal(r, 2, carry[2] + (v[1] * factor).round() as i32)
            || !self.vertical(r, if self.support.is_some() { carry[1] } else { 0 })
        {
            return self.restore(r);
        }
        self.buffer = self.buffer.saturating_sub(1);
        let body = r.body(self.foot);
        // 单向板只接脚底。脚已穿面、离开投影或已落到别处，就结束本次下穿。
        // 若等头顶低于板底，低净空处角色会永久失去再次着陆的机会。
        if self.ignored.is_some_and(|i| {
            let plate = r.blocks[i].at(self.tick);
            self.support.is_some() || body.lo[1] < plate.hi[1] || !body.sides(plate, 1)
        }) {
            self.ignored = None;
        }
        if self.foot[1] <= r.kill_y
            || self.foot.iter().any(|n| n.unsigned_abs() > 16_000_000)
            || r.blocks.iter().enumerate().any(|(i, b)| {
                !self.stomped.contains(&i) && b.kind != Kind::OneWay && body.inside(b.at(self.tick))
            })
        {
            return self.restore(r);
        }
        if swing::hit(r, start, self.foot, self.tick) {
            return self.restore(r);
        }
        if let (Some(mut b), Some(c)) = (self.battle.take(), &r.combat) {
            if input.stick[0] != 0 {
                self.facing = input.stick[0].signum() as i8;
            }
            let hurt = b.step(r, c, self, input.strike, previous_contact);
            let dead = b.hp == 0;
            if b.swing != 0 {
                self.facing = b.direction;
            }
            self.battle = Some(b);
            if dead {
                return self.restore(r);
            }
            if hurt {
                // 本步落地受击不激活新旗。下一步从当前真实脚点施加冲量并照常扫掠墙体。
                self.support = None;
                self.vertical = 54;
                self.buffer = 0;
                self.grace = 0;
                self.moving = false;
                return Ok(());
            }
        }
        if let Some(i) = self.support {
            // 落地且通过本步所有伤害判定才点亮旗帜，复位点固定在平台中央，走到边缘不改写它。
            if i != 0 && i == usize::from(r.respawn_index) {
                let b = &r.blocks[i];
                self.checkpoint = [
                    (b.min[0] + b.max[0]) / 2,
                    b.max[1],
                    (b.min[2] + b.max[2]) / 2,
                ];
            }
            // 信件属于台面。确认安全着陆才领取，回到检查点不重复计数。
            if i > 0 && i <= usize::from(r.pickups) {
                self.collected.insert(i);
            }
            self.last_support = i;
        }
        // 站在移动台上不做踏步，被墙挡住也不累加步幅。
        let dx = self.foot[0] - start[0] - carry[0];
        let dz = self.foot[2] - start[2] - carry[2];
        if input.stick[0] != 0 && r.combat.is_none() {
            self.facing = input.stick[0].signum() as i8;
        }
        self.moving = self.support.is_some() && input.stick != [0; 2] && (dx != 0 || dz != 0);
        if self.moving {
            self.stride = (self.stride + (dx as f32).hypot(dz as f32).round() as u32) % 1440;
        }
        Ok(())
    }
}

#[cfg(test)]
mod moving_contact_tests {
    use super::*;

    const IDLE: Action = Action {
        stick: [0; 2],
        jump: false,
        drop: false,
        strike: false,
    };

    fn solid(min: P, max: P) -> Block {
        Block {
            min,
            max,
            kind: Kind::Solid,
            travel: [0; 3],
            half: 0,
        }
    }

    fn course(depth: bool) -> Rules {
        Rules {
            spawn: [1000, 0, 1000],
            radius: 50,
            height: 200,
            kill_y: -1000,
            pickups: 0,
            pendulums: 0,
            respawn_index: 0,
            combat: None,
            depth,
            jump: 160,
            speed: 200,
            gravity: 40,
            grace: 2,
            buffer: 2,
            blocks: vec![solid([0, -100, 0], [2200, 0, 2200])],
        }
    }

    #[test]
    fn moving_thin_wall_pushes_on_the_original_side_even_against_input() {
        for axis in [0, 2] {
            for direction in [-1, 1] {
                let mut r = course(axis == 2);
                let mut wall = solid([500, 0, 500], [1500, 600, 1500]);
                let centre = 1000 - direction * 250;
                wall.min[axis] = centre - 5;
                wall.max[axis] = centre + 5;
                wall.travel[axis] = direction * 500;
                wall.half = 1;
                r.blocks.push(wall);
                let mut s = State::start(&r).unwrap();
                let mut input = IDLE;
                input.stick[axis / 2] = (-direction * 1000) as i16;
                s.apply(&r, &input).unwrap();
                assert_eq!(s.foot[axis], 1000 + direction * 305);
                assert_eq!(s.support, Some(0));
                // 折返时不能像磁铁一样把人带回。
                s.apply(&r, &IDLE).unwrap();
                assert_eq!(s.foot[axis], 1000 + direction * 305);
                assert_eq!(s.failures, 0);
            }
        }
    }

    #[test]
    fn rider_slides_against_wall_and_then_follows_returning_platform() {
        for axis in [0, 2] {
            let mut r = course(axis == 2);
            let mut carrier = solid([0, 140, 0], [1600, 160, 1600]);
            carrier.kind = Kind::OneWay;
            carrier.half = 8;
            carrier.travel[axis] = 800;
            let mut wall = solid([0, 0, 0], [1800, 600, 1800]);
            wall.min[axis] = 1100;
            wall.max[axis] = 1110;
            r.blocks.extend([carrier, wall]);
            let mut s = State::start(&r).unwrap();
            for _ in 0..6 {
                s.apply(&r, &Action { jump: true, ..IDLE }).unwrap();
            }
            assert_eq!(s.support, Some(1));
            for expected in [1050, 1050, 950] {
                s.apply(&r, &IDLE).unwrap();
                assert_eq!(s.foot[axis], expected);
                assert_eq!(s.support, Some(1));
                assert_eq!(s.failures, 0);
            }
        }
    }

    #[test]
    fn squeezing_walls_recover_once_in_either_block_order() {
        for reverse in [false, true] {
            let mut r = course(false);
            let pusher = Block {
                travel: [500, 0, 0],
                half: 2,
                ..solid([850, 0, 0], [860, 500, 2000])
            };
            let stop = solid([1420, 0, 0], [1440, 500, 2000]);
            let mut walls = [pusher, stop];
            if reverse {
                walls.reverse();
            }
            r.blocks.extend(walls);
            let mut s = State::start(&r).unwrap();
            s.apply(
                &r,
                &Action {
                    stick: [1000, 0],
                    ..IDLE
                },
            )
            .unwrap();
            assert_eq!(s.foot[0], 1200);
            s.apply(&r, &IDLE).unwrap();
            assert_eq!(s.failures, 1);
            assert_eq!(s.foot, r.spawn);
            assert_eq!(s.support, Some(0));
            assert_eq!((s.vertical, s.grace, s.buffer), (0, 0, 0));
        }
    }

    #[test]
    fn lowering_ceiling_blocks_checkpoint_and_uses_clear_spawn() {
        let mut r = course(false);
        r.blocks[0].max[0] = 1100;
        r.blocks.push(Block {
            kind: Kind::Checkpoint,
            ..solid([1100, -100, 0], [1600, 0, 2000])
        });
        r.blocks.push(Block {
            half: 2,
            travel: [0, -500, 0],
            ..solid([1100, 660, 0], [1600, 670, 2000])
        });
        let mut s = State::start(&r).unwrap();
        s.apply(
            &r,
            &Action {
                stick: [1000, 0],
                ..IDLE
            },
        )
        .unwrap();
        assert_eq!(s.checkpoint, [1200, 0, 1000]);
        s.apply(&r, &IDLE).unwrap();
        assert_eq!(s.failures, 1);
        assert_eq!(s.foot, r.spawn);
        assert_eq!(s.support, Some(0));
    }

    #[test]
    fn rising_carrier_cannot_pass_a_thin_ceiling() {
        for reverse in [false, true] {
            let mut r = course(false);
            r.blocks[0].max[0] = 1100;
            let mut pair = [
                Block {
                    half: 3,
                    travel: [0, 300, 0],
                    ..solid([1100, -120, 0], [1800, -100, 2000])
                },
                solid([1100, 250, 0], [1800, 255, 2000]),
            ];
            if reverse {
                pair.reverse();
            }
            r.blocks.extend(pair);
            let mut s = State::start(&r).unwrap();
            s.apply(
                &r,
                &Action {
                    stick: [1000, 0],
                    ..IDLE
                },
            )
            .unwrap();
            assert_eq!(s.foot, [1200, 0, 1000]);
            assert_eq!(s.support, Some(if reverse { 2 } else { 1 }));
            s.apply(&r, &IDLE).unwrap();
            assert_eq!(s.failures, 1);
            assert_eq!(s.foot, r.spawn);
            assert_eq!(s.support, Some(0));
        }
    }

    #[test]
    fn no_clear_spawn_rejects_the_candidate() {
        let mut r = course(false);
        r.blocks.push(Block {
            half: 1,
            travel: [0, -200, 0],
            ..solid([0, 300, 0], [1800, 310, 2000])
        });
        let mut candidate = State::start(&r).unwrap();
        assert_eq!(candidate.apply(&r, &IDLE), Err("PLATFORM_NO_SAFE_SPAWN"));
    }

    #[test]
    fn drop_through_can_land_again_without_head_clearance() {
        let mut r = course(false);
        r.blocks.push(Block {
            kind: Kind::OneWay,
            ..solid([0, 140, 0], [2000, 160, 2000])
        });
        let mut s = State::start(&r).unwrap();
        for _ in 0..3 {
            for _ in 0..6 {
                s.apply(&r, &Action { jump: true, ..IDLE }).unwrap();
            }
            assert_eq!(s.support, Some(1));
            s.apply(&r, &Action { drop: true, ..IDLE }).unwrap();
            assert_eq!(s.ignored, None);
            for _ in 0..2 {
                s.apply(&r, &IDLE).unwrap();
            }
            assert_eq!(s.support, Some(0));
            assert_eq!(s.failures, 0);
        }
    }
}
