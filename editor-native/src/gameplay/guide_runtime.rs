//! 向导是起点平台的非战斗角色。位置只从固定地形导出，渲染和交互共用同一锚点。
use super::{
    Frame, Rules, Session,
    guide::{Command, Guide},
    platform, story,
};

pub(super) fn anchor(p: &platform::Rules) -> Option<[i32; 3]> {
    let first = p.blocks.first()?;
    let [x, y, z] = p.spawn;
    let x = x.checked_add(900)?;
    (first.kind == platform::Kind::Solid
        && first.travel == [0; 3]
        && first.max[1] == y
        && (first.min[0]..first.max[0]).contains(&x)
        && (first.min[2]..first.max[2]).contains(&z))
    .then_some([x, y, z])
}

impl story::State {
    pub(super) fn local_guide<'a>(
        &self,
        r: &'a story::Rules,
    ) -> Option<(&'a Guide, [i32; 3], bool)> {
        if self.complete {
            return None;
        }
        let active = self.actor_home();
        let primary = r
            .guides
            .as_deref()?
            .iter()
            .find(|g| g.home() == active % super::guide::REGION_COUNT)?;
        let guide = primary.members().find(|g| g.chapter == active + 1)?;
        let (Rules::Platform(p), Frame::Platform(body)) =
            (&r.scenes[self.scene as usize].rules, self.current.as_ref())
        else {
            return None;
        };
        let mut pos = anchor(p)?;
        if let Some(life) = &guide.life {
            let block = p.blocks.first()?;
            pos[0] = pos[0]
                .saturating_add(
                    super::resident::sample(life, self.resident_tick(body.tick).into()).offset,
                )
                .clamp(block.min[0], block.max[0] - 1);
        }
        let dx = i64::from(body.foot[0]) - i64::from(pos[0]);
        let dz = i64::from(body.foot[2]) - i64::from(pos[2]);
        // 邻台、空中或已开放出口都没有对话优先权。限深视角必须同时满足纵深距离。
        let near = body.support == Some(0)
            && self.available.is_empty()
            && body.foot[1] == pos[1]
            && dx * dx + dz * dz <= 1100 * 1100;
        Some((guide, pos, near))
    }

    pub(super) fn converse(&mut self, r: &story::Rules, command: Command) -> Option<()> {
        let (guide, _, true) = self.local_guide(r)? else {
            return None;
        };
        match command {
            Command::Open if !self.guide_open => {
                self.guide_open = true;
                self.guide_topic = None;
            }
            Command::Ask(id) if self.guide_open && usize::from(id) < guide.topics.len() => {
                self.guide_topic = Some(id);
                let home = guide.chapter - 1;
                let read = self.guide_read.entry(home).or_default();
                if guide.life.is_some() && *read & (1 << id) == 0 {
                    self.social
                        .get_or_insert_with(Default::default)
                        .heard(r, home, self.scene);
                }
                *read |= 1 << id;
                // 话题访问和限时传话在同一候选帧结算；交谈正文不触发此路径。
                self.deliver_topic(r, home, id);
            }
            Command::Accept | Command::Decline if self.guide_open => {
                self.choose(r, guide, matches!(command, Command::Accept))?;
            }
            Command::Leave if self.guide_open => {
                self.guide_open = false;
                self.guide_topic = None;
            }
            _ => return None,
        }
        Some(())
    }
}

impl Session {
    pub(crate) fn local_guide(&self) -> Option<(&Guide, [i32; 3], bool)> {
        let (Rules::Story(r), Frame::Story(s)) = (&self.game.rules, self.frame()) else {
            return None;
        };
        s.local_guide(r)
    }

    pub(crate) fn talking(&self) -> bool {
        matches!(self.frame(), Frame::Story(s) if s.guide_open)
    }

    pub(crate) fn talk_slot(&self) -> Option<usize> {
        let (_, _, true) = self.local_guide()? else {
            return None;
        };
        if self.talking() {
            return None;
        }
        Some(
            if matches!(self.active().1, Frame::Platform(f) if f.battle.is_some()) {
                3
            } else {
                2
            },
        )
    }

    // 使用按下沿，拒绝把跳跃、攻击或持续按住当成下一句回应。
    pub(super) fn guide_input(&self, index: usize) -> Option<story::Action> {
        let Frame::Story(s) = self.frame() else {
            return None;
        };
        let command = if s.guide_open {
            let count = self.local_guide()?.0.topics.len();
            match index.cmp(&count) {
                std::cmp::Ordering::Less => Command::Ask(index as u8),
                std::cmp::Ordering::Equal => Command::Leave,
                _ if index == count + 1 => Command::Accept,
                _ if index == count + 2 => Command::Decline,
                _ => return None,
            }
        } else if self.talk_slot() == Some(index) {
            Command::Open
        } else {
            return None;
        };
        Some(story::Action::Guide {
            scene: s.scene,
            command,
        })
    }
}
