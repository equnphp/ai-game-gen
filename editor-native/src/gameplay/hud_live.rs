//! HUD 从会话已提交的同一帧提取展示数据。位置和数值不能反向写入模拟器。
use super::{Frame, Rules, Session, arena::Role, blueprint::Spec, hud::copy::tr};
use std::fmt::Write;
type Point = [f32; 2];
#[derive(Default)]
pub(crate) struct Chart {
    pub lines: Vec<(Point, Point)>,
    pub dots: Vec<(Point, bool)>,
}
impl Chart {
    fn line(&mut self, a: Point, b: Point) {
        self.lines.push((a, b))
    }
    fn dot(&mut self, p: Point, mine: bool) {
        self.dots.push((p, mine))
    }
    fn board(&mut self, board: &super::tactics::State, width: u8) {
        let w = u16::from(width);
        let at = |cell: u16| [(cell % w) as f32, (cell / w) as f32];
        for pair in board.last_path.windows(2) {
            self.line(at(pair[0]), at(pair[1]))
        }
        for unit in &board.roster {
            if unit.hp > 0 {
                self.dot(at(unit.cell), unit.id == board.active)
            }
        }
    }
}
fn ground(p: [i32; 3]) -> Point {
    [p[0] as f32, p[2] as f32]
}
impl Session {
    pub(crate) fn chart(&self) -> Chart {
        let mut c = Chart::default();
        match self.active() {
            (Rules::Platform(r), Frame::Platform(s)) => {
                for (j, b) in r.blocks.iter().enumerate() {
                    if s.stomped.contains(&j) {
                        continue;
                    }
                    let [x, y, _] = b.origin(s.tick);
                    let top = -(y as f32 + b.max[1] as f32 - b.min[1] as f32);
                    c.line(
                        [x as f32, top],
                        [x as f32 + b.max[0] as f32 - b.min[0] as f32, top],
                    );
                }
                c.dot([s.foot[0] as f32, -(s.foot[1] as f32)], true)
            }
            (Rules::Arena(r), Frame::Arena(s)) => {
                for (j, _) in r.open.iter().enumerate().filter(|(_, v)| !**v) {
                    let x = (j % r.width as usize) as f32 * 1000.;
                    let y = (j / r.width as usize) as f32 * 1000. + 500.;
                    c.line([x, y], [x + 1000., y])
                }
                // 对战不经小地图泄漏敌方位置。只标本队和当前公开检查点。
                for a in &r.actors {
                    if !matches!(a.role, Role::Guard)
                        && let Some(body) = s.bodies.get(&a.id).filter(|b| b.hp > 0)
                    {
                        c.dot(body.position.map(|n| n as f32), true);
                    }
                }
                if let Some(goal) = r.checkpoints.get(s.stage) {
                    for pad in &goal.pads {
                        c.dot(pad.map(|n| n as f32), false)
                    }
                }
            }
            (Rules::Road(r), Frame::Road(s)) => {
                let node = |id: u16| ground(r.nodes[id as usize].position);
                for (j, e) in r.edges.iter().enumerate() {
                    if !s.closed.contains(&(j as u16))
                        && !s.unloaded.contains(&e.from)
                        && !s.unloaded.contains(&e.to)
                    {
                        c.line(node(e.from), node(e.to))
                    }
                }
                if let Some(id) = s
                    .destination
                    .or_else(|| r.checkpoints.get(s.next_gate).copied())
                {
                    c.dot(node(id), false)
                }
                for [x, _, z] in s.rival_positions(r) {
                    c.dot([x as f32, z as f32], false)
                }
                let [x, _, z] = s.position(r);
                c.dot([x as f32, z as f32], true)
            }
            (Rules::Assembly(r), Frame::Assembly(s)) => {
                c.line([0., 0.], [r.world[0] as f32, 0.]);
                for part in &s.parts {
                    c.dot(ground(part.at), false)
                }
                c.dot(ground(s.actor), true);
            }
            (Rules::Tactics(r), Frame::Tactics(s)) => c.board(s, r.width),
            (Rules::Campaign(r), Frame::Campaign(s)) => {
                if let Some(e) = &s.encounter {
                    c.board(&e.board, r.battles[e.index as usize].board.width);
                } else {
                    // 无几何地图的生活模拟用已访问的路线节点，不构造虚假世界坐标。
                    for (n, step) in r.visits.iter().enumerate() {
                        if s.visits.contains(&(n as u16)) || s.location == Some(step.location) {
                            c.dot([n as f32, 0.], s.location == Some(step.location))
                        }
                    }
                }
            }
            (Rules::Duel(r), Frame::Duel(s)) => {
                c.line([0., 0.], [r.width as f32, 0.]);
                for (j, f) in s.fighters.iter().enumerate() {
                    c.dot([f.x as f32, -(f.y as f32)], j == 0)
                }
            }
            (Rules::Sports(r), Frame::Sports(s)) => {
                let w = r.length as f32;
                let h = r.width as f32;
                for (a, b) in [
                    ([0., 0.], [w, 0.]),
                    ([w, 0.], [w, h]),
                    ([w, h], [0., h]),
                    ([0., h], [0., 0.]),
                ] {
                    c.line(a, b)
                }
                for player in &r.players {
                    if let Some(p) = s.positions.get(&player.id) {
                        c.dot(p.map(|n| n as f32), player.team == 0)
                    }
                }
            }
            _ => {}
        }
        c
    }

    pub(crate) fn hud_clock(&self) -> Option<String> {
        let (ticks, left) = match self.active() {
            (Rules::Sports(_), Frame::Sports(s)) => (s.left, true),
            (Rules::Duel(r), Frame::Duel(s)) => (r.round_ticks.saturating_sub(s.tick), true),
            (_, Frame::Arena(s)) => (s.tick, false),
            (_, Frame::Platform(s)) => (s.tick, false),
            (_, Frame::Campaign(s)) => {
                return Some(format!("{:02}:{:02}", (s.minute / 60) % 24, s.minute % 60));
            }
            _ => return None,
        };
        let seconds = if left { ticks.div_ceil(60) } else { ticks / 60 };
        Some(format!("{:02}:{:02}", seconds / 60, seconds % 60))
    }
    pub(crate) fn hud_score(&self, i: usize) -> String {
        let pair = |[a, b]: [u32; 2]| format!("{a}   :   {b}");
        match self.active().1 {
            Frame::Sports(s) => pair(s.score),
            Frame::Duel(s) => pair(s.score),
            Frame::Arena(s) if !s.scores.is_empty() => s
                .scores
                .values()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" : "),
            Frame::Road(s) => match s.standings() {
                Some((rank, total)) => format!("{} {rank}/{total}   {} {}", tr(i, "rank"), tr(i, "laps"), s.laps),
                None => format!("{}   {}", tr(i, "laps"), s.laps),
            },
            _ => self.readout_in(i),
        }
    }
    pub(crate) fn hud_quest(&self, spec: &Spec, i: usize) -> Option<String> {
        if let Frame::Story(story) = self.frame()
            && let (Some(chain), Some(state)) = (&spec.parameters.quest_chain, &story.chain)
        {
            let (chapter, goal, target) = chain
                .get(state.done())
                .map_or((0, "", 0), |s| (s.chapter, s.goal.label(), s.count));
            return Some(super::chain_copy::progress(
                i,
                state.done(),
                chain.len(),
                chapter,
                goal,
                state.count(),
                target,
                state.xp(),
            ));
        }
        if let Frame::Story(story) = self.frame()
            && let (Some(plan), Some(state)) = (spec.parameters.quest(), story.quest.as_ref())
        {
            return Some(super::quest_copy::progress(
                i,
                state.kills(),
                plan.kills,
                state.letters(),
                plan.letters,
                plan.xp,
                state.reward() > 0,
            ));
        }
        None
    }
    pub(crate) fn roster_rows(&self, i: usize) -> Vec<String> {
        let mut rows = vec![];
        let mut member = |team: u8, id: u16, hp: Option<u16>| {
            let mut row = format!("{} {}  ·  #{id}", tr(i, "widgetTeam"), team);
            if let Some(v) = hp {
                let _ = write!(row, "   HP {v}");
            }
            rows.push(row);
        };
        match self.active() {
            (Rules::Arena(r), Frame::Arena(s)) => {
                for a in r.actors.iter().filter(|a| !matches!(a.role, Role::Guard)) {
                    member(a.team, a.id, s.bodies.get(&a.id).map(|b| b.hp))
                }
            }
            (Rules::Sports(r), _) => {
                for a in &r.players {
                    member(a.team, a.id, None)
                }
            }
            (_, Frame::Duel(s)) => {
                for (j, f) in s.fighters.iter().enumerate() {
                    member(j as u8, j as u16 + 1, Some(f.hp))
                }
            }
            (_, frame) => {
                let board = match frame {
                    Frame::Campaign(s) => s.encounter.as_ref().map(|e| &e.board),
                    Frame::Tactics(s) => Some(s),
                    _ => None,
                };
                if let Some(b) = board {
                    for u in &b.roster {
                        member(u.team, u.id, Some(u.hp))
                    }
                }
            }
        }
        rows
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;
    #[test]
    fn all_genres_project_only_committed_state() {
        for genre in 1..=19 {
            let spec = Spec {
                title: "关卡".into(),
                genre,
                view: super::super::View::Spatial,
                difficulty: 1,
                length: 2,
                seed: 7,
                parameters: Default::default(),
                chapters: vec![],
            };
            let s = spec
                .game(Uuid::new_v4(), Uuid::new_v4())
                .unwrap()
                .start(Uuid::new_v4())
                .unwrap();
            let before = s.save().unwrap();
            let map = s.chart();
            assert!(
                map.dots
                    .iter()
                    .all(|(a, _)| a.iter().all(|v| v.is_finite()))
            );
            if matches!(genre,2..=7|9..=15|18|19) {
                assert!(!map.dots.is_empty(), "{genre}")
            }
            if matches!(genre, 6 | 7 | 9..=14 | 18) {
                assert!(!s.roster_rows(1).is_empty())
            }
            if matches!(genre, 5..=7 | 13 | 14 | 18) {
                assert!(s.hud_clock().is_some())
            }
            assert!(!s.hud_score(1).is_empty());
            assert_eq!(s.save().unwrap(), before);
        }
    }
}
