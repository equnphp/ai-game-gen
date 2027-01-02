//! 小队进阶只接受离散意图。身价、命中、技能点与装备均由当前战局重算，不从客户端载入。
use super::{Action, Frame, Request, Result, Rules, Session, arena, story};
use serde::{Deserialize, Serialize};

const DENIED: &str = "CAREER_UNAVAILABLE";
pub(crate) const PRICE: [u16; 4] = [20, 45, 20, 45];
pub(crate) const REST: u16 = 300;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Learn(u8),
    Specialize(u8),
    Buy(u8),
    Sell(u8),
    Equip(u8),
    Remove(u8),
    Cast,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Order {
    pub scene: u16,
    pub command: Command,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(crate) struct Roster {
    scene: u16,
    members: [u16; 3],
    // 每幕最多 16 名角色，重试或复活不可重复领取同一守卫的经验。
    claimed: [u16; 32],
    pub xp: u16,
    pub marks: u16,
    pub learned: u8,
    pub class: Option<u8>,
    pub owned: u8,
    pub equipped: [Option<u8>; 2],
    pub cooldown: u16,
    pub active: u16,
}

fn team(state: &arena::State) -> Option<[u16; 3]> {
    state
        .party
        .as_ref()
        .map(|p| [p.leader, p.vanguard, p.medic])
}
impl Roster {
    fn new(scene: u16, members: [u16; 3]) -> Self {
        Self {
            scene,
            members,
            claimed: [0; 32],
            xp: 0,
            marks: 45,
            learned: 0,
            class: None,
            owned: 0,
            equipped: [None; 2],
            cooldown: 0,
            active: 0,
        }
    }
    pub(crate) fn points(&self) -> u16 {
        (2 + self.xp / 50)
            .min(6)
            .saturating_sub(self.learned.count_ones() as u16)
    }
    pub(crate) fn knows(&self, node: u8) -> bool {
        node < 6 && self.learned & (1 << node) != 0
    }
    pub(crate) fn owns(&self, id: u8) -> bool {
        id < 4 && self.owned & (1 << id) != 0
    }
    pub(crate) fn wearing(&self, id: u8) -> bool {
        self.equipped.contains(&Some(id))
    }
    // 两系各三阶。基础训练常驻，转职后才启用对应主动技和精通。
    pub(crate) fn allows(&self, c: Command) -> bool {
        use Command::*;
        match c {
            Learn(n) => {
                n < 6
                    && !self.knows(n)
                    && self.points() > 0
                    && (n % 3 == 0 || self.knows(n - 1))
                    && (n % 3 != 2 || self.xp >= 50)
            }
            Specialize(k) => {
                k < 2 && self.knows(k * 3 + 1) && self.class != Some(k) && self.active == 0
            }
            Buy(n) => n < 4 && !self.owns(n) && self.marks >= PRICE[n as usize],
            Sell(n) => self.owns(n) && !self.wearing(n),
            Equip(n) => self.owns(n) && !self.wearing(n) && self.active == 0,
            Remove(n) => self.wearing(n) && self.active == 0,
            Cast => self.class.is_some() && self.cooldown == 0,
        }
    }
    fn execute(&mut self, c: Command) -> Result<()> {
        use Command::*;
        if !self.allows(c) {
            return Err(DENIED);
        }
        match c {
            Learn(n) => self.learned |= 1 << n,
            Specialize(k) => self.class = Some(k),
            Buy(n) => {
                self.marks -= PRICE[n as usize];
                self.owned |= 1 << n;
            }
            Sell(n) => {
                self.marks += PRICE[n as usize] / 2;
                self.owned &= !(1 << n);
            }
            Equip(n) => self.equipped[n as usize / 2] = Some(n),
            Remove(n) => self.equipped[n as usize / 2] = None,
            Cast => {
                self.cooldown = if self.wearing(3) { REST - 60 } else { REST };
                self.active = 90;
            }
        }
        Ok(())
    }
    pub(super) fn reward(&mut self, flag: u16) {
        let record = &mut self.claimed[self.scene as usize];
        if *record & flag == 0 {
            *record |= flag;
            self.xp += 50;
            self.marks += 15;
        }
    }
    pub(crate) fn power(&self, id: u16) -> u32 {
        let leader = id == self.members[0];
        let training = if self.knows(0) { 3 } else { 0 };
        let weapon = if self.wearing(1) {
            9
        } else if self.wearing(0) {
            5
        } else {
            0
        };
        let rally = if self.active > 0 && self.class == Some(0) {
            if self.knows(2) { 16 } else { 10 }
        } else {
            0
        };
        training + rally + if leader { weapon } else { 0 }
    }
    pub(super) fn absorb(&self, id: u16, amount: u32) -> u32 {
        if !self.members.contains(&id) || amount == 0 {
            return amount;
        }
        let armor = if self.wearing(2) {
            12
        } else if self.wearing(3) {
            8
        } else {
            0
        };
        let ward = if self.active > 0 && self.class == Some(1) {
            if self.knows(5) { 50 } else { 35 }
        } else {
            0
        };
        let train = if self.knows(3) { 6 } else { 0 };
        amount - amount * (armor + ward + train) / 100
    }
    pub(super) fn advance(&mut self) {
        self.cooldown = self.cooldown.saturating_sub(1);
        self.active = self.active.saturating_sub(1);
    }
}

fn target(frame: &Frame) -> Option<(u16, &arena::State)> {
    let (scene, level) = match frame {
        Frame::Story(s) if !s.complete && !s.guide_open && s.available.is_empty() => {
            (s.scene, s.current.as_ref())
        }
        Frame::Arena(_) => (0, frame),
        _ => return None,
    };
    let Frame::Arena(a) = level else { return None };
    let leader = team(a)?[0];
    (!a.complete && a.bodies.get(&leader)?.hp != 0 && scene < 32).then_some((scene, a))
}
// 预览、下单和读档均合并同一份首杀记录。换幕/重试用并集，不对同一槽位重复结算。
fn balance(f: &Frame, scene: u16, a: &arena::State) -> Option<Roster> {
    if let Some(value) = &a.career {
        return Some(value.clone());
    }
    let mut value = Roster::new(scene, team(a)?);
    if let Frame::Story(s) = f {
        value.claimed = s.unclaimed;
    }
    value.claimed[scene as usize] |= a.unclaimed;
    let count = value
        .claimed
        .iter()
        .map(|n| n.count_ones() as u16)
        .sum::<u16>();
    value.xp = count * 50;
    value.marks += count * 15;
    Some(value)
}

pub(super) fn apply(r: &Rules, f: &mut Frame, order: Order) -> Result<()> {
    let (scene, a) = target(f).ok_or(DENIED)?;
    if scene != order.scene
        || !matches!(
            (r, &*f),
            (Rules::Story(_), Frame::Story(_)) | (Rules::Arena(_), Frame::Arena(_))
        )
    {
        return Err(DENIED);
    }
    let mut roster = balance(f, scene, a).ok_or(DENIED)?;
    roster.execute(order.command)?;
    let level = match f {
        Frame::Story(s) => s.current.as_mut(),
        x => x,
    };
    let Frame::Arena(a) = level else {
        return Err(DENIED);
    };
    a.career = Some(roster);
    Ok(())
}
impl story::State {
    pub(super) fn pack_roster(&mut self) {
        if let Frame::Arena(a) = self.current.as_mut() {
            let Some(mut roster) = a.career.take() else {
                self.unclaimed[self.scene as usize] |= a.unclaimed;
                return;
            };
            // 换场不能续用团队增益，也不能洗掉冷却和首杀记录。
            roster.active = 0;
            self.reserve = Some(roster);
        }
    }
    pub(super) fn restore_roster(&mut self) {
        if self.reserve.is_some()
            && let Frame::Arena(a) = self.current.as_mut()
            && let Some(members) = team(a)
            && let Some(mut roster) = self.reserve.take()
        {
            roster.scene = self.scene;
            roster.members = members;
            a.career = Some(roster);
        }
    }
}
impl Session {
    pub(crate) fn roster(&self) -> Option<Roster> {
        let (scene, a) = target(self.frame())?;
        balance(self.frame(), scene, a)
    }
    pub(crate) fn manage(&mut self, command: Command) -> Result<()> {
        let (scene, _) = target(self.frame()).ok_or(DENIED)?;
        self.advance(&Request {
            expected: self.cursor(),
            action: Action::Career(Order { scene, command }),
        })?;
        Ok(())
    }
}
