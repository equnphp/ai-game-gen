use super::*;
use std::collections::HashMap;

fn fixture() -> (Draft, Vec<Value>, Vec<Value>, HashMap<String, Value>) {
    let scope = Scope {
        project: "11111111-1111-4111-8111-111111111111".into(),
        branch: "22222222-2222-4222-8222-222222222222".into(),
        draft: "33333333-3333-4333-8333-333333333333".into(),
    };
    let mut draft = Draft::new("r1".into());
    // 宽高均跨越区块边界，避免只覆盖单块读取。
    let mut rows = vec![".".repeat(40); 40];
    rows[0].replace_range(0..1, "S");
    rows[39].replace_range(39..40, "E");
    rows[33].replace_range(33..34, "#");
    draft.source = rows.join("\n");
    let ops = super::super::operations(&scope, &draft).unwrap();
    let mut documents = Vec::new();
    let mut actual = HashMap::new();
    for (i, op) in ops.iter().enumerate() {
        let id = op["documentId"].as_str().unwrap().to_owned();
        let version = format!("version-{i}");
        let hash = format!("sha256:{i:064x}");
        documents.push(json!({"id":id,"versionId":version,"contentHash":hash}));
        actual.insert(
            id.clone(),
            json!({"documentId":id,"revision":"r2","schemaVersion":1,
            "kind":op["documentKind"],"versionId":version,"contentHash":hash,"body":op["body"]}),
        );
    }
    (draft, ops, documents, actual)
}

#[test]
fn decode_reads_all_chunks_from_matching_documents() {
    let (draft, ops, documents, actual) = fixture();
    assert_eq!(
        ops.iter()
            .filter(|op| op["documentKind"] == "map.chunk")
            .count(),
        4
    );
    let cells = decode(&draft, &ops, &documents, "r2", |id| Ok(actual[id].clone())).unwrap();
    assert_eq!(cells.len(), 1600);
    assert_eq!(cells[0], 1);
    assert_eq!(cells[33 * 40 + 33], 0);
    assert_eq!(cells[39 * 40 + 39], 1);
}

#[test]
fn decode_rejects_mismatched_version_hash_revision_and_body() {
    let (draft, ops, documents, actual) = fixture();
    let id = ops[0]["documentId"].as_str().unwrap();
    for field in [
        "versionId",
        "contentHash",
        "revision",
        "body",
        "documentId",
        "kind",
        "schemaVersion",
    ] {
        let mut altered = actual.clone();
        altered.get_mut(id).unwrap()[field] = json!("wrong");
        assert_eq!(
            decode(&draft, &ops, &documents, "r2", |key| Ok(
                altered[key].clone()
            ))
            .err()
            .as_deref(),
            Some(MISMATCH),
            "{field}"
        );
    }
    let mut altered = documents.clone();
    altered[0]["contentHash"] = json!("wrong");
    assert_eq!(
        decode(&draft, &ops, &altered, "r2", |key| Ok(actual[key].clone()))
            .err()
            .as_deref(),
        Some(MISMATCH)
    );
}

#[test]
fn decode_rejects_missing_chunk_and_missing_document() {
    let (draft, mut ops, documents, actual) = fixture();
    let missing_id = ops[0]["documentId"].as_str().unwrap().to_owned();
    let missing_docs: Vec<_> = documents
        .iter()
        .filter(|row| row["id"] != missing_id)
        .cloned()
        .collect();
    assert_eq!(
        decode(&draft, &ops, &missing_docs, "r2", |key| Ok(
            actual[key].clone()
        ))
        .err()
        .as_deref(),
        Some(MISMATCH)
    );
    ops.remove(0);
    assert_eq!(
        decode(
            &draft,
            &ops,
            &documents,
            "r2",
            |key| Ok(actual[key].clone())
        )
        .err()
        .as_deref(),
        Some(MISMATCH)
    );
    assert_eq!(
        decode(
            &draft,
            &ops,
            &documents,
            "r2",
            |_| Err("READ_FAILED".into())
        )
        .err()
        .as_deref(),
        Some("READ_FAILED")
    );
}
