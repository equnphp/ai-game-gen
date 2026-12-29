//! 把作者参数编译为已有的日程和战棋规则。种子只在编译时决定内容，读档不再抽取。
//! 视角和标题由宿主持有，切换投影不能改变开放时间、可出战成员或格距。
use super::{Rules, blueprint::Spec, campaign, tactics};
use campaign::{Battle, Stack, Station, Visit};

/// 仅从成功的交付或最后一场胜利进入。普通活动和遭遇阶段最多用到 12。
pub(super) const COMPLETE: u16 = 100;

pub(super) fn build(s: &Spec) -> Result<Rules, &'static str> {
    if !(1..=5).contains(&s.difficulty) || !(2..=6).contains(&s.length) {
        return Err(super::BAD);
    }
    match s.genre {
        1 => Ok(Rules::Campaign(workshop(s))),
        8 | 17 => Ok(Rules::Campaign(expedition(s))),
        12 => Ok(Rules::Tactics(board(s, 0, 0))),
        16 => Ok(Rules::Campaign(calendar(s))),
        _ => Err(super::MISMATCH),
    }
}

fn schedule(minute: u32, capacity: u16) -> campaign::Rules {
    campaign::Rules {
        minute,
        stage: 0,
        capacity,
        items: vec![],
        workers: vec![],
        stations: vec![],
        visits: vec![],
        battles: vec![],
    }
}

fn workshop(s: &Spec) -> campaign::Rules {
    let batches = u16::from(s.length);
    let cost = 1 + u16::from(s.difficulty);
    let mut r = schedule(1430 - u32::from(s.seed % 10), cost * batches);
    r.workers = vec![1, 2, 3];
    r.items.push(Stack {
        item: 1,
        count: r.capacity,
    });
    r.stations.push(Station {
        id: 1,
        location: 1,
        open: 1200,
        close: 480,
        // 首份一定跨过午夜，最长订单连续排队也能在本次营业期内开工。
        duration: 20 + 5 * cost + (s.seed / 10) % 15,
        input: Stack {
            item: 1,
            count: cost,
        },
        output: Stack { item: 2, count: 1 },
    });
    // 满仓原料每完成一批才释放 cost - 1 格。制作中仍按退料量占位，
    // 因此整单奖励只有全部完成才放得下，排队、撤销、单纯等待均不能跳关。
    r.visits.push(Visit {
        from: 0,
        to: COMPLETE,
        location: 2,
        travel: 0,
        start: 0,
        end: 1440,
        cost: 1,
        affinity: 0,
        grant: Some(Stack {
            item: 3,
            count: r.capacity - batches,
        }),
    });
    r
}

fn calendar(s: &Spec) -> campaign::Rules {
    let days = u16::from(s.length);
    let difficulty = u16::from(s.difficulty);
    let mut r = schedule(480, days + 1);
    for day in 0..days {
        let stage = 2 * day;
        r.visits.push(Visit {
            from: stage,
            to: stage + 1,
            location: 1,
            travel: 15,
            start: 480,
            end: 720,
            cost: 525,
            affinity: 0,
            grant: None,
        });
        // 同一傍晚两个地点互斥。正常上课到 17:00，外出及休息合计到翌日 08:00。
        // 若玩家自行等待，仍由执行器按真实到达时间检查关门，错过可等下一天。
        let travel = 15 + s.seed.rotate_left(u32::from(day)) % 26;
        let visit = Visit {
            from: stage + 1,
            to: stage + 2,
            location: 2,
            travel,
            start: 1020,
            end: 1200 - 20 * difficulty,
            cost: 900 - travel,
            affinity: 1,
            grant: Some(Stack { item: 4, count: 1 }),
        };
        r.visits.push(Visit {
            location: 3,
            travel: travel + 30,
            cost: visit.cost - 30,
            affinity: 3,
            grant: None,
            ..visit.clone()
        });
        r.visits.push(visit);
    }
    // 全选近处也保留两名基础成员；难度只提高第三名成员的关系需求。
    let threshold = days + 1 + (difficulty - 1) * (2 * days - 1) / 4;
    r.battles
        .push(encounter(s, 0, days * 2, COMPLETE, threshold));
    r
}

fn expedition(s: &Spec) -> campaign::Rules {
    let count = u16::from(s.length);
    let mut r = schedule(540, 2 * count);
    for chapter in 0..count {
        let stage = chapter * 2;
        let travel = 10 + s.seed.rotate_right(u32::from(chapter)) % 41;
        let route = Visit {
            from: stage,
            to: stage + 1,
            location: stage + 1,
            travel,
            start: 0,
            end: 1440,
            cost: 15,
            affinity: 0,
            grant: None,
        };
        let threshold = if s.genre == 17 {
            // 关系随章保留。每章可选耗时较长的协作路线，或快速抵达并取得补给。
            // 首章协作必定解锁第三人，走捷径则只能从两位常驻角色中选人。
            let gain = u16::from(s.difficulty) + 2;
            r.visits.push(Visit {
                location: stage + 2,
                cost: 60,
                affinity: gain,
                ..route.clone()
            });
            r.visits.push(Visit {
                grant: Some(Stack { item: 4, count: 1 }),
                ..route
            });
            (chapter + 1) * (gain - 1)
        } else {
            r.visits.push(route);
            0
        };
        let win = if chapter + 1 == count {
            COMPLETE
        } else {
            stage + 2
        };
        r.battles
            .push(encounter(s, chapter, stage + 1, win, threshold));
    }
    r
}

fn encounter(s: &Spec, chapter: u16, from: u16, win: u16, threshold: u16) -> Battle {
    Battle {
        from,
        win,
        // 团灭退到当前编队点。不重放路线收益，也不会让已消费的选择堵住重试。
        loss: from,
        player_team: 0,
        board: board(s, chapter, threshold),
        reward: Some(Stack {
            item: 10 + chapter,
            count: 1,
        }),
    }
}

fn board(s: &Spec, chapter: u16, threshold: u16) -> tactics::Rules {
    let seed = s.seed.rotate_left(u32::from(chapter)) ^ (chapter * 239);
    let difficulty = u16::from(s.difficulty);
    let standalone = s.genre == 12;
    let width = if standalone {
        5 + u16::from(s.length)
    } else {
        6 + seed % 2
    };
    let height: u16 = if standalone { 7 } else { 5 };
    let n = usize::from(width * height);
    let mut map = tactics::Rules {
        width: width as u8,
        costs: vec![1; n],
        exits: vec![15; n],
        elevation: vec![0; n],
        units: vec![],
    };
    // 三条横向通路永远相连，出生列不放障碍。纵向换道需选缺口，坡地和浅水另计行动点。
    let center = height / 2;
    let mut lanes = [center, center - 2, center + 2];
    if seed & 0x8000 != 0 {
        lanes.swap(1, 2);
    }
    for y in 0..height {
        let x = 2 + seed.rotate_right(u32::from(y)) % (width - 4);
        let i = usize::from(y * width + x);
        if !lanes.contains(&y) {
            map.costs[i] = 0;
        } else if y != center {
            map.costs[i] = 2 + difficulty / 4;
            map.elevation[i + 1] = 1;
        }
    }

    // 先锋、远程、机动三种配置。阵营交替取得行动权，缺席或阵亡由战棋执行器跳过。
    for (i, row) in lanes.into_iter().enumerate() {
        let (hp, ap, reach, power) = [(24, 6, 1, 8), (17, 6, 3, 5), (19, 8, 2, 6)][i];
        let id = i as u16 + 1;
        let initiative = 9 - 2 * i as u8;
        map.units.push(tactics::Unit {
            id,
            team: 0,
            cell: row * width,
            initiative,
            hp,
            ap,
            strike_cost: 3,
            reach,
            power,
            affinity: if id == 3 { threshold } else { 0 },
        });
        if id == 3 && !standalone && (s.genre == 16 || difficulty < 4) {
            continue;
        }
        map.units.push(tactics::Unit {
            id: 100 + id,
            team: 1,
            cell: row * width + width - 1,
            initiative: initiative - 1,
            hp: 6 + 2 * difficulty + chapter,
            ap: 4 + difficulty / 3,
            strike_cost: 3,
            reach: if id == 2 { 2 } else { 1 },
            power: 2 + difficulty / 2,
            affinity: 0,
        });
    }
    map
}

#[cfg(test)]
mod tests {
    use super::super::{Action, Frame, Game, Request, Session, View};
    use super::*;
    use campaign::Action as Job;
    use tactics::Action as Turn;
    use uuid::Uuid;

    fn spec(genre: u8, seed: u16, difficulty: u8, length: u8) -> Spec {
        Spec {
            title: "规则测试".into(),
            parameters: Default::default(),
            chapters: vec![],
            genre,
            view: View::Top,
            seed,
            difficulty,
            length,
        }
    }

    fn game(s: &Spec) -> Game {
        Game {
            project: Uuid::from_u128(1),
            snapshot: Uuid::from_u128(2),
            view: s.view,
            rules: build(s).unwrap(),
        }
    }

    fn start(s: &Spec) -> Session {
        game(s).start(Uuid::from_u128(3)).unwrap()
    }

    fn state(session: &Session) -> &campaign::State {
        let Frame::Campaign(c) = session.frame() else {
            panic!("预期日程帧")
        };
        c
    }

    fn send(session: &mut Session, action: Action) -> Result<(), &'static str> {
        let request = Request {
            expected: session.cursor(),
            action,
        };
        session.advance(&request).map(|_| ())
    }

    fn job(session: &mut Session, action: Job) -> Result<(), &'static str> {
        send(session, Action::Campaign(action))
    }

    #[test]
    fn every_tier_starts_and_only_supported_specs_compile() {
        for genre in [1, 8, 12, 16, 17] {
            for difficulty in 1..=5 {
                for length in 2..=6 {
                    for seed in [0, u16::MAX] {
                        let s = spec(genre, seed, difficulty, length);
                        assert_eq!(start(&s).cursor().sequence, 0);
                    }
                }
            }
        }
        for invalid in [
            spec(2, 0, 1, 2),
            spec(8, 0, 0, 3),
            spec(1, 0, 6, 6),
            spec(16, 0, 3, 1),
            spec(12, 0, 3, 7),
        ] {
            assert!(build(&invalid).is_err());
        }
    }

    #[test]
    fn cancel_refunds_and_queue_survives_midnight_without_early_delivery() {
        let s = spec(1, 47, 5, 2);
        let mut run = start(&s);
        let reserve = |worker| Job::Reserve { worker, station: 1 };
        job(&mut run, reserve(1)).unwrap();
        job(&mut run, reserve(2)).unwrap();
        job(&mut run, Job::Cancel { worker: 1 }).unwrap();
        assert_eq!(state(&run).stations[&1].job.as_ref().unwrap().worker, 2);
        job(&mut run, reserve(1)).unwrap();
        let save = run.save().unwrap();
        let mut run = game(&s).resume(run.cursor().run, &save).unwrap();
        for expected in 1..=2 {
            let before = run.cursor();
            assert_eq!(
                job(&mut run, Job::Visit { index: 0 }),
                Err("INVENTORY_CAPACITY")
            );
            assert_eq!(run.cursor(), before);
            let c = state(&run);
            let minutes = (c.stations[&1].job.as_ref().unwrap().due - c.minute) as u16;
            job(&mut run, Job::Advance { minutes }).unwrap();
            assert!(state(&run).minute >= 1440);
            assert_eq!(state(&run).inventory[&2], expected);
        }
        job(&mut run, Job::Visit { index: 0 }).unwrap();
        assert_eq!(state(&run).stage, COMPLETE);
        assert!(job(&mut run, Job::Visit { index: 0 }).is_err());
    }

    #[test]
    fn evening_choice_is_exclusive_and_changes_the_party_even_at_max_difficulty() {
        for choice in [1, 2] {
            let mut run = start(&spec(16, u16::MAX, 5, 6));
            for day in 0u16..6 {
                let visit = |offset: u16| Job::Visit {
                    index: 3 * day + offset,
                };
                job(&mut run, visit(0)).unwrap();
                job(&mut run, visit(choice)).unwrap();
                assert!(job(&mut run, visit(3 - choice)).is_err());
                assert_eq!(state(&run).minute, 480 + 1440 * (u32::from(day) + 1));
            }
            let full = Job::Deploy {
                index: 0,
                party: vec![1, 2, 3],
            };
            if choice == 1 {
                job(&mut run, full).unwrap();
            } else {
                assert_eq!(job(&mut run, full), Err("SCHEDULE_LOCKED"));
                job(
                    &mut run,
                    Job::Deploy {
                        index: 0,
                        party: vec![1, 2],
                    },
                )
                .unwrap();
            }
            play_lanes(&mut run);
            assert_eq!(state(&run).stage, COMPLETE);
        }
    }

    // 对方主动让回合，验证各条通路与结算的可达性，不引入宿主的 AI 策略。
    fn play_lanes(run: &mut Session) {
        for _ in 0..200 {
            let Ok((rules, b)) = run.board() else { return };
            if let Some(team) = b.winner {
                assert_eq!(team, 0);
                return;
            }
            let unit = b.active;
            let actor = b.roster.iter().find(|u| u.id == unit).unwrap();
            let width = u16::from(rules.width);
            let target = b.roster.iter().find(|u| {
                actor.team == 0 && u.team == 1 && u.hp > 0 && u.cell / width == actor.cell / width
            });
            let mut turn = Turn::End { unit };
            if let Some(enemy) = target {
                if enemy.cell - actor.cell <= u16::from(actor.reach) {
                    if b.remaining >= actor.strike_cost {
                        turn = Turn::Strike {
                            unit,
                            target: enemy.id,
                        };
                    }
                } else if let Ok(next) = run.route(unit, actor.cell + 1) {
                    turn = Turn::Move {
                        unit,
                        to: next.cell,
                        expected_cost: next.cost,
                    };
                }
            }
            if matches!(run.frame(), Frame::Tactics(_)) {
                send(run, Action::Tactics(turn)).unwrap();
            } else {
                job(run, Job::Turn(turn)).unwrap();
            }
        }
        panic!("战斗超出测试回合上限");
    }

    #[test]
    fn tactical_lanes_and_both_campaigns_reach_victory_with_unique_loot() {
        let mut tactics = start(&spec(12, 321, 5, 6));
        play_lanes(&mut tactics);
        assert!(matches!(tactics.frame(), Frame::Tactics(b) if b.winner == Some(0)));
        for genre in [8, 17] {
            let mut run = start(&spec(genre, 502, 5, 3));
            for chapter in 0u16..3 {
                let index = if genre == 17 { 2 * chapter } else { chapter };
                job(&mut run, Job::Visit { index }).unwrap();
                let deploy = Job::Deploy {
                    index: chapter,
                    party: vec![1, 2, 3],
                };
                job(&mut run, deploy.clone()).unwrap();
                play_lanes(&mut run);
                assert!(job(&mut run, deploy).is_err());
                assert_eq!(state(&run).inventory[&(10 + chapter)], 1);
                assert!(state(&run).battles.contains(&chapter));
            }
            assert_eq!(state(&run).stage, COMPLETE);
        }
    }
}
