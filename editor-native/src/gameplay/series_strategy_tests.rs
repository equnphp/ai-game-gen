//! 回合与战棋四类（8 队伍冒险、12 战棋、16 日历社交、17 剧情战术）：各自三个同类型、
//! 不同种子的作者关，在同一 Session 内只经真实合法输入按序通关。
//! 中途保存读回后继续同一局；不篡改状态、不跳关、不预制成果，也不放宽通关判定。
use super::{
    Action, Frame, Game, Pad, Request, Rules, Session, View,
    activities::COMPLETE,
    blueprint::{self, Spec},
    campaign, story,
};
use uuid::Uuid;

/// 三关种子互不相同；视角只影响投影，不参与回合与距离判定。
const SEEDS: [u16; 3] = [11, 202, 40003];
const VIEWS: [View; 3] = [View::Top, View::Isometric, View::Spatial];
/// 四类通用的合法参数上限：只降低战斗难度，日程、关系、部署和出口判定保持原样。
const TEAM_HEALTH: u16 = 300;
const TEAM_DAMAGE: u16 = 100;
/// 单场战斗的步数上限；超出即判为未能取胜，而不是无限等待。
const BATTLE_STEPS: usize = 400;
/// 玩家回合的按钮优先级：能打就打，否则推进，最后才结束回合。
const PRIORITY: [&str; 3] = ["最近攻击", "战术移动", "结束回合"];

fn level(genre: u8, seed: u16, view: View, title: &str) -> Spec {
    let mut parameters: super::parameters::Parameters = Default::default();
    parameters.team_health = Some(TEAM_HEALTH);
    parameters.team_damage = Some(TEAM_DAMAGE);
    Spec {
        title: title.into(),
        genre,
        view,
        seed,
        difficulty: 1,
        length: 2,
        parameters,
        chapters: vec![],
    }
}

fn series(genre: u8) -> Spec {
    let titles = ["河谷哨站", "雾林驿站", "雪岭要塞"];
    let mut book = level(genre, SEEDS[0], VIEWS[0], titles[0]);
    book.chapters = (1..3usize)
        .map(|i| level(genre, SEEDS[i], VIEWS[i], titles[i]))
        .collect();
    // 走全案正式解析入口，不能借测试夹具放宽可接受的作者字段。
    blueprint::parse(&serde_json::to_string(&book).unwrap()).unwrap()
}

fn launch(book: &Spec) -> (Game, Session) {
    let game = book
        .game(Uuid::from_u128(2301), Uuid::from_u128(2302))
        .unwrap();
    let s = game.clone().start(Uuid::from_u128(2303)).unwrap();
    (game, s)
}

fn world(s: &Session) -> &story::State {
    let Frame::Story(w) = s.frame() else {
        panic!("多关应进入剧情运行器")
    };
    w
}

fn schedule(s: &Session) -> &campaign::State {
    let Frame::Campaign(c) = s.active().1 else {
        panic!("应处于日程帧")
    };
    c
}

fn step(s: &mut Session, pad: Pad, why: &str) {
    let before = s.cursor();
    let frame = super::bytes(s.frame()).unwrap();
    assert!(
        s.control(pad).unwrap_or_else(|e| panic!("{why}：{e}")),
        "{why}：操作未受理"
    );
    assert_eq!(
        s.cursor().sequence,
        before.sequence + 1,
        "{why}：游标应前进一格"
    );
    assert_eq!(s.cursor().run, before.run, "{why}：运行号不能改变");
    assert_ne!(super::bytes(s.frame()).unwrap(), frame, "{why}：世界未推进");
}

fn tap(s: &mut Session, index: usize, why: &str) {
    let keys = s.commands();
    assert!(keys.len() <= 6, "{why}：按钮过多 {keys:?}");
    assert!(index < keys.len(), "{why}：越界选择 {index}，现有 {keys:?}");
    step(
        s,
        Pad {
            press: Some(index),
            ..Pad::default()
        },
        why,
    );
}

fn press(s: &mut Session, label: &str, why: &str) {
    let keys = s.commands();
    let Some(index) = keys.iter().position(|k| *k == label) else {
        panic!("{why}：缺少按钮 {label}，现有 {keys:?}")
    };
    tap(s, index, why);
}

/// 保存后以同一作品、同一运行号读回，并改用读回的会话继续；
/// 游标、存档、帧、按钮、读数与姿态都必须与保存时一致。
fn reopen(game: &Game, s: &mut Session, why: &str) {
    let raw = s.save().unwrap();
    let copy = game
        .clone()
        .resume(s.cursor().run, &raw)
        .unwrap_or_else(|e| panic!("{why}：读回失败 {e}"));
    assert_eq!(copy.cursor(), s.cursor(), "{why}：游标");
    assert_eq!(copy.save().unwrap(), raw, "{why}：存档字节");
    assert_eq!(
        super::bytes(copy.frame()).unwrap(),
        super::bytes(s.frame()).unwrap(),
        "{why}：帧"
    );
    assert_eq!(copy.commands(), s.commands(), "{why}：按钮");
    assert_eq!(copy.readout(), s.readout(), "{why}：读数");
    assert_eq!(copy.poses(), s.poses(), "{why}：姿态");
    *s = copy;
}

/// 目标未达成时，直接提交出口也必须被拒绝，且不改动游标、日志和世界。
fn locked(s: &mut Session, why: &str) {
    let raw = s.save().unwrap();
    let frame = super::bytes(s.frame()).unwrap();
    let request = Request {
        expected: s.cursor(),
        action: Action::Story(story::Action::Exit {
            scene: world(s).scene,
            index: 0,
        }),
    };
    assert_eq!(
        s.advance(&request).unwrap_err(),
        "STORY_LOCKED",
        "{why}：不能提前离关"
    );
    assert_eq!(s.cursor(), request.expected, "{why}：被拒请求不能改动游标");
    assert_eq!(s.save().unwrap(), raw, "{why}：被拒请求不能写入日志");
    assert_eq!(
        super::bytes(s.frame()).unwrap(),
        frame,
        "{why}：被拒请求不能改动世界"
    );
}

fn enter(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    let why = format!("第 {} 关", index + 1);
    assert_eq!(s.scene_index(), index, "{why}：幕号");
    assert_eq!(world(s).transitions, index as u32, "{why}：切幕次数");
    assert_eq!(s.view(), book.level(index).effective_view(), "{why}：视角");
    assert!(s.turn_based(), "{why}：应为回合玩法");
    let Rules::Story(rules) = &game.rules else {
        panic!("多关应编译为剧情运行器")
    };
    let scene = &rules.scenes[index];
    // 当前幕的规则必须正是该作者关的展开，不能是别的关或复制的规则。
    assert_eq!(
        super::bytes(&scene.rules).unwrap(),
        super::bytes(&book.level(index).single_rules().unwrap()).unwrap(),
        "{why}：规则与作者关不符"
    );
    assert_eq!(scene.exits.len(), 1, "{why}：只应有一个主出口");
    assert_eq!(
        scene.exits[0].to,
        (index < 2).then_some(index as u16 + 1),
        "{why}：出口去向"
    );
    assert!(world(s).available.is_empty(), "{why}：刚进关不应开放出口");
    locked(s, &why);
}

/// 目标达成后唯一出口是“前进”；读回后再前进仍属同一局。
fn forward(game: &Game, s: &mut Session, index: usize, resume: bool) {
    let why = format!("离开第 {} 关", index + 1);
    assert_eq!(s.commands(), ["前进"], "{why}");
    assert_eq!(world(s).available, [0u16], "{why}");
    assert_eq!(s.verdict(), None, "{why}：非末关不能判定完成");
    if resume {
        reopen(game, s, &why);
    }
    tap(s, 0, &why);
    assert_eq!(s.scene_index(), index + 1, "{why}：必须进入下一关");
    assert_eq!(world(s).transitions, index as u32 + 1, "{why}：切幕次数");
    assert!(!world(s).complete, "{why}：中途不能结束");
}

fn finish(game: &Game, s: &mut Session) {
    assert_eq!(s.commands(), ["前进"]);
    assert_eq!(world(s).available, [0u16]);
    assert_eq!(s.verdict(), None, "按下最终前进前不应判定完成");
    reopen(game, s, "结局前");
    tap(s, 0, "结局");
    assert_eq!(s.scene_index(), 2);
    assert_eq!(world(s).transitions, 3, "三关各前进一次");
    assert!(world(s).complete);
    assert_eq!(s.verdict(), Some("完成"));
    assert!(s.commands().is_empty());
    reopen(game, s, "通关后");
    assert_eq!(s.verdict(), Some("完成"));
    let saved = s.save().unwrap();
    let cursor = s.cursor();
    assert!(
        !s.control(Pad {
            press: Some(0),
            ..Pad::default()
        })
        .unwrap()
    );
    assert_eq!(s.cursor(), cursor);
    assert_eq!(s.save().unwrap(), saved);
}

/// 回合战只经按钮进行：玩家按优先级选择，敌方回合由执行器自动走一步。
/// 首次敌方行动后保存读回，之后的战斗全部在读回的会话里完成。
fn fight(game: &Game, s: &mut Session, enemies: usize, why: &str) {
    let (_, board) = s.board().unwrap_or_else(|_| panic!("{why}：应处于战斗"));
    assert!(board.winner.is_none(), "{why}：开局不应已有胜负");
    assert_eq!(board.turn, 1, "{why}：应从第一回合开始");
    let ours: Vec<_> = board.roster.iter().filter(|u| u.team == 0).collect();
    assert_eq!(ours.len(), 3, "{why}：全员出战应有三名队员");
    // 合法参数只改写我方数值，击倒仍须由真实出手完成。
    assert!(
        ours.iter()
            .all(|u| u.hp == TEAM_HEALTH && u.power == TEAM_DAMAGE),
        "{why}：作者参数未生效"
    );
    assert_eq!(
        board.roster.iter().filter(|u| u.team == 1).count(),
        enemies,
        "{why}：敌方数量"
    );
    let (mut mine, mut theirs, mut resumed) = (0, 0, false);
    for _ in 0..BATTLE_STEPS {
        let Ok((_, board)) = s.board() else {
            break;
        };
        if board.winner.is_some() {
            break;
        }
        assert!(
            board
                .roster
                .iter()
                .filter(|u| u.team == 0)
                .all(|u| u.hp > 0),
            "{why}：我方不应被击倒"
        );
        if s.commands().is_empty() {
            // 敌方回合没有玩家按钮：空按下只推进电脑一步，不能捏造选项。
            theirs += 1;
            step(s, Pad::default(), why);
            if !resumed {
                resumed = true;
                reopen(game, s, why);
            }
            continue;
        }
        mine += 1;
        let keys = s.commands();
        assert!(
            keys.iter().all(|k| PRIORITY.contains(k)),
            "{why}：未知按钮 {keys:?}"
        );
        let index = PRIORITY
            .iter()
            .find_map(|l| keys.iter().position(|k| k == l))
            .unwrap();
        tap(s, index, why);
    }
    assert!(
        resumed && mine > 0 && theirs > 0,
        "{why}：敌我双方都应实际行动并读回"
    );
    let ended = s.board().is_err() || s.board().unwrap().1.winner.is_some();
    assert!(ended, "{why}：战斗未在 {BATTLE_STEPS} 步内结束");
}

fn deploy_all(s: &mut Session, why: &str) {
    let keys = s.commands();
    assert!(
        keys.contains(&"全员出战"),
        "{why}：缺少全员出战，现有 {keys:?}"
    );
    press(s, "全员出战", why);
}

/// 8 队伍冒险：每章先走路线再全员出战；战利品和阶段只能由真实胜利推进。
fn expedition_level(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    enter(game, s, book, index);
    let count = u16::from(book.level(index).length);
    for chapter in 0..count {
        let why = format!("第 {} 关第 {} 章", index + 1, chapter + 1);
        press(s, "继续探索", &why);
        assert_eq!(
            schedule(s).stage,
            2 * chapter + 1,
            "{why}：路线应停在遭遇点"
        );
        assert!(schedule(s).encounter.is_none(), "{why}：尚未开战");
        locked(s, &why);
        deploy_all(s, &why);
        fight(game, s, 2, &why);
        // 只有真实胜利才登记遭遇、发放战利品并推进阶段。
        let won = if chapter + 1 == count {
            COMPLETE
        } else {
            2 * (chapter + 1)
        };
        assert!(schedule(s).encounter.is_none(), "{why}：遭遇应已结算");
        assert_eq!(schedule(s).stage, won, "{why}：胜利后的阶段");
        assert!(
            schedule(s).battles.contains(&chapter),
            "{why}：胜利应登记遭遇"
        );
        assert_eq!(
            schedule(s).inventory.get(&(10 + chapter)),
            Some(&1),
            "{why}：战利品"
        );
        assert_eq!(
            schedule(s).visits.len(),
            usize::from(chapter + 1),
            "{why}：路线数"
        );
    }
    assert_eq!(
        schedule(s).stage,
        COMPLETE,
        "第 {} 关应完成全部章节",
        index + 1
    );
    assert_eq!(schedule(s).battles.len(), usize::from(count));
    assert_eq!(
        schedule(s).inventory.len(),
        usize::from(count),
        "未走捷径时背包只有战利品"
    );
}

/// 17 剧情战术：每章先花更多时间协作，关系达标后第三人才能出战。
fn story_tactics_level(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    enter(game, s, book, index);
    let count = u16::from(book.level(index).length);
    for chapter in 0..count {
        let why = format!("第 {} 关第 {} 章", index + 1, chapter + 1);
        let keys = s.commands();
        assert!(
            keys.contains(&"协作") && keys.contains(&"走捷径") && !keys.contains(&"全员出战"),
            "{why}：应先在协作与捷径之间选择，现有 {keys:?}"
        );
        // 协作不发补给：以协作前的背包快照为准，上一章的战利品必须原样保留。
        let bag = schedule(s).inventory.clone();
        press(s, "协作", &why);
        assert_eq!(
            schedule(s).stage,
            2 * chapter + 1,
            "{why}：路线应停在遭遇点"
        );
        // 难度 1 时每章协作 +3 关系；第 k 章第三人需求为 2×(k+1)，协作后必定达标。
        assert_eq!(
            schedule(s).affinity,
            3 * (chapter + 1),
            "{why}：协作应累积关系"
        );
        assert_eq!(schedule(s).inventory, bag, "{why}：协作前后背包应保持不变");
        locked(s, &why);
        deploy_all(s, &why);
        fight(game, s, 2, &why);
        let won = if chapter + 1 == count {
            COMPLETE
        } else {
            2 * (chapter + 1)
        };
        assert_eq!(schedule(s).stage, won, "{why}：胜利后的阶段");
        assert!(
            schedule(s).battles.contains(&chapter),
            "{why}：胜利应登记遭遇"
        );
        assert_eq!(
            schedule(s).inventory.get(&(10 + chapter)),
            Some(&1),
            "{why}：战利品"
        );
    }
    assert_eq!(
        schedule(s).stage,
        COMPLETE,
        "第 {} 关应完成全部章节",
        index + 1
    );
    assert_eq!(schedule(s).battles.len(), usize::from(count));
    assert_eq!(schedule(s).affinity, 3 * count, "关系应跨章保留");
    assert_eq!(schedule(s).inventory.len(), usize::from(count));
}

/// 16 日历社交：每天上课后同一傍晚二选一；结伴活动积累关系，末战全员出战。
fn calendar_level(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    enter(game, s, book, index);
    let days = u16::from(book.level(index).length);
    for day in 0..days {
        let why = format!("第 {} 关第 {} 天", index + 1, day + 1);
        press(s, "上课", &why);
        assert_eq!(schedule(s).stage, 2 * day + 1, "{why}：上课后进入傍晚");
        let keys = s.commands();
        assert!(
            keys.contains(&"就近活动") && keys.contains(&"结伴活动") && !keys.contains(&"上课"),
            "{why}：傍晚应二选一，现有 {keys:?}"
        );
        press(s, "结伴活动", &why);
        assert_eq!(schedule(s).stage, 2 * day + 2, "{why}：活动后进入翌日");
        assert_eq!(schedule(s).affinity, 3 * (day + 1), "{why}：结伴应累积关系");
        assert_eq!(
            schedule(s).minute,
            480 + 1440 * (u32::from(day) + 1),
            "{why}：应到翌日 08:00"
        );
        assert!(schedule(s).inventory.is_empty(), "{why}：结伴不发补给");
    }
    let why = format!("第 {} 关末战", index + 1);
    locked(s, &why);
    // 难度 1 时第三人的关系需求为天数 + 1，结伴积累已足够全员出战。
    deploy_all(s, &why);
    fight(game, s, 2, &why);
    assert_eq!(schedule(s).stage, COMPLETE, "{why}：胜利后应完成本关");
    assert!(schedule(s).battles.contains(&0), "{why}：胜利应登记遭遇");
    assert_eq!(
        schedule(s).visits.len(),
        usize::from(2 * days),
        "{why}：每天两次活动"
    );
    assert_eq!(
        schedule(s).inventory.get(&10),
        Some(&1),
        "{why}：只有战利品"
    );
}

/// 12 战棋：进关即入战，没有日程；胜利须由真实击倒全部敌人达成。
fn tactics_level(game: &Game, s: &mut Session, book: &Spec, index: usize) {
    enter(game, s, book, index);
    let why = format!("第 {} 关", index + 1);
    assert!(
        matches!(s.active().1, Frame::Tactics(_)),
        "{why}：应直接进入战棋"
    );
    fight(game, s, 3, &why);
    let (_, board) = s.board().unwrap();
    assert_eq!(board.winner, Some(0), "{why}：应由我方取胜");
    assert!(
        board
            .roster
            .iter()
            .filter(|u| u.team == 1)
            .all(|u| u.hp == 0),
        "{why}：敌人应全部被击倒"
    );
    assert!(
        board
            .roster
            .iter()
            .filter(|u| u.team == 0)
            .all(|u| u.hp > 0),
        "{why}：我方应全部存活"
    );
}

type Level = fn(&Game, &mut Session, &Spec, usize);

/// 同一部作品从开局到结局只有一个运行号；第二关起全部在读回的会话里进行。
fn run_series(genre: u8, play: Level) {
    super::series_play_tests::run_views(series(genre), |book| play_book(book, play));
}
fn play_book(book: &Spec, play: Level) {
    assert_eq!(book.chapter_starts().unwrap(), [0usize, 1, 2]);
    let (game, mut s) = launch(book);
    assert!(matches!(&game.rules, Rules::Story(_)));
    assert_eq!(s.cursor().sequence, 0);
    for index in 0..3 {
        play(&game, &mut s, book, index);
        if index < 2 {
            forward(&game, &mut s, index, index == 1);
        }
    }
    finish(&game, &mut s);
}

#[test]
fn team_adventure_three_seeds_finish_in_one_resumed_run() {
    run_series(8, expedition_level);
}

#[test]
fn tactics_three_seeds_finish_in_one_resumed_run() {
    run_series(12, tactics_level);
}

#[test]
fn calendar_three_seeds_finish_in_one_resumed_run() {
    run_series(16, calendar_level);
}

#[test]
fn story_tactics_three_seeds_finish_in_one_resumed_run() {
    run_series(17, story_tactics_level);
}
