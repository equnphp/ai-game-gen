// 原生 H5 保存桥沿用设备作业库。应用 worker 串行持有 DeviceJobs 与 CoreHost。
#[path = "h5_save/effects.rs"]
mod effects;
#[path = "h5_save/execution.rs"]
mod execution;
#[path = "h5_save/journal.rs"]
mod journal;
#[path = "h5_save/sqlite.rs"]
pub(crate) mod sqlite;

use crate::{
    core_host::CoreHost,
    h5_export::{Route, Selection},
    request,
};
use journal::{Journal, only};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlite::Sqlite;
use std::{
    collections::BTreeSet,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

type Result<T> = std::result::Result<T, String>;
const PRINCIPAL: &str = "a772f58f-fcee-46ca-8ac3-404f2228c984";
const WORKSPACE: &str = "19e213fb-d005-4ca9-803d-e4ba2a7b862b";
const LABEL: &str = "GameGen native H5 export";
const PURPOSE: &str = "game_export";
const PROFILE: &str = "h5-v1";
const FIELDS: [&str; 6] = [
    "projectId",
    "branchId",
    "snapshotId",
    "headRevision",
    "manifestHash",
    "schemaCatalogHash",
];

pub struct DeviceJobs {
    journal: Journal,
    projects: PathBuf,
    instance_id: String,
}
#[derive(Clone)]
pub struct Source {
    pub project_id: String,
    pub branch_id: String,
    pub project_dir: PathBuf,
    directory: String,
    binding: String,
    generation: String,
    _directory: Arc<File>,
}
#[derive(Clone, PartialEq, Eq)]
pub enum DraftChoice {
    Committed {
        draft_set_id: Uuid,
        generation: u64,
        commit_request_ids: Vec<Uuid>,
    },
    SavedOnly {
        draft_set_id: Uuid,
        generation: u64,
        excluded_draft_ids: Vec<Uuid>,
        confirmation_id: Uuid,
    },
}
#[derive(Clone, Debug)]
pub struct Captured {
    pub handoff_id: String,
    pub snapshot: Value,
}
#[derive(Clone, Debug)]
pub struct FixedJob {
    pub job_id: String,
    pub snapshot: Value,
    pub consumer_id: String,
    binding: String,
}

pub(crate) struct CompiledBlock {
    pub(crate) digest: String,
    pub(crate) bytes: u64,
    pub(crate) purpose: &'static str,
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Disposition {
    Succeeded,
    Failed,
    Cancelled,
}
#[derive(Clone, Debug)]
pub struct JobState {
    pub job_id: String,
    pub state: String,
    pub phase: String,
    pub route_id: &'static str,
    pub recovery: String,
    pub publish_state: Option<String>,
    pub publish_evidence: Option<Value>,
}

fn need(condition: bool, code: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(code.to_owned())
    }
}
fn id() -> String {
    Uuid::new_v4().to_string()
}
fn uuid_text(value: &str) -> bool {
    Uuid::parse_str(value).is_ok_and(|uuid| {
        uuid.get_version_num() == 4
            && uuid.get_variant() == uuid::Variant::RFC4122
            && uuid.to_string() == value
    })
}
fn uuid_value(value: &Value) -> bool {
    value.as_str().is_some_and(uuid_text)
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
fn is_digest(value: &Value) -> bool {
    value
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}
fn strval(v: &Value) -> Result<&str> {
    v.as_str().ok_or_else(|| "JOB_STORE_CORRUPT".into())
}
fn decimal(s: &str) -> Result<u64> {
    s.parse::<u64>()
        .ok()
        .filter(|n| n.to_string() == s)
        .ok_or_else(|| "INVALID_MESSAGE".into())
}
fn encode(v: &Value) -> Result<String> {
    serde_json::to_string(v).map_err(|_| "JOB_STORE_ERROR".into())
}
fn decode(v: &Value) -> Result<Value> {
    serde_json::from_str(strval(v)?).map_err(|_| "JOB_STORE_CORRUPT".into())
}
fn hash_json(v: &Value) -> Result<String> {
    // 按合同规范化对象键，即使调用者启用了 serde_json 的 preserve_order 特性。
    let mut value = v.clone();
    value.sort_all_objects();
    Ok(digest(encode(&value)?.as_bytes()))
}

fn lookup(
    host: &mut CoreHost,
    project: &str,
    original_id: &str,
    operation: &str,
) -> Result<Option<Value>> {
    let value = request(
        host,
        "request.lookup",
        Some(project),
        None,
        json!({"targetRequestId":original_id}),
    )?;
    if value["status"] == "not_found" {
        return Ok(None);
    }
    let result = &value["result"];
    need(
        value["status"] == "SUCCEEDED"
            && value["op"] == operation
            && result["op"] == operation
            && result["requestId"] == original_id
            && result["ok"] == true,
        "CORE_CONTRACT_VIOLATION",
    )?;
    Ok(Some(result.clone()))
}

fn core_request(
    source: &Source,
    request_id: &str,
    operation: &str,
    revision: Option<&str>,
    params: Value,
) -> Value {
    let mut value = json!({"protocolVersion":"1.1","requestId":request_id,"op":operation,"projectId":source.project_id,"params":params});
    if let Some(rev) = revision {
        value["expectedRevision"] = json!(rev);
    }
    value
}

fn record(
    db: &Sqlite,
    handoff: &str,
    owner: &str,
    source: &Source,
    request: &Value,
    job: Option<&str>,
) -> Result<()> {
    let raw = encode(request)?.into_bytes();
    let mut fields = vec![request["requestId"].clone()];
    let sql = if let Some(job_id) = job {
        fields.push(json!(job_id));
        "INSERT INTO artifact_recovery_core_operations VALUES(?,?,NULL,?,?,?,?,?,'prepared',NULL,?,?)"
    } else {
        fields.push(json!(handoff));
        "INSERT INTO save_core_operations VALUES(?,?,?,?,?,?,?,'prepared',NULL,?,?)"
    };
    fields.extend([
        json!(owner),
        json!(source.binding),
        request["op"].clone(),
        Value::Null,
        json!(digest(&raw)),
        json!(now()),
        json!(now()),
    ]);
    db.run_blob(sql, &fields, 6, &raw)
}

struct Original {
    table: &'static str,
    state: String,
    request: Value,
    saved: Option<Value>,
}

fn original(db: &Sqlite, request_id: &str, project: &str, operation: &str) -> Result<Original> {
    let tables = ["save_core_operations", "artifact_recovery_core_operations"];
    let key = [json!(request_id)];
    let mut prior = None;
    for table in tables {
        let rows=db.query(&format!("SELECT operation,request_sha256,state,result_json FROM {table} WHERE core_request_id=?"),&key)?;
        if let Some(row) = rows.first() {
            need(prior.is_none(), "JOB_STORE_CORRUPT")?;
            prior = Some((table, row.clone()));
        }
    }
    let (table, row) = prior.ok_or("JOB_STORE_CORRUPT")?;
    let raw = db
        .read_blob(
            &format!("SELECT request_utf8 FROM {table} WHERE core_request_id=?"),
            &key,
        )?
        .ok_or("JOB_STORE_CORRUPT")?;
    let request: Value = serde_json::from_slice(&raw).map_err(|_| "JOB_STORE_CORRUPT")?;
    need(
        row[0] == operation
            && row[1] == digest(&raw)
            && request["op"] == operation
            && request["projectId"] == project
            && request["requestId"] == request_id
            && request["protocolVersion"] == "1.1"
            && encode(&request)?.as_bytes() == raw,
        "JOB_STORE_CORRUPT",
    )?;
    let saved = (!row[3].is_null()).then(|| decode(&row[3])).transpose()?;
    if let Some(reply) = saved.as_ref() {
        need(
            reply["op"] == operation
                && reply["requestId"] == request_id
                && reply["ok"].as_bool().is_some(),
            "JOB_STORE_CORRUPT",
        )?;
    }
    Ok(Original {
        table,
        state: strval(&row[2])?.into(),
        request,
        saved,
    })
}

fn core_failure(result: &Value) -> &str {
    result["error"]["code"]
        .as_str()
        .unwrap_or("CORE_CONTRACT_VIOLATION")
}

fn invoke(db: &Sqlite, host: &mut CoreHost, source: &Source, rid: &str, op: &str) -> Result<Value> {
    let Original {
        table,
        state,
        request: message,
        saved,
    } = original(db, rid, &source.project_id, op)?;
    if state == "known" {
        return saved.ok_or_else(|| "JOB_STORE_CORRUPT".into());
    }
    if state != "prepared" {
        // 当前 worker 在进行中的原 task 上同步续查。重开只在拿到设备独占写锁后查原回执。
        if let Some(result) = lookup(host, &source.project_id, rid, op)? {
            store_result(db, table, rid, "known", Some(&result))?;
            return Ok(result);
        }
    }
    store_result(db, table, rid, "submitted", None)?;
    let outcome = loop {
        match host.request(&message) {
            Err(error) if error.starts_with("CORE_RESULT_PENDING (") => continue,
            other => break other,
        }
    };
    let result = match outcome {
        Ok(result) => result,
        Err(error) => {
            store_result(db, table, rid, "unknown", None)?;
            return Err(error);
        }
    };
    need(
        result["requestId"] == rid && result["op"] == op && result["ok"].as_bool().is_some(),
        "CORE_CONTRACT_VIOLATION",
    )?;
    if result["ok"] != true
        && (matches!(core_failure(&result), "COMMIT_OUTCOME_UNKNOWN" | "IO_ERROR")
            || result["error"]["outcome"] == "submitted_unknown")
    {
        store_result(db, table, rid, "unknown", Some(&result))?;
        return Err("CORE_EFFECT_UNKNOWN".into());
    }
    store_result(db, table, rid, "known", Some(&result))?;
    Ok(result)
}

fn store_result(
    db: &Sqlite,
    table: &str,
    rid: &str,
    state: &str,
    result: Option<&Value>,
) -> Result<()> {
    let data = result.map(encode).transpose()?;
    db.run(
        &format!(
            "UPDATE {table} SET state=?,result_json=?,updated_at_ms=? WHERE core_request_id=?"
        ),
        &[json!(state), json!(data), json!(now()), json!(rid)],
    )
}

fn audit(db: &Sqlite, handoff: &str, job: &str, kind: &str, core_id: &str) -> Result<()> {
    db.run("INSERT INTO artifact_handoff_audit SELECT ?,h.handoff_id,j.origin_request_id,j.job_id,?,h.owner_id,o.owner_id,?,? FROM save_handoffs h JOIN jobs j ON j.job_id=? LEFT JOIN snapshot_owners o ON o.job_id=j.job_id AND o.owner_role='artifact_job' WHERE h.handoff_id=?",
        &[json!(id()),json!(kind),json!(encode(&json!({"coreRequestId":core_id}))?),json!(now()),json!(job),json!(handoff)])
}

fn snapshot_from(reply: &Value, source: &Source) -> Result<(Value, String)> {
    let data = &reply["data"];
    need(
        data["projectId"] == source.project_id
            && data["branchId"] == source.branch_id
            && data["manifestFormat"] == 2
            && uuid_value(&data["snapshotId"])
            && uuid_value(&data["consumerId"])
            && is_digest(&data["manifestHash"])
            && is_digest(&data["schemaCatalogHash"])
            && data["headRevision"]
                .as_str()
                .is_some_and(|rev| decimal(rev).is_ok()),
        "CORE_CONTRACT_VIOLATION",
    )?;
    let snapshot = Value::Object(
        FIELDS
            .into_iter()
            .map(|key| (key.to_owned(), data[key].clone()))
            .collect(),
    );
    Ok((snapshot, strval(&data["consumerId"])?.to_owned()))
}

impl DraftChoice {
    fn payload(&self, host: &mut CoreHost, source: &Source, expected: &str) -> Result<Value> {
        match self {
            Self::Committed {
                draft_set_id,
                generation,
                commit_request_ids,
            } => {
                need(
                    commit_request_ids.len() <= 128
                        && commit_request_ids.iter().collect::<BTreeSet<_>>().len()
                            == commit_request_ids.len()
                        && uuid_text(&draft_set_id.to_string()),
                    "DRAFT_EVIDENCE_INVALID",
                )?;
                for rid in commit_request_ids {
                    need(uuid_text(&rid.to_string()), "DRAFT_EVIDENCE_INVALID")?;
                    let saved = lookup(
                        host,
                        &source.project_id,
                        &rid.to_string(),
                        "document.commit",
                    )?
                    .ok_or("DRAFT_EVIDENCE_INVALID")?;
                    let revision = saved["data"]["revision"]
                        .as_str()
                        .and_then(|r| decimal(r).ok());
                    need(
                        saved["data"]["durable"] == true
                            && revision.is_some_and(|r| r <= decimal(expected).unwrap_or_default()),
                        "DRAFT_EVIDENCE_INVALID",
                    )?;
                }
                Ok(
                    json!({"mode":"committed","draftSetId":draft_set_id.to_string(),"draftGeneration":generation.to_string(),
                          "commitRequestIds":commit_request_ids.iter().map(Uuid::to_string).collect::<Vec<_>>()}),
                )
            }
            Self::SavedOnly {
                draft_set_id,
                generation,
                excluded_draft_ids,
                confirmation_id,
            } => {
                need(
                    !excluded_draft_ids.is_empty()
                        && excluded_draft_ids.len() <= 1024
                        && excluded_draft_ids.iter().collect::<BTreeSet<_>>().len()
                            == excluded_draft_ids.len()
                        && excluded_draft_ids
                            .iter()
                            .chain([draft_set_id, confirmation_id])
                            .all(|v| uuid_text(&v.to_string())),
                    "DRAFT_EVIDENCE_INVALID",
                )?;
                Ok(
                    json!({"mode":"saved_only","draftSetId":draft_set_id.to_string(),"draftGeneration":generation.to_string(),
                          "excludedDraftIds":excluded_draft_ids.iter().map(Uuid::to_string).collect::<Vec<_>>(),
                          "confirmationId":confirmation_id.to_string()}),
                )
            }
        }
    }
}

impl DeviceJobs {
    pub fn open(host: &CoreHost, projects_root: &Path) -> Result<Self> {
        let projects = std::path::absolute(projects_root).map_err(|_| "PATH_UNSAFE")?;
        let provider = sqlite::SqliteApi::from_provider(host.sqlite_provider()?)?;
        let journal = Journal::open(provider, &projects)?;
        Ok(Self {
            journal,
            projects,
            instance_id: id(),
        })
    }
    pub fn artifact_root(&self) -> PathBuf {
        self.journal.path.with_file_name("artifacts")
    }

    pub fn bind(
        &self,
        host: &mut CoreHost,
        directory: &str,
        project_id: &str,
        branch_id: &str,
    ) -> Result<Source> {
        need(
            directory.strip_suffix(".ggproject").is_some_and(|name| {
                !name.is_empty()
                    && name.len() <= 64
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            }) && uuid_text(project_id)
                && uuid_text(branch_id),
            "SESSION_CHANGED",
        )?;
        let project_dir = self.projects.join(directory);
        let lease = journal::directory_lease(&project_dir)?;
        let mut verifier = host.sibling(&self.projects)?;
        let opened = request(
            &mut verifier,
            "project.open",
            None,
            None,
            json!({"directory":directory,"mode":"read_only"}),
        )?;
        need(
            opened["projectId"] == project_id && opened["branchId"] == branch_id,
            "SESSION_CHANGED",
        )?;
        request(
            &mut verifier,
            "project.close",
            Some(project_id),
            None,
            json!({}),
        )?;
        verifier.shutdown()?;
        let source = Source {
            project_id: project_id.into(),
            branch_id: branch_id.into(),
            project_dir,
            directory: directory.into(),
            binding: id(),
            generation: self.instance_id.clone(),
            _directory: Arc::new(lease),
        };
        self.live(host, &source)?;
        Ok(source)
    }
    fn scope(&self, source: &Source) -> Result<()> {
        need(source.generation == self.instance_id, "SESSION_CHANGED")
    }
    pub(crate) fn live(&self, host: &mut CoreHost, source: &Source) -> Result<()> {
        self.scope(source)?;
        let data = request(
            host,
            "project.read",
            Some(&source.project_id),
            None,
            json!({}),
        )?;
        need(
            data["id"] == source.project_id
                && data["formatVersion"] == 2
                && data["readOnlyReasons"] == json!([]),
            "SESSION_CHANGED",
        )
    }
    fn insert_source(&self, db: &Sqlite, source: &Source) -> Result<()> {
        // 此 binding 仅由本实例在实际打开工程后签发。旧代次绑定不被覆写。
        let rows=db.query("SELECT binding_id FROM source_bindings WHERE binding_id=? AND host_instance_id=? AND state='active'",
            &[json!(source.binding),json!(self.instance_id)])?;
        if !rows.is_empty() {
            return Ok(());
        }
        db.run(
            "INSERT INTO source_bindings VALUES(?,?,?,?,?,?,?,?,?,'1.1','active',?)",
            &[
                json!(source.binding),
                json!(PRINCIPAL),
                json!(WORKSPACE),
                json!(source.project_id),
                json!(source.branch_id),
                json!(source.directory),
                json!(self.instance_id),
                json!(source.binding),
                json!(source.binding),
                json!(now()),
            ],
        )
    }
    pub fn capture(
        &mut self,
        host: &mut CoreHost,
        source: &Source,
        request_id: Uuid,
        expected_revision: &str,
        choice: DraftChoice,
    ) -> Result<Captured> {
        self.live(host, source)?;
        decimal(expected_revision)?;
        let request_id = request_id.to_string();
        need(uuid_text(&request_id), "INVALID_MESSAGE")?;
        let draft = choice.payload(host, source, expected_revision)?;
        let params = json!({"projectId":source.project_id,"branchId":source.branch_id,"expectedRevision":expected_revision,
            "purpose":PURPOSE,"label":LABEL,"draftChoice":draft});
        let command = json!({"protocolVersion":"1.0","requestId":request_id,"method":"save.capture","params":params});
        let hash = hash_json(&json!({"method":"save.capture","params":params}))?;
        let db = &self.journal.db;
        let existing=db.query("SELECT i.handoff_id,r.request_hash FROM save_requests r JOIN save_capture_intents i USING(handoff_id) WHERE r.principal_scope_id=? AND r.request_id=?",
            &[json!(PRINCIPAL),json!(request_id)])?;
        let handoff = if let Some(row) = existing.first() {
            need(row[1] == hash, "IDEMPOTENCY_CONFLICT")?;
            strval(&row[0])?.to_owned()
        } else {
            self.new_capture(db, source, &command, &hash, expected_revision)?
        };
        self.materialize_capture(host, source, &handoff)
    }
    fn new_capture(
        &self,
        db: &Sqlite,
        source: &Source,
        command: &Value,
        hash: &str,
        expected: &str,
    ) -> Result<String> {
        let handoff = id();
        let owner = id();
        let core_id = id();
        let original = core_request(
            source,
            &core_id,
            "snapshot.capture",
            Some(expected),
            json!({"purpose":PURPOSE,"label":LABEL}),
        );
        db.transaction(|db|{
            self.insert_source(db,source)?;
            let count=only(db,"SELECT COUNT(*) FROM save_capture_intents WHERE principal_scope_id=? AND state NOT IN('cancelled','failed','handed_off')",&[json!(PRINCIPAL)])?;
            need(count.as_i64().is_some_and(|n|n<64),"LIMIT_EXCEEDED")?;
            let ordinal=only(db,"SELECT next_handoff_ordinal FROM save_service_meta WHERE singleton=1",&[])?.as_i64()
                .and_then(|n|n.checked_add(1)).ok_or("LIMIT_EXCEEDED")?;
            db.run("UPDATE save_service_meta SET next_handoff_ordinal=? WHERE singleton=1",&[json!(ordinal)])?;
            db.run("INSERT INTO save_capture_intents(handoff_id,principal_scope_id,origin_kind,origin_request_id,request_hash,binding_id,planned_owner_id,project_id,branch_id,expected_revision_text,purpose,label,draft_choice_json,state,snapshot_json,current_owner_id,cancel_requested,artifact_request_id,artifact_job_id,recovery,last_error_json,handoff_ordinal,created_at_ms,updated_at_ms) VALUES(?,?,'rpc1',?,?,?,?,?,?,?,?,?,?,'capturing',NULL,NULL,0,NULL,NULL,'none',NULL,?,?,?)",
                &[json!(handoff),json!(PRINCIPAL),command["requestId"].clone(),json!(hash),json!(source.binding),json!(owner),
                json!(source.project_id),json!(source.branch_id),json!(expected),json!(PURPOSE),json!(LABEL),
                json!(encode(&command["params"]["draftChoice"])?),json!(ordinal),json!(now()),json!(now())])?;
            db.run("INSERT INTO save_requests VALUES(?,?,'save.capture',?,?,?,'pending',NULL,?,?)",
                &[json!(PRINCIPAL),command["requestId"].clone(),json!(hash),json!(handoff),json!(encode(command)?),json!(now()),json!(now())])?;
            record(db,&handoff,&owner,source,&original,None)
        })?;
        Ok(handoff)
    }
    fn materialize_capture(
        &self,
        host: &mut CoreHost,
        source: &Source,
        handoff: &str,
    ) -> Result<Captured> {
        let db = &self.journal.db;
        let row = self.capture_row(source, handoff)?;
        if !row[0].is_null() {
            return Ok(Captured {
                handoff_id: handoff.into(),
                snapshot: decode(&row[0])?,
            });
        }
        let rid = strval(&row[6])?;
        let result = invoke(db, host, source, rid, "snapshot.capture");
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                db.transaction(|db|{
                    db.run("UPDATE save_capture_intents SET state='needs_project',recovery='reconcile_capture',updated_at_ms=? WHERE handoff_id=?",
                        &[json!(now()),json!(handoff)])?;
                    db.run("UPDATE save_requests SET status='unknown',updated_at_ms=? WHERE handoff_id=? AND status='pending'",&[json!(now()),json!(handoff)])
                })?;
                return Err(error);
            }
        };
        if result["ok"] != true {
            let raw = core_failure(&result);
            let code = if matches!(raw, "REVISION_CONFLICT" | "VERSION_MISMATCH") {
                "REVISION_CONFLICT"
            } else {
                "CORE_FAILURE"
            };
            let error = json!({"code":code,"messageKey":format!("save.{code}"),"retryable":false,"outcome":"known_failure",
                "handoffId":handoff,"storeId":self.journal.store_id,"coreCode":raw});
            let envelope =
                json!({"protocolVersion":"1.0","requestId":row[4],"ok":false,"error":error});
            db.transaction(|db| {
                db.run("UPDATE save_capture_intents SET state='failed',recovery='none',last_error_json=?,updated_at_ms=? WHERE handoff_id=?",
                    &[json!(encode(&error)?),json!(now()),json!(handoff)])?;
                db.run("UPDATE save_requests SET status='failed',response_json=?,updated_at_ms=? WHERE handoff_id=? AND method='save.capture'",
                    &[json!(encode(&envelope)?),json!(now()),json!(handoff)])
            })?;
            return Err(code.into());
        }
        let (snapshot, consumer) = snapshot_from(&result, source)?;
        need(
            snapshot["headRevision"] == row[5],
            "CORE_CONTRACT_VIOLATION",
        )?;
        let owner = &row[2];
        let binding = &row[3];
        let snapshot_json = json!(encode(&snapshot)?);
        let envelope = json!({"protocolVersion":"1.0","requestId":row[4],"ok":true,"data":{"handoffId":handoff,"snapshot":snapshot}});
        db.transaction(|db|{
            db.run("INSERT INTO snapshot_owners VALUES(?,NULL,?,'save_coordinator',?,?,?,NULL,'active',1,1,?,?)",
                &[owner.clone(),binding.clone(),snapshot_json.clone(),json!(consumer),json!(rid),json!(now()),json!(now())])?;
            db.run("INSERT INTO save_owner_links VALUES(?,?,'capture')",&[json!(handoff),owner.clone()])?;
            db.run("INSERT INTO save_handoffs VALUES(?,?,?,?,?,'captured',NULL,NULL)",
                &[json!(handoff),json!(PRINCIPAL),binding.clone(),owner.clone(),snapshot_json.clone()])?;
            db.run("UPDATE save_capture_intents SET snapshot_json=?,current_owner_id=?,state='captured',recovery='none',updated_at_ms=? WHERE handoff_id=?",
                &[snapshot_json,owner.clone(),json!(now()),json!(handoff)])?;
            db.run("UPDATE save_requests SET status='succeeded',response_json=?,updated_at_ms=? WHERE handoff_id=? AND method='save.capture'",
                &[json!(encode(&envelope)?),json!(now()),json!(handoff)])
        })?;
        Ok(Captured {
            handoff_id: handoff.into(),
            snapshot,
        })
    }
    pub fn cancel_capture(
        &mut self,
        host: &mut CoreHost,
        source: &Source,
        capture: &Captured,
    ) -> Result<()> {
        self.live(host, source)?;
        let row = self.capture_row(source, &capture.handoff_id)?;
        need(decode(&row[0])? == capture.snapshot, "SNAPSHOT_MISMATCH")?;
        self.cancel_unclaimed(host, source, &capture.handoff_id, &row)
    }

    fn cancel_unclaimed(
        &self,
        host: &mut CoreHost,
        source: &Source,
        handoff: &str,
        row: &[Value],
    ) -> Result<()> {
        if row[1] == "cancelled" {
            return Ok(());
        }
        need(
            row[7].is_null()
                && matches!(
                    strval(&row[1])?,
                    "captured" | "needs_project" | "cancel_pending"
                ),
            "TOO_LATE",
        )?;
        let db = &self.journal.db;
        // 先持久化撤销意图。重启后对账继续同一条释放请求。
        db.run("UPDATE save_capture_intents SET state='cancel_pending',cancel_requested=1,recovery='reconcile_release',updated_at_ms=? WHERE handoff_id=?",
            &[json!(now()),json!(handoff)])?;
        self.release(host, source, handoff, strval(&row[8])?)?;
        db.transaction(|db|{
            db.run("UPDATE save_handoffs SET state='cancelled' WHERE handoff_id=?",&[json!(handoff)])?;
            db.run("UPDATE save_capture_intents SET state='cancelled',recovery='none',updated_at_ms=? WHERE handoff_id=?",
                &[json!(now()),json!(handoff)])
        })
    }

    fn capture_row(&self, source: &Source, handoff: &str) -> Result<Vec<Value>> {
        let rows=self.journal.db.query(
            "SELECT i.snapshot_json,i.state,i.planned_owner_id,i.binding_id,i.origin_request_id,i.expected_revision_text,c.core_request_id,i.artifact_job_id,i.current_owner_id,i.cancel_requested FROM save_capture_intents i JOIN source_bindings b USING(binding_id) JOIN save_core_operations c ON c.handoff_id=i.handoff_id AND c.operation='snapshot.capture' WHERE i.handoff_id=? AND i.principal_scope_id=? AND b.workspace_id=? AND i.project_id=? AND i.branch_id=? AND b.directory_name=? AND i.purpose=? AND i.label=?",
            &[json!(handoff),json!(PRINCIPAL),json!(WORKSPACE),json!(source.project_id),json!(source.branch_id),json!(source.directory),json!(PURPOSE),json!(LABEL)])?;
        rows.into_iter()
            .next()
            .ok_or_else(|| "NEEDS_PROJECT".into())
    }
}

impl DeviceJobs {
    pub fn prepare(
        &mut self,
        host: &mut CoreHost,
        source: &Source,
        capture: &Captured,
        request_id: Uuid,
        options: &Value,
        output_scope_hash: &str,
        route: Route,
        selection: Option<&Selection>,
    ) -> Result<FixedJob> {
        self.live(host, source)?;
        let output_digest = json!(output_scope_hash);
        need(
            is_digest(&output_digest) && uuid_text(&request_id.to_string()),
            "INVALID_MESSAGE",
        )?;
        need(
            options.as_object().is_some_and(|v| v.len() == 6)
                && options["targetProfileId"] == PROFILE
                && options["targetRulesetHash"] == route.ruleset()
                && selection.map_or(route == Route::Base, |value| value.route() == Ok(route))
                && uuid_value(&options["exportConfigDocumentId"])
                && options["buildType"] == "debug"
                && options["includeSourceMaps"] == false
                && options.get("signingCredentialRef") == Some(&Value::Null),
            "TARGET_PROFILE_UNSUPPORTED",
        )?;
        let row = self.capture_row(source, &capture.handoff_id)?;
        let snapshot = decode(&row[0])?;
        need(
            snapshot == capture.snapshot && row[9] == 0,
            "SNAPSHOT_MISMATCH",
        )?;
        // 缺省档保留旧请求预像。显式选择一并绑定，避免同 requestId 串档。
        let mut command = json!({"method":"artifact.prepare","kind":PURPOSE,"snapshot":snapshot,
            "profileId":PROFILE,"options":options,"inputGrants":[],"outputScopeHash":output_digest});
        if let Some(selection) = selection {
            command["h5Selection"] = json!(selection);
        }
        let command_hash = hash_json(&command)?;
        let db = &self.journal.db;
        let rid = request_id.to_string();
        let prior=db.query("SELECT r.job_id,r.request_hash,j.binding_id,j.state,r.status,r.response_json FROM requests r JOIN jobs j USING(job_id) WHERE r.principal_scope_id=? AND r.request_id=? AND r.method='artifact.prepare'",
            &[json!(PRINCIPAL),json!(rid)])?;
        let job_id = if let Some(prior) = prior.first() {
            need(prior[1] == command_hash, "IDEMPOTENCY_CONFLICT")?;
            if prior[4] == "failed" {
                return Err(core_failure(&decode(&prior[5])?).into());
            }
            need(row[7] == prior[0], "IDEMPOTENCY_CONFLICT")?;
            need(
                prior[2] == source.binding
                    && !matches!(
                        strval(&prior[3])?,
                        "NEEDS_USER" | "SUCCEEDED" | "FAILED" | "CANCELLED"
                    ),
                "NOT_READY",
            )?;
            strval(&prior[0])?.to_owned()
        } else {
            need(
                row[1] == "captured" && row[3] == source.binding,
                "SNAPSHOT_MISMATCH",
            )?;
            self.claim(
                db,
                source,
                capture,
                &rid,
                options,
                output_scope_hash,
                &command_hash,
            )?
        };
        self.complete_retain(host, source, &capture.handoff_id, &job_id)?;
        let owner = self.job_owner(source, &job_id)?;
        let capture_owner = strval(&row[8])?;
        self.release(host, source, &capture.handoff_id, capture_owner)?;
        Ok(FixedJob {
            job_id,
            snapshot,
            consumer_id: strval(&owner[1])?.into(),
            binding: source.binding.clone(),
        })
    }

    fn claim(
        &self,
        db: &Sqlite,
        source: &Source,
        capture: &Captured,
        request_id: &str,
        options: &Value,
        scope_hash: &str,
        command_hash: &str,
    ) -> Result<String> {
        let handoff = &capture.handoff_id;
        let snapshot = json!(encode(&capture.snapshot)?);
        let snap_id = &capture.snapshot["snapshotId"];
        let job = id();
        let owner = id();
        let retain_id = id();
        let retain = core_request(
            source,
            &retain_id,
            "snapshot.retain",
            None,
            json!({"snapshotId":snap_id,"purpose":PURPOSE}),
        );
        db.transaction(|db|{
            // 在同一写事务匹配唯一 handoff 并创建 artifact owner，禁止交给列表首项或现有捕获 consumer。
            let matches=db.query("SELECT handoff_id FROM save_capture_intents WHERE principal_scope_id=? AND binding_id=? AND snapshot_json=? AND purpose='game_export' AND state='captured' AND cancel_requested=0 AND artifact_request_id IS NULL",
                &[json!(PRINCIPAL),json!(source.binding),snapshot.clone()])?;
            need(matches==vec![vec![json!(handoff)]],"SNAPSHOT_MISMATCH")?;
            let next=only(db,"SELECT next_job_ordinal FROM service_meta WHERE singleton=1",&[])?.as_i64()
                .and_then(|n|n.checked_add(1)).ok_or("LIMIT_EXCEEDED")?;
            db.run("UPDATE service_meta SET next_job_ordinal=? WHERE singleton=1",&[json!(next)])?;
            // journal 仅持作用域摘要。授权 bearer、真实 Windows 句柄与源 consumer 不进入外层 options。
            db.run("INSERT INTO jobs VALUES(?,?,?,?,'game_export','PREPARED','prepare',?,?,'h5-v1',?,'[]',?,0,'none','not_checked',?,?)",
                &[json!(job),json!(request_id),json!(PRINCIPAL),json!(next),json!(source.binding),snapshot.clone(),
                    json!(encode(options)?),json!(scope_hash),json!(now()),json!(now())])?;
            db.run("INSERT INTO requests VALUES(?,?,'artifact.prepare',?,?,NULL,'pending',NULL,?,?)",
                &[json!(PRINCIPAL),json!(request_id),json!(command_hash),json!(job),json!(now()),json!(now())])?;
            db.run("INSERT INTO snapshot_owners VALUES(?,?,?,'artifact_job',?,NULL,?,NULL,'retain_pending',1,1,?,?)",
                &[json!(owner),json!(job),json!(source.binding),snapshot,json!(retain_id),json!(now()),json!(now())])?;
            record(db,handoff,&owner,source,&retain,Some(&job))?;
            audit(db,handoff,&job,"claim_opened",&retain_id)?;
            db.run("UPDATE save_capture_intents SET state='artifact_retaining',artifact_request_id=?,artifact_job_id=?,updated_at_ms=? WHERE handoff_id=?",
                &[json!(request_id),json!(job),json!(now()),json!(handoff)])?;
            db.run("UPDATE save_handoffs SET state='artifact_retaining',artifact_request_id=?,artifact_job_id=? WHERE handoff_id=?",
                &[json!(request_id),json!(job),json!(handoff)])
        })?;
        Ok(job)
    }

    fn job_owner(&self, source: &Source, job: &str) -> Result<Vec<Value>> {
        let rows=self.journal.db.query("SELECT o.owner_id,o.consumer_id,o.retain_request_id,o.state,o.bridge_closed,o.source_needed,o.snapshot_json,o.binding_id,j.state FROM snapshot_owners o JOIN jobs j USING(job_id) JOIN source_bindings b ON b.binding_id=j.binding_id WHERE o.job_id=? AND o.owner_role='artifact_job' AND j.principal_scope_id=? AND b.workspace_id=? AND b.project_id=? AND b.branch_id=? AND b.directory_name=? AND j.kind='game_export' AND j.profile_id='h5-v1'",
            &[json!(job),json!(PRINCIPAL),json!(WORKSPACE),json!(source.project_id),json!(source.branch_id),json!(source.directory)])?;
        need(rows.len() == 1, "NEEDS_PROJECT")?;
        Ok(rows.into_iter().next().ok_or("NEEDS_PROJECT")?)
    }
    fn complete_retain(
        &self,
        host: &mut CoreHost,
        source: &Source,
        handoff: &str,
        job: &str,
    ) -> Result<()> {
        let db = &self.journal.db;
        let owner = self.job_owner(source, job)?;
        if owner[3] == "active" {
            need(
                self.capture_row(source, handoff)?[1] == "handed_off",
                "JOB_STORE_CORRUPT",
            )?;
            return Ok(());
        }
        need(
            matches!(strval(&owner[3])?, "retain_pending" | "unknown") && !owner[2].is_null(),
            "NOT_READY",
        )?;
        let result = match invoke(db, host, source, strval(&owner[2])?, "snapshot.retain") {
            Ok(result) => result,
            Err(error) => {
                db.transaction(|db|{
                    db.run("UPDATE jobs SET recovery='reconcile',updated_at_ms=? WHERE job_id=?",&[json!(now()),json!(job)])?;
                    db.run("UPDATE requests SET status='unknown',updated_at_ms=? WHERE job_id=? AND status='pending'",&[json!(now()),json!(job)])
                })?;
                return Err(error);
            }
        };
        if result["ok"] != true {
            db.transaction(|db|{
                db.run("UPDATE snapshot_owners SET state='released',source_needed=0,bridge_closed=1,updated_at_ms=? WHERE owner_id=?",
                    &[json!(now()),owner[0].clone()])?;
                db.run("UPDATE jobs SET state='FAILED',phase='terminal',recovery='none',updated_at_ms=? WHERE job_id=?",&[json!(now()),json!(job)])?;
                let request_id=only(db,"SELECT origin_request_id FROM jobs WHERE job_id=?",&[json!(job)])?;
                let reply=json!({"protocolVersion":"1.0","requestId":request_id,"ok":false,
                    "error":{"code":"SNAPSHOT_MISMATCH","messageKey":"artifact.SNAPSHOT_MISMATCH","retryable":false,"outcome":"known_failure"}});
                db.run("UPDATE requests SET status='failed',response_json=?,updated_at_ms=? WHERE job_id=?",
                    &[json!(encode(&reply)?),json!(now()),json!(job)])?;
                audit(db,handoff,job,"claim_aborted_before_transfer",strval(&owner[2])?)?;
                db.run("UPDATE save_capture_intents SET state='captured',artifact_request_id=NULL,artifact_job_id=NULL,updated_at_ms=? WHERE handoff_id=?",
                    &[json!(now()),json!(handoff)])?;
                db.run("UPDATE save_handoffs SET state='captured',artifact_request_id=NULL,artifact_job_id=NULL WHERE handoff_id=?",&[json!(handoff)])
            })?;
            return Err("SNAPSHOT_MISMATCH".into());
        }
        let (snapshot, consumer) = snapshot_from(&result, source)?;
        need(snapshot == decode(&owner[6])?, "SNAPSHOT_MISMATCH")?;
        // 回执证明独立 retain 后才持久确认交接。旧 capture 的释放不抢在 artifact owner 前。
        db.transaction(|db|{
            db.run("UPDATE snapshot_owners SET state='active',consumer_id=?,updated_at_ms=? WHERE owner_id=?",
                &[json!(consumer),json!(now()),owner[0].clone()])?;
            db.run("UPDATE save_capture_intents SET state='handed_off',recovery='reconcile_release',updated_at_ms=? WHERE handoff_id=?",
                &[json!(now()),json!(handoff)])?;
            db.run("UPDATE save_handoffs SET state='handed_off' WHERE handoff_id=?",&[json!(handoff)])?;
            audit(db,handoff,job,"transfer_committed",strval(&owner[2])?)?;
            db.run("UPDATE jobs SET recovery='none',updated_at_ms=? WHERE job_id=?",&[json!(now()),json!(job)])
        })
    }

    fn release(
        &self,
        host: &mut CoreHost,
        source: &Source,
        handoff: &str,
        owner: &str,
    ) -> Result<()> {
        let db = &self.journal.db;
        let rows=db.query("SELECT state,consumer_id,release_request_id,job_id,bridge_closed FROM snapshot_owners WHERE owner_id=?",
            &[json!(owner)])?;
        let old = rows.first().ok_or("JOB_STORE_CORRUPT")?;
        if old[0] == "released" {
            return Ok(());
        }
        need(old[4] == 1 && uuid_value(&old[1]), "SOURCE_STILL_NEEDED")?;
        let release_id = if old[2].is_null() {
            let rid = id();
            let release = core_request(
                source,
                &rid,
                "snapshot.release",
                None,
                json!({"consumerId":old[1]}),
            );
            db.transaction(|db|{
                self.insert_source(db,source)?;
                record(db,handoff,owner,source,&release,old[3].as_str())?;
                db.run("UPDATE snapshot_owners SET state='release_pending',source_needed=0,release_request_id=?,updated_at_ms=? WHERE owner_id=?",
                    &[json!(rid),json!(now()),json!(owner)])
            })?;
            rid
        } else {
            strval(&old[2])?.into()
        };
        let result = invoke(db, host, source, &release_id, "snapshot.release")?;
        need(result["ok"] == true, "CORE_RELEASE_FAILED")?;
        // released=false 持久证明此时该 consumer 已经不存在，同样允许完成收口。
        need(
            result["data"]["released"].as_bool().is_some(),
            "CORE_CONTRACT_VIOLATION",
        )?;
        db.transaction(|db|{
            db.run("UPDATE snapshot_owners SET state='released',source_needed=0,updated_at_ms=? WHERE owner_id=?",
                &[json!(now()),json!(owner)])?;
            if old[3].is_null() {
                let rows=db.query("SELECT artifact_job_id FROM save_handoffs WHERE handoff_id=? AND state='handed_off'",
                    &[json!(handoff)])?;
                if let Some(job)=rows.first().and_then(|r|r[0].as_str()) {
                    audit(db,handoff,job,"capture_release_confirmed",&release_id)?;
                }
                db.run("UPDATE save_capture_intents SET recovery='none',updated_at_ms=? WHERE handoff_id=? AND state='handed_off'",
                    &[json!(now()),json!(handoff)])?;
            }
            Ok(())
        })
    }

    fn verify_job<'a>(&self, source: &Source, job: &'a FixedJob) -> Result<&'a str> {
        self.scope(source)?;
        need(
            job.binding == source.binding && uuid_text(&job.job_id),
            "SESSION_CHANGED",
        )?;
        let owner = self.job_owner(source, &job.job_id)?;
        need(
            owner[7] == job.binding
                && decode(&owner[6])? == job.snapshot
                && owner[1] == job.consumer_id,
            "SNAPSHOT_MISMATCH",
        )?;
        Ok(&job.job_id)
    }
    fn handoff_for_job(&self, job: &str) -> Result<String> {
        let value = only(
            &self.journal.db,
            "SELECT handoff_id FROM save_capture_intents WHERE artifact_job_id=? AND purpose='game_export' AND label=?",
            &[json!(job), json!(LABEL)],
        )?;
        Ok(strval(&value)?.to_owned())
    }

    pub fn finish(
        &mut self,
        host: &mut CoreHost,
        source: &Source,
        job: &FixedJob,
        disposition: Disposition,
    ) -> Result<()> {
        self.live(host, source)?;
        let job_id = self.verify_job(source, job)?;
        let handoff = self.handoff_for_job(job_id)?;
        self.finish_job(host, source, job_id, &handoff, disposition)
    }
    fn finish_job(
        &self,
        host: &mut CoreHost,
        source: &Source,
        job_id: &str,
        handoff: &str,
        disposition: Disposition,
    ) -> Result<()> {
        let db = &self.journal.db;
        let owner = self.job_owner(source, job_id)?;
        let prior = self.read(job_id)?;
        let pending = matches!(
            prior.publish_state.as_deref(),
            Some("submitting" | "unknown")
        );
        if pending {
            // 提交可能已产生外部目录。关闭桥、继续对账，不将未知写成失败或成功。
            db.transaction(|db|{
                db.run("UPDATE external_effects SET state='unknown' WHERE job_id=? AND stage_id='publish' AND state='submitting'",
                    &[json!(job_id)])?;
                db.run("UPDATE jobs SET state='NEEDS_USER',phase='recovery',recovery='reconcile',updated_at_ms=? WHERE job_id=?",
                    &[json!(now()),json!(job_id)])?;
                db.run("UPDATE snapshot_owners SET bridge_closed=1,source_needed=0,updated_at_ms=? WHERE owner_id=?",
                    &[json!(now()),owner[0].clone()])
            })?;
            self.release(host, source, handoff, strval(&owner[0])?)?;
            return Err("EXTERNAL_EFFECT_UNKNOWN".into());
        }
        if disposition == Disposition::Succeeded {
            need(
                prior.publish_state.as_deref() == Some("known"),
                "EXTERNAL_EFFECT_NOT_KNOWN",
            )?;
        } else {
            need(
                prior.publish_state.as_deref() != Some("known"),
                "EXTERNAL_EFFECT_ALREADY_KNOWN",
            )?;
        }
        let state = match disposition {
            Disposition::Succeeded => "SUCCEEDED",
            Disposition::Failed => "FAILED",
            Disposition::Cancelled => "CANCELLED",
        };
        if matches!(prior.state.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED") {
            need(prior.state == state, "IDEMPOTENCY_CONFLICT")?;
        }
        db.transaction(|db|{
            // 调用者先关闭 GGA context，才解除持源标志并记录终态。
            db.run("UPDATE snapshot_owners SET bridge_closed=1,source_needed=0,updated_at_ms=? WHERE owner_id=?",&[json!(now()),owner[0].clone()])?;
            db.run("UPDATE jobs SET state=?,phase='terminal',recovery='none',updated_at_ms=? WHERE job_id=?",&[json!(state),json!(now()),json!(job_id)])?;
            if disposition!=Disposition::Succeeded {
                db.run("UPDATE job_stages SET state=? WHERE job_id=? AND state IN('PREPARED','QUEUED','RUNNING')",
                    &[json!(state),json!(job_id)])?;
                db.run("UPDATE plans SET state='failed' WHERE job_id=? AND state IN('preparing','prepared')",&[json!(job_id)])?;
                let request_id=only(db,"SELECT origin_request_id FROM jobs WHERE job_id=?",&[json!(job_id)])?;
                let code=if disposition==Disposition::Cancelled {"NOT_READY"} else {"BRIDGE_FAILURE"};
                let reply=json!({"protocolVersion":"1.0","requestId":request_id,"ok":false,
                    "error":{"code":code,"messageKey":format!("artifact.{code}"),"retryable":false,"outcome":"known_failure"}});
                db.run("UPDATE requests SET status='failed',response_json=?,updated_at_ms=? WHERE request_id=? AND principal_scope_id=? AND status IN('pending','unknown')",
                    &[json!(encode(&reply)?),json!(now()),request_id,json!(PRINCIPAL)])?;
            }
            Ok(())
        })?;
        let released = self.release(host, source, handoff, strval(&owner[0])?);
        if released.is_err() {
            db.run(
                "UPDATE jobs SET recovery='reconcile',updated_at_ms=? WHERE job_id=?",
                &[json!(now()), json!(job_id)],
            )?;
        }
        released
    }

    pub fn reconcile(&mut self, host: &mut CoreHost, source: &Source) -> Result<()> {
        self.live(host, source)?;
        let db = &self.journal.db;
        let stale=db.query("SELECT i.handoff_id,i.snapshot_json,i.current_owner_id,i.artifact_job_id,i.state,i.binding_id FROM save_capture_intents i JOIN source_bindings b USING(binding_id) WHERE i.principal_scope_id=? AND i.project_id=? AND i.branch_id=? AND b.workspace_id=? AND b.directory_name=? AND i.label=? AND i.purpose='game_export' AND i.state NOT IN('failed','cancelled') AND i.binding_id<>? AND (i.state<>'handed_off' OR i.recovery<>'none' OR EXISTS(SELECT 1 FROM snapshot_owners o WHERE o.job_id=i.artifact_job_id AND o.state<>'released'))",
            &[json!(PRINCIPAL),json!(source.project_id),json!(source.branch_id),json!(WORKSPACE),json!(source.directory),json!(LABEL),json!(source.binding)])?;
        for row in stale {
            let handoff = strval(&row[0])?;
            db.run("UPDATE source_bindings SET state='awaiting_project_reopen' WHERE binding_id=? AND state='active'",&[row[5].clone()])?;
            if row[1].is_null() {
                // 不因重启创建新快照：只对账/重提此前持久的原字节，并保留原 expectedRevision。
                match self.materialize_capture(host, source, handoff) {
                    Ok(_) => (),
                    Err(error)
                        if matches!(error.as_str(), "REVISION_CONFLICT" | "CORE_FAILURE") =>
                    {
                        continue;
                    }
                    Err(error) => return Err(error),
                }
            }
            let capture = self.capture_row(source, handoff)?;
            if capture[7].is_null() {
                if capture[9] == 1 {
                    self.cancel_unclaimed(host, source, handoff, &capture)?;
                    continue;
                }
                // 旧草稿决定不携带新的目的地授权。保留可对账手稿，绝不将旧 consumer 当活 worker。
                db.run("UPDATE save_capture_intents SET state='needs_project',recovery='refresh_owner',updated_at_ms=? WHERE handoff_id=? AND state='captured'",
                    &[json!(now()),json!(handoff)])?;
                continue;
            }
            let job = strval(&capture[7])?;
            let owner = self.job_owner(source, job)?;
            if matches!(strval(&owner[3])?, "retain_pending" | "unknown") && owner[1].is_null() {
                self.complete_retain(host, source, handoff, job)?;
            }
            self.release(host, source, handoff, strval(&capture[8])?)?;
            let expired=db.query("SELECT plan_id FROM plans WHERE job_id=? AND state='prepared' AND expires_at_ms<=?",
                &[json!(job),json!(now())])?;
            if !expired.is_empty() {
                self.expire_plan(job)?;
                self.finish_job(host, source, job, handoff, Disposition::Cancelled)?;
                continue;
            }
            let state = self.read(job)?;
            let closed = self.job_owner(source, job)?;
            if matches!(state.state.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED")
                || matches!(state.publish_state.as_deref(), Some("known" | "conflict"))
            {
                let disposition = if state.publish_state.as_deref() == Some("known")
                    || state.state == "SUCCEEDED"
                {
                    Disposition::Succeeded
                } else if state.state == "FAILED"
                    || state.publish_state.as_deref() == Some("conflict")
                {
                    Disposition::Failed
                } else {
                    Disposition::Cancelled
                };
                self.finish_job(host, source, job, handoff, disposition)?;
            } else {
                let unknown = matches!(
                    state.publish_state.as_deref(),
                    Some("submitting" | "unknown")
                );
                db.transaction(|db|{
                    db.run("UPDATE external_effects SET state='unknown' WHERE job_id=? AND stage_id='publish' AND state='submitting'",
                        &[json!(job)])?;
                    db.run("UPDATE snapshot_owners SET bridge_closed=1,updated_at_ms=? WHERE owner_id=?",&[json!(now()),closed[0].clone()])?;
                    db.run("UPDATE jobs SET state='NEEDS_USER',phase='recovery',recovery=?,updated_at_ms=? WHERE job_id=?",
                        &[json!(if unknown {"reconcile"} else {"awaiting_grant"}),json!(now()),json!(job)])
                })?;
                if unknown || closed[3] == "release_pending" {
                    self.release(host, source, handoff, strval(&closed[0])?)?;
                }
            }
        }
        Ok(())
    }
}
