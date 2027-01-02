#![cfg(any(target_os = "linux", target_os = "android"))]
//! 试玩候选、正式采用簿与玩家进度是不同槽位。
use super::*;
use crate::{
    gameplay::{View, hud::UiProgram},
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

fn candidate() -> AuthorPreview {
    let id = Uuid::new_v4();
    AuthorPreview {
        source: "冻结场景来源".into(),
        proposal: id,
        origin: id,
        spec: spec(),
        ui: Some(Draft {
            joint: true,
            revision: 0,
            definition: Some(UiProgram {
                title: "风谷界面".into(),
                ..Default::default()
            }),
        }),
    }
}

fn read(book: &Book, item: &AuthorPreview) -> Option<AuthorPreview> {
    book.author_preview(item.origin, &item.source).unwrap()
}

#[test]
fn first_candidate_and_joint_ui_survive_close_and_reopen() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let original = candidate();
    let book = Book::open(&root.0, project, "main").unwrap();
    assert!(read(&book, &original).is_none());
    book.save_author_preview(None, original.clone()).unwrap();
    assert!(book.current().is_none());
    assert!(read(&book, &original).as_ref() == Some(&original));
    // 同一原号补确认与普通讨论本身不应重置本地槽。
    book.save_author_preview(None, original.clone()).unwrap();
    drop(book);
    let reopened = Book::open(&root.0, project, "main").unwrap();
    let restored = read(&reopened, &original).unwrap();
    assert!(restored == original);
    let ui = restored.ui.as_ref().unwrap();
    assert!(ui.joint);
    assert_eq!(ui.revision, 0);
    assert_eq!(ui.definition.as_ref().unwrap().title, "风谷界面");
    assert!(reopened.current().is_none());
}

#[test]
fn edited_candidate_keeps_origin_and_rejects_old_writers() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let writer = Book::open(&root.0, project, "main").unwrap();
    let stale = Book::open(&root.0, project, "main").unwrap();
    let original = candidate();
    writer.save_author_preview(None, original.clone()).unwrap();
    let mut newer = original.clone();
    newer.proposal = Uuid::new_v4();
    newer.origin = newer.proposal;
    newer.spec.difficulty = 4;
    writer
        .save_author_preview(Some(original.proposal), newer.clone())
        .unwrap();
    newer.origin = original.origin;
    assert!(read(&writer, &original).as_ref() == Some(&newer));
    assert_eq!(
        writer.preview_links().unwrap(),
        vec![(newer.proposal, original.origin)]
    );
    assert!(read(&writer, &newer).as_ref() == Some(&newer));
    assert!(
        writer
            .author_preview(newer.proposal, &newer.source)
            .unwrap()
            .is_none()
    );

    let mut conflicting = original.clone();
    conflicting.proposal = Uuid::new_v4();
    conflicting.spec.length = 4;
    assert_eq!(
        stale.save_author_preview(Some(original.proposal), conflicting),
        Err(STALE)
    );
    assert_eq!(
        stale.save_author_preview(None, original.clone()),
        Err(CONFLICT)
    );
    let reopened = Book::open(&root.0, project, "main").unwrap();
    assert!(read(&reopened, &original).as_ref() == Some(&newer));
    assert_eq!(
        read(&reopened, &original)
            .unwrap()
            .ui
            .unwrap()
            .definition
            .unwrap()
            .title,
        "风谷界面"
    );
}

#[test]
fn source_project_and_branch_are_separate_and_wrong_source_cannot_overwrite() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let author = Book::open(&root.0, project, "main").unwrap();
    let original = candidate();
    author.save_author_preview(None, original.clone()).unwrap();
    assert!(
        author
            .author_preview(original.origin, "不同来源")
            .unwrap()
            .is_none()
    );
    assert!(
        author
            .author_preview(Uuid::new_v4(), &original.source)
            .unwrap()
            .is_none()
    );
    let mut altered = original.clone();
    altered.source = "不同来源".into();
    altered.proposal = Uuid::new_v4();
    assert_eq!(
        author.save_author_preview(Some(original.proposal), altered),
        Err(STALE)
    );
    for (other_project, branch) in [(project, "other"), (Uuid::new_v4(), "main")] {
        let other = Book::open(&root.0, other_project, branch).unwrap();
        assert!(read(&other, &original).is_none());
    }
    assert!(read(&author, &original).as_ref() == Some(&original));
}

#[test]
fn adopting_joint_candidate_never_revives_preview_or_allows_stale_write() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let mut book = Book::open(&root.0, project, "main").unwrap();
    let stale = Book::open(&root.0, project, "main").unwrap();
    let original = candidate();
    book.save_author_preview(None, original.clone()).unwrap();
    let ui = original.ui.as_ref().unwrap().definition.clone().unwrap();
    book.adopt_with_ui(
        0,
        &original.source,
        original.proposal,
        original.spec.clone(),
        ui.clone(),
    )
    .unwrap();
    assert_eq!(book.current().unwrap().spec, original.spec);
    assert_eq!(book.read_ui().unwrap(), (1, Some(ui)));
    assert!(read(&book, &original).is_none());
    assert_eq!(
        stale.save_author_preview(None, original.clone()),
        Err(STALE)
    );
    assert!(matches!(
        stale.author_preview(original.origin, &original.source),
        Err(STALE)
    ));
    let reopened = Book::open(&root.0, project, "main").unwrap();
    assert!(read(&reopened, &original).is_none());
    assert_eq!(reopened.current().unwrap().version, 1);
    assert_eq!(reopened.read_ui().unwrap().1.unwrap().title, "风谷界面");
}

#[test]
fn invalid_candidate_and_non_joint_ui_leave_previous_slot_intact() {
    let root = TempRoot::new();
    let book = Book::open(&root.0, Uuid::new_v4(), "main").unwrap();
    let original = candidate();
    book.save_author_preview(None, original.clone()).unwrap();
    for variation in 0..4 {
        let mut bad = original.clone();
        bad.proposal = Uuid::new_v4();
        match variation {
            0 => bad.spec.difficulty = 0,
            1 => bad.source.clear(),
            2 => bad.ui.as_mut().unwrap().joint = false,
            _ => bad.ui.as_mut().unwrap().revision = 1,
        }
        assert!(
            book.save_author_preview(Some(original.proposal), bad)
                .is_err()
        );
        assert!(read(&book, &original).as_ref() == Some(&original));
    }
}

#[test]
fn interrupted_history_keeps_last_confirmed_preview_across_retries() {
    let root = TempRoot::new();
    let project = Uuid::new_v4();
    let writer = Book::open(&root.0, project, "main").unwrap();
    let committed = candidate();
    writer.save_author_preview(None, committed.clone()).unwrap();
    let abandoned = candidate();
    writer
        .stage_author_preview(Some(committed.origin), None, abandoned.clone())
        .unwrap();
    drop(writer);
    let book = Book::open(&root.0, project, "main").unwrap();
    // 模拟历史写入前进程退出，下一次制作仍以原对话为准。
    assert!(read(&book, &committed).as_ref() == Some(&committed));
    let latest = candidate();
    book.stage_author_preview(Some(committed.origin), None, latest.clone())
        .unwrap();
    assert!(read(&book, &committed).as_ref() == Some(&committed));
    assert!(read(&book, &abandoned).is_none());
    assert!(read(&book, &latest).as_ref() == Some(&latest));
    assert_eq!(
        book.preview_links().unwrap(),
        vec![
            (latest.proposal, latest.origin),
            (committed.proposal, committed.origin)
        ]
    );
    assert!(book.current().is_none());
}
