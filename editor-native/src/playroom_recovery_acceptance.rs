//! 本机模板恢复只接受同一工程范围；普通方案讨论不能吞掉未采用的候选。
use super::*;
use crate::project_dialogue::{self, pair};
use serde_json::json;

fn fixture() -> (project_dialogue::Item, Uuid, String, (Uuid, Uuid)) {
    let project = Uuid::from_u128(1001);
    let branch = Uuid::from_u128(1002);
    let mut template =
        crate::window::phone_dialogue::template::build(project, "跳跃", 5, AuthoringMode::Flat, 1)
            .unwrap();
    template.branch = Some(branch);
    let roots = (template.intent.settings, template.intent.scene);
    let item = project_dialogue::Item {
        project,
        conversation: Uuid::from_u128(1003),
        name: "模板工程".into(),
        shell: false,
        version: 1,
        modified: 0,
        draft: String::new(),
        first: "制作跳跃游戏".into(),
        queue: vec![],
        recent: vec![],
        pair: pair::State {
            template: Some(template),
            ..Default::default()
        },
    };
    (item, project, branch.to_string(), roots)
}

fn recover(
    item: &project_dialogue::Item,
    project: Uuid,
    branch: &str,
    source: &str,
    roots: Option<(Uuid, Uuid)>,
    head: &str,
    has_edition: bool,
) -> Option<Candidate> {
    Candidate::recover_local(item, project, branch, source, roots, head, has_edition)
}

fn discussion(conversation: Uuid) -> project_dialogue::Record {
    let answer =
        json!({"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"先讨论"});
    project_dialogue::Record {
        request: Uuid::from_u128(1010),
        session: conversation,
        hash: pair::hash(&answer),
        user: "我们先讨论关卡".into(),
        answer: "先讨论".into(),
        delivery: Some(answer),
        context: vec![],
        decision: true,
    }
}

fn pending(project: Uuid, conversation: Uuid) -> pair::Plan {
    // 构造未对账的计划标记，不触发任何模型或网络请求。
    serde_json::from_value(json!({
        "project":project,"conversation":conversation,"version":1,
        "offer":{"schema":"gg-project-dialogue-android/1","offerId":Uuid::from_u128(1101),
            "challenge":Uuid::from_u128(1102),"peerId":Uuid::from_u128(1103),
            "model":"fixture","taskHash":"fixture","replySchemaHash":"fixture",
            "expiresAtUnixMs":1},
        "request":Uuid::from_u128(1104),"call":Uuid::from_u128(1105),"previous":null,
        "first":false,"answering":false,"included":false,"earlier":false,
        "wire":{},"basis":{},"plan":{},"grant":Uuid::from_u128(1106)
    }))
    .unwrap()
}

#[test]
fn first_local_template_restores_the_exact_frozen_candidate() {
    let (item, project, branch, roots) = fixture();
    let template = item.pair.template.as_ref().unwrap();
    let candidate = recover(&item, project, &branch, "固定来源", Some(roots), "0", false).unwrap();
    assert_eq!(candidate.project, project);
    assert_eq!(candidate.branch, branch);
    assert_eq!(candidate.source, "固定来源");
    assert_eq!(candidate.base, 0);
    assert_eq!(candidate.proposal, template.intent.origin);
    assert_eq!(candidate.spec, template.spec);
    let ui = candidate.ui.unwrap();
    assert!(ui.joint);
    assert_eq!(ui.revision, 0);
    assert_eq!(ui.definition, Some(template.ui.clone()));
    assert!(candidate.comparison.is_none());
}

#[test]
fn ordinary_discussion_does_not_make_the_template_disappear() {
    let (mut item, project, branch, roots) = fixture();
    item.recent.push(discussion(item.conversation));
    let candidate = recover(&item, project, &branch, "固定来源", Some(roots), "0", false).unwrap();
    let template = item.pair.template.as_ref().unwrap();
    assert_eq!(candidate.proposal, template.intent.origin);
    assert_eq!(candidate.spec, template.spec);
    assert_eq!(candidate.ui.unwrap().definition, Some(template.ui.clone()));
}

#[test]
fn unfinished_request_shell_or_adopted_version_cannot_resurrect_template() {
    let (mut item, project, branch, roots) = fixture();
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "0", true).is_none());
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "1", false).is_none());
    item.shell = true;
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "0", false).is_none());
    item.shell = false;
    item.pair.pending = Some(pending(project, item.conversation));
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "0", false).is_none());
}

#[test]
fn project_branch_source_and_both_root_documents_must_match() {
    let (mut item, project, branch, roots) = fixture();
    let call = |i: &project_dialogue::Item, id, b: &str, source: &str, r| {
        recover(i, id, b, source, r, "0", false).is_none()
    };
    assert!(call(
        &item,
        Uuid::from_u128(1201),
        &branch,
        "固定来源",
        Some(roots)
    ));
    assert!(call(
        &item,
        project,
        &Uuid::from_u128(1202).to_string(),
        "固定来源",
        Some(roots)
    ));
    assert!(call(&item, project, &branch, "", Some(roots)));
    assert!(call(&item, project, &branch, "固定来源", None));
    assert!(call(
        &item,
        project,
        &branch,
        "固定来源",
        Some((Uuid::from_u128(1203), roots.1))
    ));
    assert!(call(
        &item,
        project,
        &branch,
        "固定来源",
        Some((roots.0, Uuid::from_u128(1204)))
    ));
    item.project = Uuid::from_u128(1205);
    assert!(call(&item, project, &branch, "固定来源", Some(roots)));
    item.project = project;
    item.pair.template.as_mut().unwrap().branch = None;
    assert!(call(&item, project, &branch, "固定来源", Some(roots)));
}

#[test]
fn no_local_template_cannot_fabricate_a_candidate() {
    let (mut item, project, branch, roots) = fixture();
    item.pair.template = None;
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "0", false).is_none());
}

#[test]
fn later_gameplay_candidate_blocks_resurrection_of_initial_template() {
    let (mut item, project, branch, roots) = fixture();
    item.recent.push(discussion(item.conversation));
    item.pair.latest_play = Some(Uuid::new_v4());
    assert!(recover(&item, project, &branch, "固定来源", Some(roots), "0", false).is_none());
}
