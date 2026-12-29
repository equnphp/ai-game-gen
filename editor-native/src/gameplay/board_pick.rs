//! 触屏选格只读已提交战场。确认时提交原请求，不用新游标重建旧选择。
use super::{Action, Frame, MISMATCH, Request, Rules, Session, campaign, tactics};

#[derive(Debug, Clone)]
pub(crate) struct Selection {
    pub cell: u16,
    pub cost: u16,
    /// 移动含起点和落点。攻击没有移动路线，目标身份由 target 单独提供。
    pub path: Vec<u16>,
    pub target: Option<u16>,
    pub request: Request,
}

impl Session {
    pub(crate) fn select_cell(&self, cell: u16) -> Result<Selection, &'static str> {
        // 预演和正式提交使用同一幕、同一游标，切关后不能把旧棋盘的选格应用到新棋盘。
        if matches!(self.frame(), Frame::Story(s) if s.complete || !s.available.is_empty()) {
            return Err(MISMATCH);
        }
        let (player, encounter) = match self.active() {
            (Rules::Tactics(_), Frame::Tactics(_)) => (0, false),
            (Rules::Campaign(r), Frame::Campaign(s)) => {
                let e = s.encounter.as_ref().ok_or(MISMATCH)?;
                let battle = r.battles.get(usize::from(e.index)).ok_or(MISMATCH)?;
                (battle.player_team, true)
            }
            _ => return Err(MISMATCH),
        };
        let (_, board) = self.board()?;
        let unit = board.active;
        let actor = board
            .roster
            .iter()
            .find(|u| u.id == unit && u.team == player && u.hp != 0)
            .filter(|_| board.winner.is_none())
            .ok_or("BATTLE_TURN")?;

        // 只能选实际出战且仍存活的单位。阵亡单位的旧格可以重新占用。
        let occupied = board.roster.iter().find(|u| u.cell == cell && u.hp != 0);
        let (turn, cost, path, target) = if let Some(other) = occupied {
            if other.team == player {
                return Err("BATTLE_BLOCKED");
            }
            (
                tactics::Action::Strike {
                    unit,
                    target: other.id,
                },
                actor.strike_cost,
                Vec::new(),
                Some(other.id),
            )
        } else {
            let route = self.route(unit, cell)?;
            (
                tactics::Action::Move {
                    unit,
                    to: cell,
                    expected_cost: route.cost,
                },
                route.cost,
                route.path,
                None,
            )
        };
        let action = if encounter {
            Action::Campaign(campaign::Action::Turn(turn))
        } else {
            Action::Tactics(turn)
        };
        let request = Request {
            expected: self.cursor(),
            action: self.scene_action(action),
        };
        // 完整预演会核射程、视线、占位、行动点以及遭遇结算，候选帧到此即丢弃。
        self.preview(&request)?;
        Ok(Selection {
            cell,
            cost,
            path,
            target,
            request,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{View, blueprint::Spec};
    use super::*;
    use campaign::Action as Job;
    use tactics::Action as Turn;
    use uuid::Uuid;

    fn start(genre: u8) -> Session {
        Spec {
            title: "选格".into(),
            genre,
            view: View::Isometric,
            seed: 0,
            difficulty: 1,
            length: 2,
            parameters: Default::default(),
            chapters: vec![],
        }
        .game(Uuid::from_u128(1), Uuid::from_u128(2))
        .unwrap()
        .start(Uuid::from_u128(3))
        .unwrap()
    }

    fn commit(s: &mut Session, action: Action) {
        s.advance(&Request {
            expected: s.cursor(),
            action,
        })
        .unwrap();
    }

    #[test]
    fn selecting_previews_the_real_route_without_changing_state_or_save() {
        let mut s = start(12);
        let (r, b) = s.board().unwrap();
        let actor = &b.roster[0];
        let to = actor.cell + 2;
        let ally = b
            .roster
            .iter()
            .find(|u| u.team == 0 && u.id != actor.id)
            .unwrap();
        let foe = b.roster.iter().find(|u| u.team == 1).unwrap();
        let wall = r.costs.iter().position(|&v| v == 0).unwrap() as u16;
        let before = s.save().unwrap();
        let frame = super::super::bytes(s.frame()).unwrap();
        for cell in [actor.cell, ally.cell, foe.cell, wall, u16::MAX] {
            assert_eq!(s.select_cell(cell).unwrap_err(), "BATTLE_BLOCKED");
        }
        let route = s.route(actor.id, to).unwrap();
        let pick = s.select_cell(to).unwrap();
        assert_eq!(pick.cell, to);
        assert_eq!(pick.target, None);
        assert_eq!(pick.cost, route.cost);
        assert_eq!(pick.path, route.path);
        assert_eq!(pick.request.expected, s.cursor());
        assert_eq!(s.save().unwrap(), before);
        assert_eq!(super::super::bytes(s.frame()).unwrap(), frame);
        let remaining = b.remaining - pick.cost;
        assert!(!s.advance(&pick.request).unwrap().duplicate);
        assert!(s.advance(&pick.request).unwrap().duplicate);
        let (_, b) = s.board().unwrap();
        assert_eq!(b.remaining, remaining);
        assert_eq!(b.last_path, pick.path);
    }

    #[test]
    fn an_intervening_turn_invalidates_the_pick_and_ai_cannot_be_overridden() {
        let mut s = start(12);
        let origin = s.board().unwrap().1.roster[0].cell;
        let pick = s.select_cell(origin + 1).unwrap();
        commit(&mut s, Action::Tactics(Turn::End { unit: 1 }));
        let before = s.save().unwrap();
        assert!(matches!(s.preview(&pick.request), Err("GAMEPLAY_SEQUENCE")));
        assert_eq!(
            s.advance(&pick.request).unwrap_err(),
            "GAMEPLAY_REPLAY_CONFLICT"
        );
        assert_eq!(s.select_cell(origin + 1).unwrap_err(), "BATTLE_TURN");
        assert_eq!(s.save().unwrap(), before);
    }

    #[test]
    fn encounter_checks_remaining_points_then_strikes_and_releases_the_cell() {
        let mut s = start(8);
        assert_eq!(s.select_cell(0).unwrap_err(), MISMATCH);
        commit(&mut s, Action::Campaign(Job::Visit { index: 0 }));
        commit(
            &mut s,
            Action::Campaign(Job::Deploy {
                index: 0,
                party: vec![1],
            }),
        );
        let enemy = s
            .board()
            .unwrap()
            .1
            .roster
            .iter()
            .find(|u| u.id == 101)
            .unwrap()
            .cell;
        let approach = s.select_cell(enemy - 1).unwrap();
        assert!(matches!(
            &approach.request.action,
            Action::Campaign(Job::Turn(Turn::Move { .. }))
        ));
        s.advance(&approach.request).unwrap();
        assert_eq!(s.select_cell(enemy).unwrap_err(), "BATTLE_BLOCKED");

        // 各方依次让过一轮，隔离 AI 决策，仅用正常回合指令恢复玩家行动点。
        for unit in [1, 101, 102] {
            commit(&mut s, Action::Campaign(Job::Turn(Turn::End { unit })));
        }
        let before = s.save().unwrap();
        let hit = s.select_cell(enemy).unwrap();
        assert_eq!(hit.target, Some(101));
        assert_eq!(hit.cost, s.board().unwrap().1.roster[0].strike_cost);
        assert!(hit.path.is_empty());
        assert!(matches!(
            &hit.request.action,
            Action::Campaign(Job::Turn(Turn::Strike {
                unit: 1,
                target: 101
            }))
        ));
        assert_eq!(s.save().unwrap(), before);
        s.advance(&hit.request).unwrap();
        let empty = s.select_cell(enemy).unwrap();
        assert_eq!(empty.target, None);
        assert_eq!(empty.path, [enemy - 1, enemy]);
    }
}
