//! HUD 只读取普通作品真实运行帧；不直接修改状态或伪造名次、血量与冷却。
use super::{
    Frame, Game, Pad, Rules, Session, View, arena,
    blueprint::Spec,
    hud::{self, Field},
    hud_meter,
};
use uuid::Uuid;

fn level(genre: u8) -> Spec {
    Spec {
        title: "实时数据".into(),
        genre,
        view: View::Top,
        seed: 7,
        difficulty: 1,
        length: 2,
        parameters: Default::default(),
        chapters: vec![],
    }
}

fn start(spec: &Spec) -> (Game, Session) {
    let game = spec
        .game(Uuid::from_u128(101), Uuid::from_u128(102))
        .unwrap();
    let session = game.clone().start(Uuid::from_u128(103)).unwrap();
    (game, session)
}

fn resume(game: &Game, session: &Session) -> Session {
    let raw = session.save().unwrap();
    let restored = game.clone().resume(session.cursor().run, &raw).unwrap();
    assert_eq!(restored.cursor(), session.cursor());
    assert_eq!(restored.save().unwrap(), raw);
    restored
}

fn compare_fields(a: &Session, b: &Session, spec: &Spec, fields: &[Field]) {
    for &field in fields {
        assert_eq!(field.value(a, 0), field.value(b, 0), "{field:?}");
        for locale in 0..7 {
            let value = field.read(a, spec, 0, locale).expect("当前关支持该字段");
            assert!(!value.trim().is_empty(), "{field:?} {locale}");
            assert_eq!(Some(value), field.read(b, spec, 0, locale));
        }
        assert_eq!(
            field.read(a, spec, 0, usize::MAX),
            field.read(a, spec, 0, 0)
        );
    }
}

#[test]
fn selecting_a_car_is_replayed_once_before_the_clock_and_does_not_replace_a_city() {
    use super::{Action, road, Request};
    let mut speeds = vec![];
    for slot in 0..3 {
        let spec = level(19);
        let (game, mut s) = start(&spec);
        assert_eq!(s.commands(), vec!["均衡车", "竞速车", "稳控车", "锦标赛"]);
        assert!(!s.control(Pad::default()).unwrap());
        assert!(s.control(Pad { press: Some(slot), ..Default::default() }).unwrap());
        assert_eq!(s.commands()[0], "油门");
        assert_eq!(Field::Speed.value(&s, 0), Some(0));
        let mut resumed = game.clone().resume(s.cursor().run, &s.save().unwrap()).unwrap();
        for _ in 0..12 {
            let pad = Pad { held: [true,false,false,false], ..Default::default() };
            assert!(s.control(pad.clone()).unwrap() && resumed.control(pad).unwrap());
        }
        assert_eq!(s.save().unwrap(), resumed.save().unwrap());
        let Frame::Road(frame) = resumed.frame() else { panic!() };
        speeds.push(frame.speed);
        let again = Request { expected: resumed.cursor(), action: Action::Road(road::Action::RacePhysics {driver: 0}) };
        assert!(resumed.advance(&again).is_err());
        assert_eq!(s.save().unwrap(), resumed.save().unwrap());
    }
    assert!(speeds[1] > speeds[0] && speeds[0] > speeds[2], "{speeds:?}");
    assert_eq!(start(&level(3)).1.commands()[0], "前进");
}

#[test]
fn racing_rank_gates_and_rules_follow_real_fixed_steps_and_replay() {
    let spec = level(19);
    let (game, mut session) = start(&spec);
    for field in [Field::Rank, Field::Gates] {
        assert!(field.accepts(&spec));
        assert!(field.numeric());
    }
    assert_eq!(Field::Rank.value(&session, 0), Some(1));
    assert_eq!(Field::Rank.read(&session, &spec, 0, 1).unwrap(), "名次 1/4");
    assert_eq!(Field::Gates.value(&session, 0), Some(0));
    assert_eq!(
        Field::Gates.read(&session, &spec, 0, 1).unwrap(),
        "本圈检查点 0/4"
    );
    assert_eq!(
        hud_meter::read(Field::Gates, &session, &spec, 0),
        Some((0, 4))
    );
    assert!(!hud_meter::supports(Field::Rank));

    let ui = hud::UiProgram {
        fields: vec![Field::Rank, Field::Gates],
        rules: vec![hud::conditions::Rule {
            id: "gate".into(),
            field: Field::Gates,
            op: hud::conditions::Op::Ge,
            value: 1,
            requires: String::new(),
            text: "通过检查点".into(),
        }],
        ..Default::default()
    };
    ui.check(&spec).unwrap();
    assert!(!ui.trace(&session, 0)[0]);
    // 真实手柄油门由驾驶规则推进，并在首个实际过门后停止。
    for _ in 0..180 {
        if Field::Gates.value(&session, 0).unwrap() >= 1 {
            break;
        }
        assert!(
            session
                .control(Pad {
                    held: [true, false, false, false],
                    ..Default::default()
                })
                .unwrap()
        );
    }
    let (Rules::Road(track), Frame::Road(road)) = session.active() else {
        panic!("应为赛道")
    };
    assert_eq!(track.checkpoints.len(), 4);
    assert_eq!(road.next_gate, 1, "应真实经过首门");
    let (rank, total) = road.standings().unwrap();
    assert_eq!(total, 4);
    assert!((1..=4).contains(&rank));
    assert_eq!(Field::Rank.value(&session, 0), Some(rank as u32));
    assert_eq!(Field::Gates.value(&session, 0), Some(1));
    assert_eq!(
        hud_meter::read(Field::Gates, &session, &spec, 0),
        Some((1, 4))
    );
    assert!(ui.trace(&session, 0)[0]);
    let restored = resume(&game, &session);
    compare_fields(&session, &restored, &spec, &[Field::Rank, Field::Gates]);
    assert_eq!(ui.trace(&session, 0), ui.trace(&restored, 0));
    assert_eq!(
        hud_meter::read(Field::Gates, &restored, &spec, 0),
        Some((1, 4))
    );
}

#[test]
fn squad_counts_and_shot_cooldown_use_committed_state_and_replay() {
    let mut spec = level(11);
    spec.parameters.squad = Some(3);
    spec.parameters.cooldown = Some(60);
    spec.parameters.enemy_health = Some(500);
    spec.parameters.damage = Some(1);
    let (game, mut session) = start(&spec);
    for field in [Field::Allies, Field::Hostiles, Field::ReadyIn] {
        assert!(field.accepts(&spec));
        assert!(field.numeric());
    }
    assert_eq!(Field::Allies.value(&session, 0), Some(2));
    assert_eq!(Field::Hostiles.value(&session, 0), Some(2));
    assert_eq!(Field::ReadyIn.value(&session, 0), Some(0));
    let ui = hud::UiProgram {
        fields: vec![Field::Allies, Field::Hostiles, Field::ReadyIn],
        rules: vec![hud::conditions::Rule {
            id: "party".into(),
            field: Field::Allies,
            op: hud::conditions::Op::Eq,
            value: 2,
            requires: String::new(),
            text: "队友就位".into(),
        }],
        ..Default::default()
    };
    ui.check(&spec).unwrap();
    assert!(ui.trace(&session, 0)[0]);
    // 通过真实移动和射击进入冷却；不指定敌人生命或伪造计时器。
    for _ in 0..120 {
        if Field::ReadyIn.value(&session, 0).unwrap() > 0 {
            break;
        }
        assert!(
            session
                .control(Pad {
                    axis: [1000, 0],
                    held: [true, false, false, false],
                    ..Default::default()
                })
                .unwrap()
        );
    }
    let (Rules::Arena(rule), Frame::Arena(frame)) = session.active() else {
        panic!("应为战场")
    };
    let lead = rule
        .actors
        .iter()
        .find(|a| matches!(a.role, arena::Role::Player { slot: 0 }))
        .unwrap();
    let remaining = frame.bodies[&lead.id].ready.saturating_sub(frame.tick);
    assert!(
        remaining > 0 && remaining <= 60,
        "必须观察到真实发射后的冷却"
    );
    assert_eq!(Field::ReadyIn.value(&session, 0), Some(remaining));
    for (field, allies) in [(Field::Allies, true), (Field::Hostiles, false)] {
        let actual = rule
            .actors
            .iter()
            .filter(|a| {
                a.id != lead.id
                    && (a.team == lead.team) == allies
                    && frame.bodies.get(&a.id).is_some_and(|body| body.hp > 0)
            })
            .count();
        assert_eq!(field.value(&session, 0), Some(actual as u32));
    }
    let restored = resume(&game, &session);
    compare_fields(
        &session,
        &restored,
        &spec,
        &[Field::Allies, Field::Hostiles, Field::ReadyIn],
    );
    assert_eq!(ui.trace(&session, 0), ui.trace(&restored, 0));
}

#[test]
fn incompatible_cross_chapter_bindings_are_rejected() {
    let mut mixed = level(19);
    let mut next = level(11);
    next.parameters.squad = Some(3);
    mixed.chapters.push(next);
    let (_, session) = start(&mixed);
    for field in [
        Field::Rank,
        Field::Gates,
        Field::Allies,
        Field::Hostiles,
        Field::ReadyIn,
    ] {
        assert!(!field.accepts(&mixed), "跨类型整作不应接受 {field:?}");
        let ui = hud::UiProgram {
            fields: vec![field],
            ..Default::default()
        };
        assert_eq!(ui.check(&mixed), Err("PLAY_UI_BINDING"));
    }
    for field in [Field::Allies, Field::Hostiles, Field::ReadyIn] {
        assert_eq!(field.value(&session, 0), None);
        assert_eq!(field.read(&session, &mixed, 0, 1), None);
    }
}

// 整作确认、追加关卡和局部改参都只能在新回执引入三人编队，旧档必须按原策略回读。
#[test]
fn escort_is_bound_to_authoring_receipts_and_the_entire_story_replay() {
    use super::{
        Save,
        blueprint::{ReceiptSchema as Schema, append, structure_edit as edit, ui_edit},
        bytes, digest,
    };
    use sha2::{Digest, Sha256};
    let prior = level(5);
    let mut added = level(11);
    added.title = "远行".into();
    added.parameters.squad = Some(3);
    let req = format!(
        "追加关卡：三人护卫{}{}{}1",
        append::PRIOR,
        serde_json::to_string(&prior).unwrap(),
        append::MARK
    );
    let reply = serde_json::json!({"chapter":added}).to_string();
    let version = Schema::identify(&append::schema(false)).unwrap();
    let proposal = append::resolve(&req, &reply, version).unwrap();
    let earlier = |op: &str, task: &str| {
        let text = task
            .strip_suffix("仅11另可squad=3（三人护卫编队）。仅11可squad=4（前卫+医师）。")
            .unwrap();
        Schema::identify(&format!(
            "sha256:{:x}",
            Sha256::digest(format!("{op}\n{text}"))
        ))
        .unwrap()
    };
    let legacy = earlier("gg-play-append/1", append::instructions(false));
    assert!(append::resolve(&req, &reply, legacy).is_err());
    let (game, session) = start(&proposal);
    let mut save: Save = serde_json::from_slice(&session.save().unwrap()).unwrap();
    assert_eq!(save.replay.squad_ai, Some(4));
    for version in [None, Some(2), Some(3)] {
        save.replay.squad_ai = version;
        save.checksum = digest(&save.replay).unwrap();
        assert!(
            game.clone()
                .resume(session.cursor().run, &bytes(&save).unwrap())
                .is_err()
        );
    }
    let prompt = ui_edit::bind(
        "设置单关数值：第一关改用三人护卫",
        &level(11),
        ui_edit::Draft {
            revision: 0,
            joint: true,
            definition: None,
        },
        1,
    );
    let data = r#"{"source":1,"parameters":{"squad":3}}"#;
    let current = Schema::identify(&edit::schema(edit::Mode::Numbers)).unwrap();
    // 同一份 v11 作者指令仍可用三人护卫，但不能通过旧任务授予新职业，追加与改参一致。
    let v11 = |op: &str, task: &str| {
        let text = task.strip_suffix("仅11可squad=4（前卫+医师）。").unwrap();
        Schema::identify(&format!("sha256:{:x}", Sha256::digest(format!("{op}\n{text}")))).unwrap()
    };
    let old_edit = v11("gg-play-structure/1", edit::instructions(edit::Mode::Numbers));
    assert!(edit::resolve(&prompt, data, old_edit).is_ok());
    assert!(edit::resolve(&prompt, &data.replace('3',"4"), old_edit).is_err());
    assert!(edit::resolve(&prompt, &data.replace('3',"4"), current).is_err());
    let roles_prompt = prompt.replace("三人护卫", "前卫与医师");
    assert!(edit::resolve(&roles_prompt, &data.replace('3',"4"), current).is_ok());
    assert!(edit::resolve(&roles_prompt, &data.replace('3',"4"), old_edit).is_err());
    let old_append = v11("gg-play-append/1", append::instructions(false));
    assert!(append::resolve(&req, &reply, old_append).is_ok());
    let mut roles = added.clone();
    roles.parameters.squad = Some(4);
    let roles_reply = serde_json::json!({"chapter":roles}).to_string();
    assert!(append::resolve(&req, &roles_reply, old_append).is_err());
    let new_append = Schema::identify(&append::schema(false)).unwrap();
    assert!(append::resolve(&req, &roles_reply, new_append).is_ok());
    let old = earlier(
        "gg-play-structure/1",
        edit::instructions(edit::Mode::Numbers),
    );
    assert!(edit::resolve(&prompt, data, old).is_err());
    assert_eq!(
        edit::resolve(&prompt, data, current)
            .unwrap()
            .0
            .parameters
            .squad,
        Some(3)
    );
    let tactical = prompt.replace("三人护卫", "协同包抄");
    assert!(edit::resolve(&tactical, &data.replace("3", "2"), old).is_ok());
}
