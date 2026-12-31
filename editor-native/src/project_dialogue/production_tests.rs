//! 对话方案到可编译玩法的生产链回归；不调用模型，不读写用户工程。
use super::*;
use crate::project_dialogue::Record;
use serde_json::json;
use uuid::Uuid;

fn item(decisions: &[&str]) -> Item {
    let project = Uuid::new_v4();
    let conversation = Uuid::new_v4();
    let plan = json!({
        "schema": "gg-project-dialogue-reply/1", "kind": "plan",
        "text": "敌人先警戒再追击，保留手调巡逻路线。",
        "stages": [
            {"key":"s","title":"调整敌人行为","summary":"发现玩家后先警告，继续开火才追击。","dependsOn":[]},
            {"key":"t","title":"生成训练关","summary":"生成可试玩的原创关卡并保留路线。","dependsOn":["s"]}
        ]
    });
    let record = Record {
        request: Uuid::new_v4(),
        session: conversation,
        hash: pair::hash(&plan),
        user: "制作一个横屏 3D FPS 训练关".into(),
        answer: pair::visible(&plan),
        delivery: Some(plan),
        context: vec![],
        decision: true,
    };
    let mut recent = vec![record];
    for text in decisions {
        let answer = json!({"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"已确认"});
        recent.push(Record {
            request: Uuid::new_v4(),
            session: conversation,
            hash: pair::hash(&answer),
            user: (*text).into(),
            answer: pair::visible(&answer),
            delivery: Some(answer),
            context: vec![],
            decision: true,
        });
    }
    Item {
        project,
        conversation,
        name: "砂城暗影".into(),
        shell: false,
        version: 0,
        modified: 0,
        draft: String::new(),
        first: "做一个横屏 3D FPS 训练关，敌人会巡逻和追击".into(),
        queue: vec![],
        recent,
        pair: Default::default(),
    }
}

#[test]
fn confirmed_plan_compiles_and_reopens_as_a_candidate() {
    let i = item(&["使用手枪", "改为步枪"]);
    let message = game_prompt(&i).unwrap();
    assert!(message.contains("敌人先警戒再追击"));
    assert!(message.contains("改为步枪"));
    assert!(message.contains("使用手枪"));
    let root = std::env::temp_dir().join(format!("gamegen-dialogue-{}", Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    preflight(&root, i.project, &message).unwrap();
    let spec = crate::gameplay::blueprint::parse(
        r#"{"title":"砂城暗影","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2}"#,
    ).unwrap();
    let game = spec.game(Uuid::new_v4(), Uuid::new_v4()).unwrap();
    let session = game.start(Uuid::new_v4()).unwrap();
    let saved = session.save().unwrap();
    let encoded = serde_json::to_string(&spec).unwrap();
    let reopened = crate::gameplay::blueprint::parse(&encoded).unwrap();
    assert_eq!(reopened, spec);
    let replay = reopened.game(Uuid::new_v4(), Uuid::new_v4()).unwrap().start(Uuid::new_v4()).unwrap();
    assert_ne!(replay.save().unwrap(), saved);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn discussion_only_cannot_create_a_playable_prompt() {
    let mut i = item(&[]);
    i.recent.clear();
    let answer = json!({"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"只讨论，不生成"});
    i.recent.push(Record {
        request: Uuid::new_v4(), session: i.conversation, hash: pair::hash(&answer),
        user: "先聊聊思路".into(), answer: pair::visible(&answer), delivery: Some(answer),
        context: vec![], decision: true,
    });
    assert!(game_prompt(&i).is_none());
    assert!(prompt(&i).is_none());
}

#[test]
fn model_reply_cannot_smuggle_script_or_unknown_fields() {
    for raw in [
        r#"{"title":"砂城暗影","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2,"script":"alert(1)"}"#,
        r#"{"title":"砂城暗影","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2,"parameters":{"stamina":400}}"#,
        r#"{"title":"砂城暗影","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2,"chapters":[]}"#,
    ] {
        assert!(crate::gameplay::blueprint::parse(raw).is_err(), "{raw}");
    }
    assert_eq!(
        crate::gameplay::blueprint::ReceiptSchema::identify(&crate::gameplay::blueprint::schema()),
        Some(crate::gameplay::blueprint::ReceiptSchema::Current)
    );
}