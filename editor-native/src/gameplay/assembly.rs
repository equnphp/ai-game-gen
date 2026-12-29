//! GAME-02 的平移刚性装配。Y 向上，盒体以最小角和毫米尺寸表示。
//! 一条指令推进一个 60 Hz 固定步。碰撞沿 X、Z、Y 顺序扫掠，不模拟旋转或弯曲。
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, &'static str>;
type Point = [i32; 3];
const INVALID: &str = "ASSEMBLY_INVALID";
const JOINT: &str = "ASSEMBLY_JOINT";
const LIMIT: &str = "ASSEMBLY_LIMIT";
const CONTACT: &str = "ASSEMBLY_CONTACT";
const SCALE: i64 = 1000;
const EXTENT: i32 = 1_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Face {
    NegX,
    PosX,
    NegZ,
    PosZ,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub id: u16,
    pub at: Point,
    pub size: Point,
    pub fixed: bool,
    pub mass: u16,
    /// 接触面摩擦系数，千分比。
    pub friction: u16,
    pub climb: Vec<Face>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub id: u16,
    pub a: u16,
    pub b: u16,
    /// 两个许可接点的局部毫米坐标。必须位于相向的面内，边线与角不算接点。
    pub anchor_a: Point,
    pub anchor_b: Point,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub world: Point,
    pub parts: Vec<Part>,
    pub joints: Vec<Joint>,
    pub initial_links: Vec<u16>,
    pub spawn: Point,
    pub actor_size: Point,
    pub walk_step: i32,
    pub climb_step: i32,
    pub stamina: u16,
    pub climb_cost: u16,
    /// 重力为每步的速度增量。力的单位为质量 × 毫米 / 步²。
    pub gravity: i32,
    pub max_force: i32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Action {
    Tick,
    Connect { joint: u16 },
    Detach { joint: u16 },
    Force { part: u16, force: Point },
    Walk { dx: i32, dz: i32 },
    Climb { part: u16 },
}

#[derive(Clone, Debug, Serialize)]
pub struct Motion {
    pub id: u16,
    pub at: Point,
    /// 微米 / 步和上次不足一毫米的余量，减少重物受到小推力时的截断损失。
    pub velocity: [i64; 3],
    pub remainder: [i64; 3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Recovery {
    Detached,
    Exhausted,
    Fell,
}

#[derive(Clone, Debug, Serialize)]
pub struct State {
    pub parts: Vec<Motion>,
    pub links: BTreeSet<u16>,
    pub actor: Point,
    pub vertical_speed: i32,
    pub support: Option<u16>,
    pub climbing: Option<u16>,
    pub stamina: u16,
    pub recovery: Option<Recovery>,
}

#[derive(Clone, Copy)]
struct Bounds {
    at: Point,
    size: Point,
}

impl Bounds {
    fn fits(self, world: Point) -> bool {
        (0..3).all(|i| {
            (1..=world[i]).contains(&self.size[i])
                && (0..=world[i] - self.size[i]).contains(&self.at[i])
        })
    }

    fn end(self, axis: usize) -> i32 {
        self.at[axis] + self.size[axis]
    }

    fn overlaps(self, b: Self, axis: usize) -> bool {
        self.at[axis] < b.end(axis) && b.at[axis] < self.end(axis)
    }

    fn intersects(self, b: Self) -> bool {
        (0..3).all(|i| self.overlaps(b, i))
    }

    fn stands_on(self, b: Self) -> bool {
        self.at[1] == b.end(1) && self.overlaps(b, 0) && self.overlaps(b, 2)
    }

    // 只在两个切向投影均有正面积时阻挡，贴着面滑行不算撞墙。
    fn sweep(self, b: Self, axis: usize, d: i32) -> i32 {
        if (0..3).any(|i| i != axis && !self.overlaps(b, i)) {
            return d;
        }
        if d > 0 && self.end(axis) <= b.at[axis] {
            d.min(b.at[axis] - self.end(axis))
        } else if d < 0 && self.at[axis] >= b.end(axis) {
            d.max(b.end(axis) - self.at[axis])
        } else {
            d
        }
    }

    fn wall(self, world: Point, axis: usize, d: i32) -> i32 {
        d.clamp(-self.at[axis], world[axis] - self.end(axis))
    }
}

impl Rules {
    fn index(&self, id: u16) -> Result<usize> {
        self.parts.iter().position(|p| p.id == id).ok_or(INVALID)
    }

    fn joint(&self, id: u16) -> Result<&Joint> {
        self.joints.iter().find(|j| j.id == id).ok_or(JOINT)
    }

    fn validate(&self) -> Result<()> {
        if self.world.iter().any(|&n| !(1..=EXTENT).contains(&n))
            || !(1..=64).contains(&self.parts.len())
            || self.joints.len() > 256
            || self.initial_links.len() >= self.parts.len()
            || !(1..=100).contains(&self.gravity)
            || !(1..=EXTENT).contains(&self.max_force)
            || !(1..=self.stamina).contains(&self.climb_cost)
            || !(1..=1000).contains(&self.climb_step)
            || !(1..=1000).contains(&self.walk_step)
            || !(Bounds {
                at: self.spawn,
                size: self.actor_size,
            })
            .fits(self.world)
        {
            return Err(INVALID);
        }
        let mut ids = BTreeSet::new();
        for p in &self.parts {
            if p.id == 0
                || !ids.insert(p.id)
                || p.mass == 0
                || p.friction > 1000
                || p.climb.len() > 4
                || p.climb
                    .iter()
                    .enumerate()
                    .any(|(i, f)| p.climb[..i].contains(f))
                || !(Bounds {
                    at: p.at,
                    size: p.size,
                })
                .fits(self.world)
            {
                return Err(INVALID);
            }
        }
        ids.clear();
        for j in &self.joints {
            if j.id == 0 || !ids.insert(j.id) || j.a == j.b {
                return Err(JOINT);
            }
            let normal = |id, at: Point| -> Result<i32> {
                let size = self.parts[self.index(id)?].size;
                let mut face = 0;
                for i in 0..3 {
                    if !(0..=size[i]).contains(&at[i]) {
                        return Err(JOINT);
                    }
                    if at[i] == 0 || at[i] == size[i] {
                        if face != 0 {
                            return Err(JOINT);
                        }
                        face = (i as i32 + 1) * if at[i] == 0 { -1 } else { 1 };
                    }
                }
                if face == 0 { Err(JOINT) } else { Ok(face) }
            };
            if normal(j.a, j.anchor_a)? != -normal(j.b, j.anchor_b)? {
                return Err(JOINT);
            }
        }
        Ok(())
    }
}

impl State {
    fn body(&self, r: &Rules, i: usize) -> Bounds {
        Bounds {
            at: self.parts[i].at,
            size: r.parts[i].size,
        }
    }

    fn player(&self, r: &Rules) -> Bounds {
        Bounds {
            at: self.actor,
            size: r.actor_size,
        }
    }

    fn floor(&self, r: &Rules) -> Option<u16> {
        let p = self.player(r);
        (0..self.parts.len())
            .filter(|&i| p.stands_on(self.body(r, i)))
            .min_by_key(|&i| (!r.parts[i].fixed, self.parts[i].id))
            .map(|i| self.parts[i].id)
    }

    pub(super) fn start(r: &Rules) -> Result<Self> {
        r.validate()?;
        let mut s = Self {
            parts: r
                .parts
                .iter()
                .map(|p| Motion {
                    id: p.id,
                    at: p.at,
                    velocity: [0; 3],
                    remainder: [0; 3],
                })
                .collect(),
            links: r.initial_links.iter().copied().collect(),
            actor: r.spawn,
            vertical_speed: 0,
            support: None,
            climbing: None,
            stamina: r.stamina,
            recovery: None,
        };
        if s.links.len() != r.initial_links.len() {
            return Err(JOINT);
        }
        for i in 0..s.parts.len() {
            let b = s.body(r, i);
            if b.intersects(s.player(r)) || (0..i).any(|j| b.intersects(s.body(r, j))) {
                return Err(CONTACT);
            }
        }
        s.groups(r)?;
        s.support = s.floor(r);
        if !r.parts[r.index(s.support.ok_or(CONTACT)?)?].fixed {
            return Err(CONTACT);
        }
        Ok(s)
    }

    // 每个刚性分量只积分一次。接点必须已经贴合，建边不会隔墙吸附或瞬移任一部件。
    fn groups(&self, r: &Rules) -> Result<Vec<usize>> {
        let mut group: Vec<_> = (0..self.parts.len()).collect();
        for &id in &self.links {
            let link = r.joint(id)?;
            let a = r.index(link.a)?;
            let b = r.index(link.b)?;
            let (ga, gb) = (group[a], group[b]);
            if ga == gb {
                return Err("ASSEMBLY_CYCLE");
            }
            if (0..3).any(|i| {
                self.parts[a].at[i] + link.anchor_a[i] != self.parts[b].at[i] + link.anchor_b[i]
            }) {
                return Err(CONTACT);
            }
            for g in &mut group {
                if *g == gb {
                    *g = ga;
                }
            }
        }
        Ok(group)
    }

    // 同时考虑刚性连接和向下的接触链，不能把悬空分量内部的接触当作可靠支撑。
    fn supported(&self, r: &Rules, group: &[usize]) -> bool {
        let mut seen = BTreeSet::new();
        let mut todo = vec![];
        let actor = self.player(r);
        for (i, &g) in group.iter().enumerate() {
            if (actor.stands_on(self.body(r, i)) || self.climbing == Some(self.parts[i].id))
                && seen.insert(g)
            {
                todo.push(g);
            }
        }
        while let Some(g) = todo.pop() {
            for (i, &label) in group.iter().enumerate() {
                if label != g {
                    continue;
                }
                if r.parts[i].fixed || self.parts[i].at[1] == 0 {
                    return true;
                }
                for (j, &below) in group.iter().enumerate() {
                    if !seen.contains(&below) && self.body(r, i).stands_on(self.body(r, j)) {
                        seen.insert(below);
                        todo.push(below);
                    }
                }
            }
        }
        false
    }

    fn recover(&mut self, r: &Rules, reason: Recovery) -> Result<()> {
        let safe = Bounds {
            at: r.spawn,
            size: r.actor_size,
        };
        if (0..self.parts.len()).any(|i| safe.intersects(self.body(r, i))) {
            // 安全点可能被其他物件占用。拒绝候选帧，不能把人塞进实体内部。
            return Err("ASSEMBLY_RECOVERY_BLOCKED");
        }
        self.actor = r.spawn;
        self.vertical_speed = 0;
        self.support = self.floor(r);
        self.climbing = None;
        self.recovery = Some(reason);
        Ok(())
    }

    // 对整个装配体取最小许可位移，载人的部件还须保证乘员净空。
    fn translate(
        &mut self,
        r: &Rules,
        groups: &[usize],
        g: usize,
        axis: usize,
        wanted: i32,
        rider: bool,
    ) -> bool {
        // 多探一毫米但不多走，恰好在本步终点贴面时也清除法向速度。
        let probe = wanted + wanted.signum();
        let mut d = probe;
        let actor = self.player(r);
        for (i, &label) in groups.iter().enumerate() {
            if label != g {
                continue;
            }
            let b = self.body(r, i);
            d = b.wall(r.world, axis, d);
            if !rider {
                d = b.sweep(actor, axis, d);
            }
            for (j, &other) in groups.iter().enumerate() {
                if other != g {
                    d = b.sweep(self.body(r, j), axis, d);
                }
            }
        }
        if rider {
            d = actor.wall(r.world, axis, d);
            for (i, &other) in groups.iter().enumerate() {
                if other != g {
                    d = actor.sweep(self.body(r, i), axis, d);
                }
            }
        }
        let blocked = d != probe;
        if !blocked {
            d = wanted;
        }
        if rider {
            self.actor[axis] += d;
        }
        for (i, &label) in groups.iter().enumerate() {
            if label == g {
                self.parts[i].at[axis] += d;
            }
        }
        blocked
    }

    fn integrate(
        &mut self,
        r: &Rules,
        groups: &[usize],
        g: usize,
        force: Option<(usize, Point)>,
    ) -> Result<()> {
        let mut mass = 0_i64;
        let mut velocity = [0_i64; 3];
        let mut remainder = [0_i64; 3];
        let mut friction = 0_i64;
        let mut fixed = false;
        let mut rider = false;
        for (i, &label) in groups.iter().enumerate() {
            if label != g {
                continue;
            }
            let p = &r.parts[i];
            let b = self.body(r, i);
            let m = i64::from(p.mass);
            mass += m;
            fixed |= p.fixed;
            rider |= self.climbing.or(self.support) == Some(p.id);
            // 总质量小于 2^22，速度绝对值不超过 10^9，所有加权和都在 i64 内。
            for axis in 0..3 {
                velocity[axis] += self.parts[i].velocity[axis] * m;
                remainder[axis] += self.parts[i].remainder[axis] * m;
            }
            if b.at[1] == 0 {
                friction = friction.max(i64::from(p.friction));
            }
            for (j, &other) in groups.iter().enumerate() {
                if other != g && b.stands_on(self.body(r, j)) {
                    friction = friction.max(i64::from(p.friction.min(r.parts[j].friction)));
                }
            }
        }
        let applied = force.filter(|(i, _)| groups[*i] == g);
        if fixed && applied.is_some() {
            return Err("ASSEMBLY_FIXED");
        }

        for axis in [0, 2, 1] {
            if fixed {
                velocity[axis] = 0;
                remainder[axis] = 0;
                continue;
            }
            // 连接瞬间按总动量合速，拆开后各自继承原速度。只有支撑接触面施加摩擦。
            let push = applied.map_or(0, |(_, f)| i64::from(f[axis]) * SCALE);
            let mut v = (velocity[axis] + push) / mass;
            if axis == 1 {
                v -= i64::from(r.gravity) * SCALE;
            } else {
                let drag = friction * i64::from(r.gravity);
                v -= v.clamp(-drag, drag);
            }
            if v.abs() > i64::from(EXTENT) * SCALE {
                return Err(LIMIT);
            }
            let travel = v + remainder[axis] / mass;
            let wanted = i32::try_from(travel / SCALE).map_err(|_| LIMIT)?;
            let blocked = wanted != 0 && self.translate(r, groups, g, axis, wanted, rider);
            if !blocked {
                velocity[axis] = v;
                remainder[axis] = travel % SCALE;
            } else {
                // 只消除撞击法向速度，切向仍可滑行。
                velocity[axis] = 0;
                remainder[axis] = 0;
            }
        }
        for (i, &label) in groups.iter().enumerate() {
            if label == g {
                self.parts[i].velocity = velocity;
                self.parts[i].remainder = remainder;
            }
        }
        Ok(())
    }

    fn move_player(&mut self, r: &Rules, axis: usize, wanted: i32) -> i32 {
        let p = self.player(r);
        let mut d = p.wall(r.world, axis, wanted);
        for i in 0..self.parts.len() {
            d = p.sweep(self.body(r, i), axis, d);
        }
        self.actor[axis] += d;
        d
    }

    fn climb(&mut self, r: &Rules, id: u16) -> Result<()> {
        let i = r.index(id)?;
        let b = self.body(r, i);
        let p = self.player(r);
        let allowed = r.parts[i].climb.iter().any(|face| match face {
            Face::NegX => p.end(0) == b.at[0] && p.overlaps(b, 2),
            Face::PosX => p.at[0] == b.end(0) && p.overlaps(b, 2),
            Face::NegZ => p.end(2) == b.at[2] && p.overlaps(b, 0),
            Face::PosZ => p.at[2] == b.end(2) && p.overlaps(b, 0),
        });
        if !allowed || !p.overlaps(b, 1) || (self.support.is_none() && self.climbing != Some(id)) {
            return Err("ASSEMBLY_CLIMB_FACE");
        }
        if self.stamina < r.climb_cost {
            return self.recover(r, Recovery::Exhausted);
        }
        let rise = r.climb_step.min(b.end(1) - p.at[1]);
        if self.move_player(r, 1, rise) != rise {
            return Err("ASSEMBLY_CLIMB_BLOCKED");
        }
        self.stamina -= r.climb_cost;
        self.support = None;
        self.climbing = Some(id);
        self.vertical_speed = 0;
        if self.stamina == 0 && self.actor[1] < b.end(1) {
            return self.recover(r, Recovery::Exhausted);
        }
        Ok(())
    }

    fn walk(&mut self, r: &Rules, dx: i32, dz: i32) -> Result<()> {
        // 限制实际移动轴的步幅。侧视场景可以把 Z 厚度收窄到一毫米。
        if dx.unsigned_abs() > r.walk_step.min(r.actor_size[0]) as u32
            || dz.unsigned_abs() > r.walk_step.min(r.actor_size[2]) as u32
            || dx * dx + dz * dz > r.walk_step * r.walk_step
            || self.player(r).wall(r.world, 0, dx) != dx
            || self.player(r).wall(r.world, 2, dz) != dz
            || (dx == 0 && dz == 0)
        {
            return Err(LIMIT);
        }
        // 攀到顶端才可以横移上台；禁止以空中行走替代装配或攀爬。
        if let Some(wall) = self.climbing {
            if self.actor[1] != self.body(r, r.index(wall)?).end(1) {
                return Err(CONTACT);
            }
        } else if self.support.is_none() {
            return Err(CONTACT);
        }
        let x = self.move_player(r, 0, dx);
        let z = self.move_player(r, 2, dz);
        if x == 0 && z == 0 {
            return Err(CONTACT);
        }
        Ok(())
    }

    pub(super) fn apply(&mut self, r: &Rules, a: &Action) -> Result<()> {
        self.recovery = None;
        let mut groups = self.groups(r)?;
        let mut force = None;
        match *a {
            Action::Connect { joint } => {
                r.joint(joint)?;
                if !self.links.insert(joint) {
                    return Err(JOINT);
                }
                groups = match self.groups(r) {
                    Ok(connected) => connected,
                    Err(error) => {
                        self.links.remove(&joint);
                        return Err(error);
                    }
                };
            }
            Action::Detach { joint } => {
                let was_supported = self.supported(r, &groups);
                if !self.links.remove(&joint) {
                    return Err(JOINT);
                }
                groups = self.groups(r)?;
                if was_supported && !self.supported(r, &groups) {
                    self.recover(r, Recovery::Detached)?;
                }
            }
            Action::Force { part, force: f } => {
                if f == [0; 3]
                    || f.iter().any(|v| v.unsigned_abs() > r.max_force as u32)
                    || f.iter().map(|&v| i64::from(v).pow(2)).sum::<i64>()
                        > i64::from(r.max_force).pow(2)
                {
                    return Err(LIMIT);
                }
                let index = r.index(part)?;
                if r.parts[index].fixed {
                    return Err("ASSEMBLY_FIXED");
                }
                force = Some((index, f));
            }
            _ => {}
        }

        // 先解低处支撑，等高时按部件编号排序，避免规则列表顺序改变接触结果。
        let mut priority = vec![(i32::MAX, u16::MAX); groups.len()];
        let mut dynamic = vec![false; groups.len()];
        for (i, &g) in groups.iter().enumerate() {
            let p = &self.parts[i];
            priority[g] = priority[g].min((p.at[1], p.id));
            dynamic[g] |= !r.parts[i].fixed;
        }
        let mut order: Vec<_> = (0..groups.len()).filter(|&g| dynamic[g]).collect();
        order.sort_unstable_by_key(|&g| priority[g]);
        for g in order {
            self.integrate(r, &groups, g, force)?;
        }
        self.support = self.floor(r);
        match *a {
            Action::Climb { part } => return self.climb(r, part),
            Action::Walk { dx, dz } => self.walk(r, dx, dz)?,
            _ => {}
        }
        self.climbing = None;
        self.vertical_speed = self.vertical_speed.checked_sub(r.gravity).ok_or(LIMIT)?;
        self.move_player(r, 1, self.vertical_speed);
        self.support = self.floor(r);
        if self.support.is_some() {
            self.vertical_speed = 0;
            if matches!(a, Action::Tick) {
                self.stamina = self.stamina.saturating_add(1).min(r.stamina);
            }
        } else if self.actor[1] == 0 {
            self.recover(r, Recovery::Fell)?;
        }
        Ok(())
    }
}

#[cfg(test)]
fn part(id: u16, at: Point, size: Point, fixed: bool) -> Part {
    Part {
        id,
        at,
        size,
        fixed,
        mass: 1,
        friction: 1000,
        climb: vec![],
    }
}

#[cfg(test)]
pub(super) fn sample() -> (Rules, Action) {
    let mut ledge = part(5, [0, 0, 400], [400, 600, 400], true);
    ledge.climb.push(Face::NegZ);
    let rules = Rules {
        world: [2400, 1600, 1000],
        parts: vec![
            part(1, [0, 0, 0], [400, 300, 400], true),
            part(2, [400, 200, 0], [400, 100, 400], false),
            part(3, [800, 200, 0], [400, 100, 400], false),
            part(4, [1200, 0, 0], [400, 300, 400], true),
            ledge,
        ],
        joints: vec![
            Joint {
                id: 1,
                a: 1,
                b: 2,
                anchor_a: [400, 250, 200],
                anchor_b: [0, 50, 200],
            },
            Joint {
                id: 2,
                a: 2,
                b: 3,
                anchor_a: [400, 50, 200],
                anchor_b: [0, 50, 200],
            },
        ],
        initial_links: vec![1],
        spawn: [200, 300, 100],
        actor_size: [100, 200, 100],
        walk_step: 100,
        climb_step: 100,
        stamina: 8,
        climb_cost: 2,
        gravity: 10,
        max_force: 10_000,
    };
    (rules, Action::Connect { joint: 2 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(s: &mut State, r: &Rules, dx: i32, dz: i32, steps: usize) {
        for _ in 0..steps {
            s.apply(r, &Action::Walk { dx, dz }).unwrap();
        }
    }

    fn sled() -> Rules {
        let mut r = sample().0;
        r.spawn = [0, 100, 0];
        r.parts = vec![
            part(1, [0, 0, 0], [2400, 100, 800], true),
            part(2, [400, 100, 100], [100; 3], false),
            part(3, [500, 100, 100], [100; 3], false),
            part(4, [700, 100, 0], [1, 500, 800], true),
        ];
        r.parts[1].mass = 2;
        r.parts[2].mass = 3;
        r.parts[1].friction = 500;
        r.parts[2].friction = 500;
        r.joints = vec![Joint {
            id: 1,
            a: 2,
            b: 3,
            anchor_a: [100, 50, 50],
            anchor_b: [0, 50, 50],
        }];
        r
    }

    #[test]
    fn bridge_crossing_and_detached_support_recovery() {
        let (r, join) = sample();
        let mut s = State::start(&r).unwrap();
        s.apply(&r, &join).unwrap();
        walk(&mut s, &r, 100, 0, 7);
        assert_eq!(s.support, Some(3));
        let mut crossing = s.clone();
        walk(&mut crossing, &r, 100, 0, 3);
        assert_eq!(crossing.support, Some(4));
        s.apply(&r, &Action::Detach { joint: 2 }).unwrap();
        assert_eq!(s.actor, r.spawn);
        assert_eq!(s.recovery, Some(Recovery::Detached));
        assert_eq!(s.parts[2].at[1], 190);
        assert_eq!(s.parts.len(), r.parts.len());
        assert_eq!(s.links, BTreeSet::from([1]));
        assert_eq!(s.apply(&r, &join), Err(CONTACT));
    }

    #[test]
    fn secondary_support_prevents_spurious_recovery() {
        let (mut r, join) = sample();
        r.parts.push(part(6, [800, 0, 0], [400, 200, 100], true));
        let mut s = State::start(&r).unwrap();
        s.apply(&r, &join).unwrap();
        walk(&mut s, &r, 100, 0, 7);
        s.apply(&r, &Action::Detach { joint: 2 }).unwrap();
        assert_eq!(s.actor, [900, 300, 100]);
        assert_eq!(s.recovery, None);
        assert_eq!(s.support, Some(3));
    }

    #[test]
    fn climbing_requires_the_right_face_and_pays_per_step() {
        let (mut r, _) = sample();
        let climb = Action::Climb { part: 5 };
        let mut s = State::start(&r).unwrap();
        assert!(s.clone().apply(&r, &climb).is_err());
        walk(&mut s, &r, 0, 100, 2);
        for _ in 0..3 {
            s.apply(&r, &climb).unwrap();
        }
        walk(&mut s, &r, 0, 100, 1);
        assert_eq!(s.actor, [200, 600, 400]);
        assert_eq!(s.support, Some(5));
        assert_eq!(s.stamina, 2);
        r.parts[4].climb = vec![Face::PosZ];
        let mut wrong = State::start(&r).unwrap();
        walk(&mut wrong, &r, 0, 100, 2);
        assert_eq!(wrong.apply(&r, &climb), Err("ASSEMBLY_CLIMB_FACE"));
    }

    #[test]
    fn exhaustion_resets_position_without_refunding_stamina() {
        let (mut r, _) = sample();
        r.stamina = 4;
        let mut s = State::start(&r).unwrap();
        walk(&mut s, &r, 0, 100, 2);
        s.apply(&r, &Action::Climb { part: 5 }).unwrap();
        assert_eq!(s.actor[1], 400);
        s.apply(&r, &Action::Climb { part: 5 }).unwrap();
        assert_eq!(s.recovery, Some(Recovery::Exhausted));
        assert_eq!(s.stamina, 0);
        assert_eq!(s.actor, r.spawn);
        assert_eq!(s.support, Some(1));
        assert_eq!(s.climbing, None);
        s.apply(&r, &Action::Tick).unwrap();
        assert_eq!(s.stamina, 1);
    }

    #[test]
    fn mass_friction_and_swept_wall_stop_the_whole_assembly() {
        let r = sled();
        let mut s = State::start(&r).unwrap();
        s.apply(
            &r,
            &Action::Force {
                part: 3,
                force: [100, 0, 0],
            },
        )
        .unwrap();
        assert_eq!(s.parts[1].at[0], 415);
        assert_eq!(s.parts[2].at[0], 515);
        s.apply(&r, &Action::Tick).unwrap();
        assert_eq!(s.parts[1].at[0], 425);
        s.apply(
            &r,
            &Action::Force {
                part: 2,
                force: [5000, 0, 0],
            },
        )
        .unwrap();
        assert_eq!(s.parts[1].at[0], 500);
        assert_eq!(s.parts[2].at[0], 600);
        assert_eq!(s.parts[1].velocity[0], 0);
        assert_eq!(s.parts[2].velocity[0], 0);
    }

    #[test]
    fn rider_follows_then_lands_with_vertical_and_depth_motion() {
        let mut r = sled();
        r.parts.push(part(6, [300, 100, 100], [100; 3], true));
        r.spawn = [300, 200, 100];
        let mut s = State::start(&r).unwrap();
        walk(&mut s, &r, 100, 0, 1);
        assert_eq!(s.support, Some(2));
        s.apply(
            &r,
            &Action::Force {
                part: 3,
                force: [0, 100, 75],
            },
        )
        .unwrap();
        assert_eq!(s.actor, [400, 210, 110]);
        assert_eq!(s.parts[2].at, [500, 110, 110]);
        for _ in 0..2 {
            s.apply(&r, &Action::Tick).unwrap();
        }
        assert_eq!(s.parts[2].at, [500, 100, 130]);
        assert_eq!(s.parts[2].velocity[1], 0);
        assert_eq!(s.actor, [400, 200, 130]);
        assert_eq!(s.support, Some(2));
    }

    #[test]
    fn rejects_duplicate_parts_self_links_cycles_and_obstructed_anchors() {
        let mut r = sled();
        r.parts[1].id = 1;
        assert!(State::start(&r).is_err());
        let mut r = sled();
        r.joints[0].a = 3;
        assert!(State::start(&r).is_err());
        let mut r = sled();
        r.joints.push(Joint {
            id: 2,
            a: 3,
            b: 2,
            anchor_a: [0, 25, 50],
            anchor_b: [100, 25, 50],
        });
        let mut s = State::start(&r).unwrap();
        assert_eq!(
            s.apply(&r, &Action::Connect { joint: 2 }),
            Err("ASSEMBLY_CYCLE")
        );
        assert_eq!(s.links, BTreeSet::from([1]));
        let mut r = sled();
        r.initial_links.clear();
        r.parts[2].at[0] = 800;
        let mut s = State::start(&r).unwrap();
        assert_eq!(s.apply(&r, &Action::Connect { joint: 1 }), Err(CONTACT));
    }

    #[test]
    fn thin_side_plane_allows_horizontal_motion_and_rejects_another_layer() {
        let mut r = sled();
        r.actor_size[2] = 1;
        r.spawn[2] = 999;
        r.parts[0].size[2] = 1000;
        let mut s = State::start(&r).unwrap();
        walk(&mut s, &r, 100, 0, 1);
        assert_eq!(s.actor, [100, 100, 999]);
        assert_eq!(s.apply(&r, &Action::Walk { dx: 0, dz: 1 }), Err(LIMIT));
    }

    #[test]
    fn bounds_precede_arithmetic_and_input_cannot_override_limits() {
        let mut r = sled();
        r.parts[1].at[0] = i32::MAX;
        assert!(State::start(&r).is_err());
        let mut r = sled();
        r.joints[0].anchor_b[1] = i32::MIN;
        assert!(State::start(&r).is_err());
        let r = sled();
        let mut s = State::start(&r).unwrap();
        assert_eq!(
            s.apply(
                &r,
                &Action::Walk {
                    dx: i32::MIN,
                    dz: i32::MAX
                }
            ),
            Err(LIMIT)
        );
        assert_eq!(
            s.apply(
                &r,
                &Action::Force {
                    part: 2,
                    force: [i32::MIN; 3]
                }
            ),
            Err(LIMIT)
        );
        assert_eq!(
            s.apply(
                &r,
                &Action::Force {
                    part: 1,
                    force: [1, 0, 0]
                }
            ),
            Err("ASSEMBLY_FIXED")
        );
    }
}
