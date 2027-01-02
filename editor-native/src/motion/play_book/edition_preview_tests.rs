#![cfg(any(target_os = "linux", target_os = "android"))]
//! 已采用版本之后的候选必须绑定当前版本与界面修订，不能覆盖玩家进度。
use super::*;
use crate::{
    gameplay::{Pad, View, hud::UiProgram},
    motion_snapshot::resume_tests::TempRoot,
};

fn spec() -> Spec {
    Spec {
        title: "风谷".into(),
        parameters: Default::default(),
        chapters: vec![],
        genre: 5,
        view: View::Side,
        seed: 7,
        difficulty: 2,
        length: 3,
    }
}

fn setup() -> (TempRoot, Uuid, Book, Uuid, UiProgram, Vec<u8>) {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let mut book = Book::open(&root.0, project, "main").unwrap();
    let original = Uuid::new_v4();
    book.adopt(0, "固定来源", original, spec()).unwrap();
    let ui = UiProgram {
        title: "正式界面".into(),
        ..Default::default()
    };
    book.adopt_ui(1, 0, Uuid::new_v4(), Some(ui.clone()))
        .unwrap();
    assert_eq!(book.read_ui().unwrap(), (1, Some(ui.clone())));
    let mut session = book.resume().unwrap();
    assert!(session.control(Pad::default()).unwrap());
    book.checkpoint(&session).unwrap();
    let progress = session.save().unwrap();
    (root, project, book, original, ui, progress)
}

fn next(ui: UiProgram) -> AuthorPreview {
    let id = Uuid::new_v4();
    let mut changed = spec();
    changed.difficulty = 3;
    AuthorPreview {
        source: "固定来源".into(),
        proposal: id,
        origin: id,
        spec: changed,
        // 联合候选的协议修订固定为零；正式 UI 基准由存储层单独锁存。
        ui: Some(Draft {
            joint: true,
            revision: 0,
            definition: Some(ui),
        }),
    }
}

#[test]
fn adopted_v1_can_save_reopen_joint_candidate_without_changing_edition_or_progress() {
    let (root, project, book, original, ui, progress) = setup();
    let draft = next(ui.clone());
    book.save_author_preview(None, draft.clone()).unwrap();
    let restored = book
        .author_preview(draft.origin, &draft.source)
        .unwrap()
        .unwrap();
    assert!(restored == draft);
    assert_eq!(book.current().unwrap().proposal, original);
    assert_eq!(book.current().unwrap().spec, spec());
    assert_eq!(book.read_ui().unwrap(), (1, Some(ui.clone())));
    assert_eq!(book.resume().unwrap().save().unwrap(), progress);
    drop(book);
    let reopened = Book::open(&root.0, project, "main").unwrap();
    assert!(
        reopened
            .author_preview(draft.origin, &draft.source)
            .unwrap()
            .as_ref()
            == Some(&draft)
    );
    assert_eq!(reopened.current().unwrap().version, 1);
    assert_eq!(reopened.read_ui().unwrap(), (1, Some(ui)));
    assert_eq!(reopened.resume().unwrap().save().unwrap(), progress);
}

#[test]
fn mismatched_revision_source_and_published_proposal_cannot_create_a_draft() {
    let (_root, _project, book, original, ui, progress) = setup();
    let valid = next(ui);
    for revision in [1, 2] {
        let mut bad = valid.clone();
        bad.ui.as_mut().unwrap().revision = revision;
        assert!(book.save_author_preview(None, bad).is_err());
    }
    let mut wrong_source = valid.clone();
    wrong_source.source = "另一来源".into();
    assert!(book.save_author_preview(None, wrong_source).is_err());
    let mut published_id = valid.clone();
    published_id.proposal = original;
    published_id.origin = original;
    assert!(book.save_author_preview(None, published_id).is_err());
    assert!(
        book.author_preview(valid.origin, &valid.source)
            .unwrap()
            .is_none()
    );
    assert_eq!(book.current().unwrap().proposal, original);
    assert_eq!(book.resume().unwrap().save().unwrap(), progress);
}

#[test]
fn advancing_ui_revision_invalidates_an_older_candidate_without_touching_progress() {
    let (_root, _project, mut book, original, ui, progress) = setup();
    let draft = next(ui.clone());
    book.save_author_preview(None, draft.clone()).unwrap();
    let mut newer_ui = ui;
    newer_ui.title = "第二版界面".into();
    book.adopt_ui(1, 1, Uuid::new_v4(), Some(newer_ui.clone()))
        .unwrap();
    assert_eq!(book.read_ui().unwrap(), (2, Some(newer_ui)));
    assert!(matches!(
        book.author_preview(draft.origin, &draft.source),
        Ok(None) | Err(STALE)
    ));
    assert!(book.save_author_preview(None, draft).is_err());
    assert_eq!(book.current().unwrap().proposal, original);
    assert_eq!(book.resume().unwrap().save().unwrap(), progress);
}

#[test]
fn publishing_v2_hides_old_draft_and_rejects_v1_writer() {
    let (root, project, mut book, original, ui, progress) = setup();
    let stale = Book::open(&root.0, project, "main").unwrap();
    let draft = next(ui.clone());
    book.save_author_preview(None, draft.clone()).unwrap();
    assert_eq!(book.resume().unwrap().save().unwrap(), progress);
    book.adopt_with_ui(
        1,
        &draft.source,
        draft.proposal,
        draft.spec.clone(),
        ui.clone(),
    )
    .unwrap();
    assert_eq!(book.current().unwrap().version, 2);
    assert_eq!(book.current().unwrap().proposal, draft.proposal);
    assert!(matches!(
        book.author_preview(draft.origin, &draft.source),
        Ok(None) | Err(STALE)
    ));
    let mut older = draft.clone();
    older.proposal = Uuid::new_v4();
    assert!(
        stale
            .save_author_preview(Some(draft.proposal), older)
            .is_err()
    );
    let reopened = Book::open(&root.0, project, "main").unwrap();
    assert_eq!(reopened.current().unwrap().version, 2);
    assert_eq!(reopened.current().unwrap().spec, draft.spec);
    assert_eq!(reopened.read_ui().unwrap(), (1, Some(ui)));
    assert!(matches!(
        reopened.author_preview(draft.origin, &draft.source),
        Ok(None) | Err(STALE)
    ));
    assert_ne!(original, reopened.current().unwrap().proposal);
}
