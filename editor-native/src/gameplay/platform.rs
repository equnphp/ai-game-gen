//! 平台跳跃。Y 向上，脚底为原点。限深模式复用相同的着地、跳跃和检查点语义。
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "PLATFORM_RULES";
type P = [i32; 3];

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
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub stick: [i16; 2],
    pub jump: bool,
    pub drop: bool,
}
#[derive(Clone, Debug, Serialize)]
pub struct State {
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
    pub ignored: Option<usize>,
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
    pub(super) fn origin(&self, tick: u32) -> P {
        self.at(tick).lo
    }
    fn at(&self, t: u32) -> Bounds {
        let h = u32::from(self.half).max(1);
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
        Ok(())
    }
}
impl State {
    pub(super) fn start(r: &Rules) -> Result<Self> {
        r.validate()?;
        let mut s = Self {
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
            ignored: None,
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
                s.support = Some(i)
            }
        }
        if s.support.is_none() {
            return Err(BAD);
        }
        Ok(s)
    }
    fn restore(&mut self, r: &Rules) -> Result<()> {
        self.failures = self.failures.checked_add(1).ok_or(BAD)?;
        self.vertical = 0;
        self.air_used = false;
        self.buffer = 0;
        self.grace = 0;
        self.ignored = None;
        // 升降台可能盖住旧旗点。只选当前可站立的静态落点，拒绝把玩家送进实体。
        for p in [self.checkpoint, r.spawn] {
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
                    self.support = Some(i);
                    return Ok(());
                }
            }
        }
        Err("PLATFORM_NO_SAFE_SPAWN")
    }
    fn horizontal(&mut self, r: &Rules, axis: usize, mut delta: i32) {
        let body = r.body(self.foot);
        for (i, b) in r.blocks.iter().enumerate() {
            if b.kind == Kind::OneWay || self.stomped.contains(&i) || Some(i) == self.support {
                continue;
            }
            let wall = b.at(self.tick);
            if !body.sides(wall, axis) {
                continue;
            }
            if body.hi[axis] <= wall.lo[axis] {
                delta = delta.min(wall.lo[axis] - body.hi[axis])
            }
            if body.lo[axis] >= wall.hi[axis] {
                delta = delta.max(wall.hi[axis] - body.lo[axis])
            }
        }
        self.foot[axis] += delta;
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
            Kind::Checkpoint => self.checkpoint = self.foot,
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
    fn vertical(&mut self, r: &Rules, carry: i32) {
        let body = r.body(self.foot);
        let mut offset = self.vertical + carry;
        let mut landing = None;
        // 以旧支撑面判断接近方向，以新支撑面夹紧最终位移。上穿单向板与贴侧面都不会补跳。
        for (i, b) in r.blocks.iter().enumerate() {
            if self.stomped.contains(&i) || self.ignored == Some(i) {
                continue;
            }
            let now = b.at(self.tick);
            if !body.sides(now, 1) {
                continue;
            }
            let old = b.at(self.tick - 1);
            let down = now.hi[1] - body.lo[1];
            if body.lo[1] >= old.hi[1] && offset <= down {
                if landing.is_none() || offset < down {
                    offset = down;
                    landing = Some(i)
                }
            } else if b.kind != Kind::OneWay
                && body.hi[1] <= old.lo[1]
                && offset >= now.lo[1] - body.hi[1]
            {
                offset = now.lo[1] - body.hi[1];
                self.vertical = 0;
                landing = None;
            }
        }
        let grounded = self.support.take().is_some();
        self.foot[1] += offset;
        if let Some(i) = landing {
            self.land(r, i)
        } else if grounded {
            self.grace = r.grace
        } else {
            self.grace = self.grace.saturating_sub(1)
        }
    }
    pub(super) fn apply(&mut self, r: &Rules, input: &Action) -> Result<()> {
        if input.stick.iter().any(|n| n.unsigned_abs() > 1000)
            || !r.depth && input.stick[1] != 0
            || input.jump && input.drop
        {
            return Err("PLATFORM_INPUT");
        }
        self.tick = self.tick.checked_add(1).ok_or(BAD)?;
        if self
            .ignored
            .is_some_and(|i| self.foot[1] + r.height < r.blocks[i].at(self.tick).lo[1])
        {
            self.ignored = None
        }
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
        self.horizontal(r, 0, carry[0] + (v[0] * factor).round() as i32);
        self.horizontal(r, 2, carry[2] + (v[1] * factor).round() as i32);
        self.vertical = (self.vertical - r.gravity).max(-3000);
        self.vertical(r, if self.support.is_some() { carry[1] } else { 0 });
        self.buffer = self.buffer.saturating_sub(1);
        let body = r.body(self.foot);
        if self.foot[1] <= r.kill_y
            || self.foot.iter().any(|n| n.unsigned_abs() > 16_000_000)
            || r.blocks.iter().enumerate().any(|(i, b)| {
                !self.stomped.contains(&i) && b.kind != Kind::OneWay && body.inside(b.at(self.tick))
            })
        {
            self.restore(r)?
        }
        Ok(())
    }
}
