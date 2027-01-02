//! 19 种玩法轮流担任三段中的每个位置。检查作者配置、展开、输入和恢复，
//! 不把独立启动第二、三段当成已经打通前一段，也不直接改当前幕或结算状态。
use super::{
    Game, Pad, Rules, Session, View, WRONG,
    blueprint::{self, Spec},
    flow::{Edit, Program},
    genre,
    hud::{Field, UiProgram},
    story::Scene,
};
use uuid::Uuid;

fn series(middle: u8, view: View) -> Spec {
    let part = |genre, seed| Spec {
        title: format!("远行篇{genre}"),
        genre,
        seed,
        view,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: Vec::new(),
    };
    let mut book = part((middle + 17) % 19 + 1, 7);
    book.chapters = vec![part(middle, 27), part(middle % 19 + 1, 53)];
    // 用全案正式解析入口，不能借用测试夹具放宽可接受的作者字段。
    blueprint::parse(&serde_json::to_string(&book).unwrap()).unwrap()
}

fn scenes(game: &Game) -> &[Scene] {
    let Rules::Story(book) = &game.rules else {
        panic!("多关应进入剧情运行器")
    };
    &book.scenes
}

fn launch(spec: &Spec) -> Game {
    // 故意复用标识，以便单独验证规则变化会拒绝旧记录。
    spec.game(Uuid::from_u128(2101), Uuid::from_u128(2102))
        .unwrap()
}

fn controls(session: &Session, genre: u8, first: bool) -> Pad {
    let keys = session.commands();
    let mut pad = Pad::default();
    match genre {
        13 | 14 => {
            // 传球起手后由实际飞行继续，不强制第二次传球。
            if first {
                assert_eq!(keys.get(1).copied(), Some("传球"));
                pad.press = Some(1);
            }
        }
        19 => pad.axis = [0, -1000],
        4 | 5 | 15 => {
            pad.axis = [700, 0];
            pad.press = first.then_some(0);
        }
        6 | 7 | 9 | 10 | 11 => {
            pad.axis = [500, 0];
            pad.other = [0, 500];
            pad.press = first.then_some(0);
        }
        // 回合交接时可能只有电脑动作，不能捏造尚未显示的用户选项。
        _ => pad.press = (!keys.is_empty()).then_some(0),
    }
    assert!(
        pad.press.is_none_or(|k| k < keys.len()),
        "类型 {genre} 越界选择"
    );
    pad
}

fn step(session: &mut Session, genre: u8, first: bool) {
    let cursor = session.cursor();
    let before = super::bytes(session.frame()).unwrap();
    let pad = controls(session, genre, first);
    assert!(session.control(pad).unwrap(), "类型 {genre} 未受理操作");
    assert_eq!(session.cursor().sequence, cursor.sequence + 1);
    assert_eq!(session.cursor().run, cursor.run);
    assert_ne!(
        super::bytes(session.frame()).unwrap(),
        before,
        "类型 {genre} 世界未推进"
    );
}

// 公共状态可跨类型使用，专属字段必须同时匹配三个作者关才能绑在整部作品上。
fn ui_for(spec: &Spec) -> UiProgram {
    let mut ui = UiProgram {
        fields: vec![
            Field::Chapter,
            Field::Title,
            Field::Genre,
            Field::Status,
            Field::Steps,
        ],
        ..Default::default()
    };
    for f in Field::ALL {
        if ui.fields.contains(&f) {
            continue;
        }
        let one = UiProgram {
            fields: vec![f],
            ..Default::default()
        };
        let compatible = spec.levels().all(|l| match f {
            Field::Failures | Field::Pickups => matches!(l.genre, 4 | 5 | 15),
            Field::Health | Field::Allies | Field::Hostiles | Field::ReadyIn => matches!(l.genre, 6 | 7 | 9 | 10 | 11),
            Field::Speed => matches!(l.genre, 3 | 19),
            Field::Laps | Field::Rank | Field::Gates => l.genre == 19,
            Field::Stamina => l.genre == 2,
            _ => unreachable!(),
        });
        if compatible {
            one.check(spec).unwrap();
            if ui.fields.len() < 6 {
                ui.fields.push(f);
            }
        } else {
            assert_eq!(one.check(spec), Err("PLAY_UI_BINDING"));
        }
    }
    let restored: UiProgram = serde_json::from_slice(&super::bytes(&ui).unwrap()).unwrap();
    assert_eq!(restored, ui);
    restored.check(spec).unwrap();
    restored
}

fn read_hud(ui: &UiProgram, s: &Session, book: &Spec, index: usize) -> Vec<String> {
    let level = book.level(index);
    let values: Vec<_> = ui
        .fields
        .iter()
        .map(|f| {
            let text = f
                .read(s, book, index, 1)
                .unwrap_or_else(|| panic!("第 {} 段缺少 {f:?}", index + 1));
            assert!(!text.trim().is_empty());
            text
        })
        .collect();
    assert_eq!(values[0], format!("{:02} / 03", index + 1));
    assert_eq!(values[1], level.title);
    assert_eq!(values[2], genre::label(level.genre, 1));
    assert_eq!(values[3], s.readout_in(1));
    assert_eq!(values[4], format!("▶ {}", s.cursor().sequence));
    values
}

fn exercise(game: &Game, book: &Spec, ui: &UiProgram, index: usize) -> Vec<u8> {
    let level = book.level(index);
    let run = Uuid::from_u128(2103);
    let mut original = game.clone().start(run).unwrap();
    assert_eq!(original.view(), level.effective_view());
    let initial = read_hud(ui, &original, book, index);
    step(&mut original, level.genre, true);
    let current = read_hud(ui, &original, book, index);
    assert_ne!(initial[4], current[4]);
    let checkpoint = original.save().unwrap();
    let mut reopened = game.clone().resume(run, &checkpoint).unwrap();
    assert_eq!(reopened.cursor(), original.cursor());
    assert_eq!(reopened.save().unwrap(), checkpoint);
    assert_eq!(read_hud(ui, &reopened, book, index), current);
    for session in [&mut original, &mut reopened] {
        step(session, level.genre, false);
    }
    assert_eq!(original.save().unwrap(), reopened.save().unwrap());
    assert_eq!(
        super::bytes(original.frame()).unwrap(),
        super::bytes(reopened.frame()).unwrap()
    );
    assert_eq!(original.poses(), reopened.poses());
    assert_eq!(
        read_hud(ui, &original, book, index),
        read_hud(ui, &reopened, book, index)
    );
    checkpoint
}

fn verify_segment(program: &Program, index: usize, offset: usize, slice: &[Scene]) -> Game {
    let node = program.node(index + 1).unwrap();
    assert!(node.level.chapters.is_empty());
    let game = launch(&node.level);
    let rules: Vec<&Rules> = match &game.rules {
        Rules::Story(story) => story.scenes.iter().map(|s| &s.rules).collect(),
        leaf => vec![leaf],
    };
    assert_eq!(rules.len(), slice.len());
    for (i, (scene, single)) in slice.iter().zip(rules).enumerate() {
        assert_eq!(scene.view, node.level.effective_view());
        assert_eq!(
            super::bytes(&scene.rules).unwrap(),
            super::bytes(single).unwrap()
        );
        // 当前作者输入不含分支，所有出口应指向下一幕；只有最后一段末幕才允许结束。
        let terminal = index + 1 == program.len() && i + 1 == slice.len();
        assert_eq!(scene.exits.len(), 1);
        assert_eq!(
            scene.exits[0].to,
            (!terminal).then_some((offset + i + 1) as u16)
        );
    }
    let compiled_goals: Vec<_> = slice
        .iter()
        .flat_map(|scene| &scene.exits)
        .map(|exit| &exit.goal)
        .collect();
    let goals = program.goals(index + 1).unwrap();
    assert_eq!(
        compiled_goals,
        goals.iter().map(|exit| &exit.goal).collect::<Vec<_>>()
    );
    game
}

fn verify_series(middle: u8, view: View) {
    let source = series(middle, view);
    let original = Program::read(&source).unwrap();
    assert_eq!(original.len(), 3);
    assert_eq!(original.node(2).unwrap().level.genre, middle);
    let mut edited = original.clone();
    edited.edit(2, Edit::Difficulty(3)).unwrap();
    let mut expected = source.clone();
    expected.chapters[0].difficulty = 3;
    let book = blueprint::parse(&serde_json::to_string(&edited.spec()).unwrap()).unwrap();
    assert_eq!(book, expected);
    assert_eq!(Program::read(&book).unwrap(), edited);
    assert_eq!(original.spec(), source);
    let before = launch(&source);
    let after = launch(&book);
    let ui = ui_for(&book);
    let starts = book.chapter_starts().unwrap();
    assert_eq!(source.chapter_starts().unwrap(), starts);
    assert_eq!(starts.len(), 3);
    assert_eq!(starts[0], 0);
    assert_eq!(scenes(&before).len(), scenes(&after).len());
    let mut checkpoints: Vec<Vec<u8>> = Vec::new();
    for (index, &start) in starts.iter().enumerate() {
        let end = starts
            .get(index + 1)
            .copied()
            .unwrap_or(scenes(&after).len());
        let from = &scenes(&before)[start..end];
        let to = &scenes(&after)[start..end];
        assert!(!to.is_empty());
        assert_eq!(
            super::bytes(&from).unwrap() == super::bytes(&to).unwrap(),
            index != 1,
            "{view:?} 类型 {middle} 编辑波及错误的段 {}",
            index + 1
        );
        let isolated = verify_segment(&edited, index, start, to);
        // 用完整作品的栏目和编号读取对应的独立关卡，不从内部幕号推测作者编号。
        let raw = exercise(&isolated, &book, &ui, index);
        let run = Uuid::from_u128(2103);
        let old = launch(&original.node(index + 1).unwrap().level);
        // 仅单关适用的体力、圈数、生命等不能借整部作品的公共字段蒙混过关。
        let single = &edited.node(index + 1).unwrap().level;
        let local = isolated.clone().resume(run, &raw).unwrap();
        for f in Field::ALL {
            let one = UiProgram {
                fields: vec![f],
                ..Default::default()
            };
            let reading = f.read(&local, single, 0, 1);
            assert_eq!(
                one.check(single).is_ok(),
                reading.is_some(),
                "{middle} {view:?} {index} {f:?}"
            );
            if let Some(text) = reading {
                assert!(!text.trim().is_empty());
            }
        }
        if index == 1 {
            assert!(matches!(old.resume(run, &raw), Err(WRONG)));
        } else {
            assert_eq!(old.resume(run, &raw).unwrap().save().unwrap(), raw);
        }
        for prior in &checkpoints {
            assert!(matches!(isolated.clone().resume(run, prior), Err(WRONG)));
        }
        checkpoints.push(raw);
    }
    // 首关完全相同，但全剧中段规则已变，原整局不能无提示接续。
    let raw = exercise(&before, &source, &ui, 0);
    assert!(matches!(
        after.clone().resume(Uuid::from_u128(2103), &raw),
        Err(WRONG)
    ));
    let _ = exercise(&after, &book, &ui, 0);
}

#[test]
fn side_series() {
    // 非横版玩法按既有 effective_view 映射到 Top，保留作者请求的 Side。
    for middle in 1..=19 {
        verify_series(middle, View::Side);
    }
}
#[test]
fn isometric_series() {
    for middle in 1..=19 {
        verify_series(middle, View::Isometric);
    }
}
#[test]
fn spatial_series() {
    for middle in 1..=19 {
        verify_series(middle, View::Spatial);
    }
}

// 以下两例只从第一关开始。同一个运行号内逐次支付制作成本、落台收信和打完决斗。
mod continuous {
    use super::{launch, read_hud, ui_for};
    use crate::gameplay::{
        Action, Frame, Game, Pad, Request, Rules, Session, activities, blueprint, duel, story,
        tap_jump::Flight,
    };
    use uuid::Uuid;

    fn world(s: &Session) -> &story::State {
        let Frame::Story(w) = s.frame() else {
            panic!("必须在原作品内")
        };
        w
    }
    fn send(s: &mut Session, pad: Pad) {
        let prior = s.cursor();
        if let Some(i) = pad.press {
            assert!(i < s.commands().len());
        }
        assert!(s.control(pad).unwrap());
        assert_eq!(s.cursor().sequence, prior.sequence + 1);
        assert_eq!(s.cursor().run, prior.run);
    }
    fn tap(s: &mut Session, index: usize) {
        send(
            s,
            Pad {
                press: Some(index),
                ..Pad::default()
            },
        );
    }
    fn reopen(game: &Game, s: &mut Session) {
        let raw = s.save().unwrap();
        let copy = game.clone().resume(s.cursor().run, &raw).unwrap();
        assert_eq!(copy.cursor(), s.cursor());
        assert_eq!(copy.save().unwrap(), raw);
        assert_eq!(
            super::super::bytes(copy.frame()).unwrap(),
            super::super::bytes(s.frame()).unwrap()
        );
        assert_eq!(copy.commands(), s.commands());
        *s = copy;
    }
    fn paid_once(s: &Session) {
        let w = world(s);
        let quest = w.quest.as_ref().unwrap();
        assert_eq!((quest.letters(), quest.reward()), (1, 100));
        assert_eq!(w.expedition.as_ref().unwrap().xp(), 100);
    }

    fn reach_ring() -> (Game, Session) {
        let spec = blueprint::parse(
            r#"{
          "title":"工坊来信","genre":1,"view":"Isometric","seed":7,"difficulty":1,"length":2,
          "parameters":{"questLetters":1,"questXp":100},
          "chapters":[
            {"title":"河谷栈桥","genre":5,"view":"Side","seed":0,"difficulty":1,"length":2,
             "parameters":{"pickups":1}},
            {"title":"试炼场","genre":18,"view":"Spatial","seed":0,"difficulty":1,"length":2,
             "parameters":{"health":10}}
          ]}"#,
        )
        .unwrap();
        let ui = ui_for(&spec);
        let game = launch(&spec);
        let mut s = game.clone().start(Uuid::from_u128(2201)).unwrap();
        let _ = read_hud(&ui, &s, &spec, s.scene_index());
        assert_eq!(s.commands()[0], "安排制作");
        tap(&mut s, 0);
        assert!(matches!(s.active().1,Frame::Campaign(c) if c.stations[&1].job.is_some()));
        reopen(&game, &mut s);
        for _ in 0..16 {
            if !world(&s).available.is_empty() {
                break;
            }
            tap(&mut s, 0);
        }
        assert!(matches!(s.active().1,Frame::Campaign(c) if c.stage==activities::COMPLETE));
        assert_eq!(s.commands(), ["前进"]);
        tap(&mut s, 0);
        assert_eq!((s.scene_index(), s.view()), (1, super::View::Side));
        let _ = read_hud(&ui, &s, &spec, s.scene_index());
        assert_eq!(world(&s).expedition.as_ref().unwrap().xp(), 0);
        for target in 1..=3 {
            let mut flight = Flight::begin(&s, target);
            assert!(flight.is_some());
            while let Some(pad) = Flight::next(&mut flight, &s, false) {
                send(&mut s, pad);
            }
            assert!(
                matches!(s.active().1,Frame::Platform(p) if p.support==Some(target) && p.failures==0)
            );
            paid_once(&s);
            if target == 1 {
                assert!(world(&s).available.is_empty());
                reopen(&game, &mut s);
            }
        }
        assert_eq!(s.commands(), ["前进"]);
        tap(&mut s, 0);
        let _ = read_hud(&ui, &s, &spec, s.scene_index());
        assert_eq!((s.scene_index(), s.view()), (2, super::View::Spatial));
        assert_eq!(world(&s).transitions, 2);
        assert!(world(&s).facts.contains(&1));
        assert!(matches!(s.active().1,Frame::Duel(d) if d.tick==0 && d.score==[0,0]));
        (game, s)
    }

    fn finish(game: &Game, s: &mut Session) {
        // 从实际间距选择轻击输入。保留对手本身的走位与进攻决策。
        for _ in 0..20 {
            let (Rules::Duel(r), Frame::Duel(d)) = s.active() else {
                panic!()
            };
            if d.outcome.is_some() {
                break;
            }
            let gap = d.fighters[1].x - d.fighters[0].x;
            let pad = if d.fighters[0].attack.is_some() {
                Pad::default()
            } else if gap < r.strikes[0].forward[1] + r.hurt_radius {
                Pad {
                    press: Some(0),
                    ..Pad::default()
                }
            } else {
                Pad {
                    axis: [1000, 0],
                    ..Pad::default()
                }
            };
            send(s, pad);
        }
        assert!(
            matches!(s.active().1,Frame::Duel(d) if d.outcome==Some(duel::Outcome::Win(0)) && d.fighters[1].hp==0)
        );
        assert_eq!(s.commands(), ["前进"]);
        assert_eq!(s.verdict(), None);
        reopen(game, s);
        tap(s, 0);
        assert_eq!(s.verdict(), Some("完成"));
        assert_eq!(world(s).transitions, 3);
        paid_once(s);
        reopen(game, s);
        assert!(world(s).complete && s.commands().is_empty());
        let saved = s.save().unwrap();
        assert!(
            !s.control(Pad {
                press: Some(0),
                ..Pad::default()
            })
            .unwrap()
        );
        assert_eq!(s.save().unwrap(), saved);
    }

    #[test]
    fn order_letter_and_duel_complete_in_one_resumed_run() {
        let (game, mut s) = reach_ring();
        finish(&game, &mut s);
    }

    #[test]
    fn twenty_real_losses_and_retries_then_reload_and_finish() {
        let (game, mut s) = reach_ring();
        let clean = super::super::bytes(s.frame()).unwrap();
        for attempt in 1..=20 {
            // 空操作仍由执行器驱动敌方接近与打击。平局、主动重置和超时都不计失败。
            for _ in 0..64 {
                if s.retry_scene() {
                    break;
                }
                send(&mut s, Pad::default());
            }
            assert!(
                matches!(s.active().1,Frame::Duel(d)
                if d.outcome==Some(duel::Outcome::Win(1)) && d.fighters[0].hp==0 && d.score==[0,1]),
                "第 {attempt} 次须由对手实际击倒"
            );
            assert!(s.retry_scene());
            assert_eq!(s.commands(), ["下一局", "重试"]);
            if attempt == 10 {
                reopen(&game, &mut s);
            }
            let before = s.cursor();
            assert!(!s.control(Pad::default()).unwrap());
            assert_eq!(s.cursor(), before);
            tap(&mut s, 1);
            // 迟到的同一重试请求必须去重；不可多清一次状态或重复支付委托奖励。
            let retry = Request {
                expected: before,
                action: Action::Story(story::Action::Retry { scene: 2 }),
            };
            assert!(s.advance(&retry).unwrap().duplicate);
            assert_eq!(s.cursor().sequence, before.sequence + 1);
            assert!(!s.retry_scene());
            paid_once(&s);
            assert_eq!(
                super::super::bytes(s.frame()).unwrap(),
                clean,
                "第 {attempt} 次重试残留状态"
            );
        }
        reopen(&game, &mut s);
        finish(&game, &mut s);
    }
}
