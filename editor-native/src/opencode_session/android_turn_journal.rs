//! Android 模型轮次私有日志。所有写入都在宿主唯一槽线程，重复回调不能重复外发。

use super::{
    Result,
    android_journal::identity,
    android_turn::{ModelKey, ModelResult, TurnPlan},
    android_turn_broker_wire::{ModelPage, ModelPhase, ModelSummary},
    android_wire as wire,
};
use crate::{
    core_host::CoreHost,
    job_store::{
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::{Value, json};
use std::{fs::File, path::Path};

const DB_NAME: &str = "opencode-android-turns-v1.sqlite";
const APPLICATION_ID: i64 = 0x47474f54;
const BASE_SCHEMA: &str = "
CREATE TABLE turn(
 store_id TEXT NOT NULL,
 turn_id TEXT NOT NULL,
 start_request_id TEXT NOT NULL,
 plan_id TEXT NOT NULL,
 plan_hash TEXT NOT NULL,
 upstream_session_id TEXT NOT NULL,
 user_message_id TEXT NOT NULL,
 user_text TEXT NOT NULL,
 model_call_id TEXT NOT NULL,
 input_hash TEXT NOT NULL,
 grant_hash TEXT NOT NULL,
 request_hash TEXT NOT NULL,
 phase TEXT NOT NULL,
 last_event_seq INTEGER NOT NULL DEFAULT 0 CHECK(last_event_seq >= 0),
 assistant_message_id TEXT,
 result_hash TEXT,
 PRIMARY KEY(store_id,turn_id),
 UNIQUE(store_id,start_request_id),
 UNIQUE(store_id,model_call_id)
) STRICT;
CREATE TABLE turn_event(
 store_id TEXT NOT NULL,
 turn_id TEXT NOT NULL,
 seq INTEGER NOT NULL CHECK(seq > 0),
 phase TEXT NOT NULL,
 PRIMARY KEY(store_id,turn_id,seq),
 FOREIGN KEY(store_id,turn_id) REFERENCES turn(store_id,turn_id)
) STRICT;";
const RESULT_SCHEMA: &str = "CREATE TABLE turn_result(
 store_id TEXT NOT NULL,
 turn_id TEXT NOT NULL,
 model_call_id TEXT NOT NULL UNIQUE,
 assistant_message_id TEXT NOT NULL,
 result_hash TEXT NOT NULL,
 proposal_json TEXT NOT NULL,
 PRIMARY KEY(store_id,turn_id),
 FOREIGN KEY(store_id,turn_id) REFERENCES turn(store_id,turn_id)
) STRICT;";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnSummary {
    pub turn_id: String,
    pub start_request_id: String,
    pub plan_hash: String,
    pub phase: String,
    pub last_event_seq: String,
    pub assistant_message_id: Option<String>,
    pub result_hash: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnEvent {
    pub seq: String,
    pub phase: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnPage {
    pub turn: TurnSummary,
    pub events: Vec<TurnEvent>,
    pub next_seq: String,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaimOutcome {
    Claimed(TurnSummary),
    Existing(TurnSummary),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StartOutcome {
    Created(TurnSummary),
    Existing(TurnSummary),
}

pub struct AndroidTurnJournal {
    db: Sqlite,
    _directory: File,
    identity: String,
    store_id: String,
}

impl AndroidTurnJournal {
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        let identity = identity(installed, scope)?;
        let directory = directory_lease(private_root)?;
        for filename in [DB_NAME, "opencode-android-turns-v1.sqlite-journal"] {
            node(&private_root.join(filename), false)?;
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME), true, false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            match (scalar(db, "PRAGMA application_id", &[])?, scalar(db, "PRAGMA user_version", &[])?) {
                (0, 0) if scalar(db, "SELECT COUNT(*) FROM sqlite_schema", &[])? == 0 => {
                    db.exec(BASE_SCHEMA)?;
                    db.exec(RESULT_SCHEMA)?;
                    db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=2;"))?;
                }
                // v1 只有轮次与事件；先保留原行，再以同事务追加结果表。
                (APPLICATION_ID, 1) => {
                    db.exec(RESULT_SCHEMA)?;
                    db.exec("PRAGMA user_version=2;")?;
                }
                (APPLICATION_ID, 2) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            Ok(())
        })?;
        Ok(Self { db, _directory: directory, identity, store_id: scope.service_store_id.clone() })
    }

    pub fn check_binding(&self, expected: &str) -> Result<()> {
        if self.identity != expected { return Err(wire::SCOPE_MISMATCH.into()); }
        Ok(())
    }

    pub fn start_turn(&mut self, plan: &TurnPlan) -> Result<StartOutcome> {
        plan.validate()?;
        let request_hash = plan.request_hash()?;
        let id = json!(self.store_id);
        let existing = self.db.query(
            "SELECT turn_id,start_request_id,plan_hash,model_call_id,input_hash,grant_hash,request_hash,user_text
             FROM turn WHERE store_id=? AND (turn_id=? OR start_request_id=? OR model_call_id=?)",
            &[id.clone(), json!(plan.turn_id), json!(plan.start_request_id), json!(plan.model_call_id)],
        )?;
        if let [row] = existing.as_slice() {
            let same = row[0] == plan.turn_id && row[1] == plan.start_request_id
                && row[2] == plan.plan_hash && row[3] == plan.model_call_id
                && row[4] == plan.input_hash && row[5] == plan.grant_hash
                && row[6] == request_hash && row[7] == plan.user_text;
            if !same { return Err(wire::CONFLICT.into()); }
            return Ok(StartOutcome::Existing(self.summary(&plan.turn_id)?));
        }
        if !existing.is_empty() { return Err(wire::CONFLICT.into()); }
        self.db.run(
            "INSERT INTO turn(store_id,turn_id,start_request_id,plan_id,plan_hash,upstream_session_id,
                user_message_id,user_text,model_call_id,input_hash,grant_hash,request_hash,phase)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?,'queued')",
            &[id, json!(plan.turn_id), json!(plan.start_request_id), json!(plan.plan_id), json!(plan.plan_hash),
                json!(plan.upstream_session_id), json!(plan.user_message_id), json!(plan.user_text),
                json!(plan.model_call_id), json!(plan.input_hash), json!(plan.grant_hash), json!(request_hash)],
        )?;
        Ok(StartOutcome::Created(self.summary(&plan.turn_id)?))
    }

    pub fn claim_model(&mut self, key: &ModelKey) -> Result<ClaimOutcome> {
        key.validate()?;
        self.check_key(key)?;
        let summary = self.summary(&key.turn_id)?;
        if summary.phase != "queued" { return Ok(ClaimOutcome::Existing(summary)); }
        let changed = self.db.transaction(|db| {
            db.run(
                "UPDATE turn SET phase='in_flight',last_event_seq=last_event_seq+1
                 WHERE store_id=? AND turn_id=? AND phase='queued'",
                &[json!(self.store_id), json!(key.turn_id)],
            )?;
            if scalar(db, "SELECT changes()", &[])? != 1 { return Err(wire::CONFLICT.into()); }
            let seq = scalar(db, "SELECT last_event_seq FROM turn WHERE store_id=? AND turn_id=?",
                &[json!(self.store_id), json!(key.turn_id)])?;
            db.run("INSERT INTO turn_event(store_id,turn_id,seq,phase) VALUES(?,?,?,'in_flight')",
                &[json!(self.store_id), json!(key.turn_id), json!(seq)])?;
            Ok(())
        })?;
        let _ = changed;
        Ok(ClaimOutcome::Claimed(self.summary(&key.turn_id)?))
    }

    pub fn finish_model(&mut self, key: &ModelKey, result: &ModelResult) -> Result<TurnSummary> {
        key.validate()?;
        result.validate()?;
        self.check_key(key)?;
        let summary = self.summary(&key.turn_id)?;
        if summary.phase == "succeeded" {
            if summary.assistant_message_id.as_deref() == Some(&result.assistant_message_id)
                && summary.result_hash.as_deref() == Some(&result.result_hash)
            { return Ok(summary); }
            return Err(wire::CONFLICT.into());
        }
        if summary.phase != "in_flight" { return Err(wire::CONFLICT.into()); }
        self.db.transaction(|db| {
            let changed = db.run(
                "UPDATE turn SET phase='succeeded',assistant_message_id=?,result_hash=?,last_event_seq=last_event_seq+1
                 WHERE store_id=? AND turn_id=? AND phase='in_flight'",
                &[json!(result.assistant_message_id), json!(result.result_hash), json!(self.store_id), json!(key.turn_id)],
            );
            changed?;
            if scalar(db, "SELECT changes()", &[])? != 1 { return Err(wire::CONFLICT.into()); }
            let seq = scalar(db, "SELECT last_event_seq FROM turn WHERE store_id=? AND turn_id=?",
                &[json!(self.store_id), json!(key.turn_id)])?;
            db.run("INSERT INTO turn_result(store_id,turn_id,model_call_id,assistant_message_id,result_hash,proposal_json)
                VALUES(?,?,?,?,?,?)", &[json!(self.store_id), json!(key.turn_id), json!(key.model_call_id),
                json!(result.assistant_message_id), json!(result.result_hash), json!(result.proposal_json)])?;
            db.run("INSERT INTO turn_event(store_id,turn_id,seq,phase) VALUES(?,?,?,'succeeded')",
                &[json!(self.store_id), json!(key.turn_id), json!(seq)])?;
            Ok(())
        })?;
        self.summary(&key.turn_id)
    }

    pub fn stop_turn(&mut self, key: &ModelKey) -> Result<TurnSummary> {
        key.validate()?;
        self.check_key(key)?;
        let summary = self.summary(&key.turn_id)?;
        if matches!(summary.phase.as_str(), "cancel_requested" | "succeeded" | "cancelled") {
            return Ok(summary);
        }
        // 未派发可确认终止；已派发只登记停止意图，保留供应商和费用事实。
        let next_phase = if summary.phase == "queued" { "cancelled" } else { "cancel_requested" };
        self.db.transaction(|db| {
            db.run(
                "UPDATE turn SET phase=?,last_event_seq=last_event_seq+1
                 WHERE store_id=? AND turn_id=? AND phase IN ('queued','in_flight')",
                &[json!(next_phase), json!(self.store_id), json!(key.turn_id)],
            )?;
            if scalar(db, "SELECT changes()", &[])? != 1 { return Err(wire::CONFLICT.into()); }
            let seq = scalar(db, "SELECT last_event_seq FROM turn WHERE store_id=? AND turn_id=?",
                &[json!(self.store_id), json!(key.turn_id)])?;
            db.run("INSERT INTO turn_event(store_id,turn_id,seq,phase) VALUES(?,?,?,?)",
                &[json!(self.store_id), json!(key.turn_id), json!(seq), json!(next_phase)])?;
            Ok(())
        })?;
        self.summary(&key.turn_id)
    }

    pub fn read_turn(&self, key: &ModelKey, after_seq: u64, limit: u16) -> Result<TurnPage> {
        key.validate()?;
        self.check_key(key)?;
        if !(1..=64).contains(&limit) { return Err(wire::LIMIT.into()); }
        let turn = self.summary(&key.turn_id)?;
        let last = turn.last_event_seq.parse::<u64>().map_err(|_| wire::UNAVAILABLE)?;
        if after_seq > last { return Err(wire::INVALID_REQUEST.into()); }
        let rows = self.db.query(
            "SELECT seq,phase FROM turn_event WHERE store_id=? AND turn_id=? AND seq>?
             ORDER BY seq LIMIT ?",
            &[json!(self.store_id), json!(key.turn_id), json!(after_seq), json!(limit + 1)],
        )?;
        let has_more = rows.len() > usize::from(limit);
        let events = rows.iter().take(usize::from(limit)).map(|row| Ok(TurnEvent {
            seq: row[0].as_u64().ok_or(wire::UNAVAILABLE)?.to_string(),
            phase: row[1].as_str().ok_or(wire::UNAVAILABLE)?.to_owned(),
        })).collect::<Result<Vec<_>>>()?;
        let next_seq = events.last().map(|event| event.seq.clone()).unwrap_or_else(|| after_seq.to_string());
        Ok(TurnPage { turn, events, next_seq, has_more })
    }

    /// 按原模型调用键读取状态和实际结果；未成功阶段不返回提案正文。
    pub fn read_model(&self, key: &ModelKey) -> Result<(ModelSummary, ModelPage)> {
        key.validate()?;
        let page = self.read_turn(key, 0, 1)?;
        let phase = match page.turn.phase.as_str() {
            "queued" => ModelPhase::Queued,
            "in_flight" => ModelPhase::InFlight,
            "succeeded" => ModelPhase::Succeeded,
            "failed" => ModelPhase::Failed,
            "cancelled" => ModelPhase::Cancelled,
            "needs_confirmation" | "cancel_requested" => ModelPhase::NeedsConfirmation,
            _ => return Err(wire::CONFLICT.into()),
        };
        let summary = ModelSummary { key: key.clone(), phase, result_hash: page.turn.result_hash.clone() };
        if phase != ModelPhase::Succeeded {
            if summary.result_hash.is_some() { return Err(wire::CONFLICT.into()); }
            return Ok((summary, ModelPage::None));
        }
        let rows = self.db.query(
            "SELECT proposal_json FROM turn_result WHERE store_id=? AND turn_id=? AND model_call_id=?",
            &[json!(self.store_id), json!(key.turn_id), json!(key.model_call_id)],
        )?;
        let [row] = rows.as_slice() else { return Err(wire::UNAVAILABLE.into()) };
        let proposal_json = row[0].as_str().ok_or(wire::UNAVAILABLE)?.to_owned();
        Ok((summary, ModelPage::Inline { proposal_json }))
    }

    fn check_key(&self, key: &ModelKey) -> Result<()> {
        let rows = self.db.query(
            "SELECT start_request_id,plan_hash,model_call_id,input_hash FROM turn
             WHERE store_id=? AND turn_id=?",
            &[json!(self.store_id), json!(key.turn_id)],
        )?;
        let [row] = rows.as_slice() else { return Err(wire::NOT_FOUND.into()) };
        if row[0] != key.start_request_id || row[1] != key.plan_hash
            || row[2] != key.model_call_id || row[3] != key.input_hash
        { return Err(wire::CONFLICT.into()); }
        Ok(())
    }

    fn summary(&self, turn_id: &str) -> Result<TurnSummary> {
        if !uuid_text(turn_id) { return Err(wire::INVALID_REQUEST.into()); }
        let rows = self.db.query(
            "SELECT start_request_id,plan_hash,phase,last_event_seq,assistant_message_id,result_hash
             FROM turn WHERE store_id=? AND turn_id=?",
            &[json!(self.store_id), json!(turn_id)],
        )?;
        let [row] = rows.as_slice() else { return Err(wire::NOT_FOUND.into()) };
        Ok(TurnSummary {
            turn_id: turn_id.into(),
            start_request_id: row[0].as_str().ok_or(wire::UNAVAILABLE)?.to_owned(),
            plan_hash: row[1].as_str().ok_or(wire::UNAVAILABLE)?.to_owned(),
            phase: row[2].as_str().ok_or(wire::UNAVAILABLE)?.to_owned(),
            last_event_seq: row[3].as_u64().ok_or(wire::UNAVAILABLE)?.to_string(),
            assistant_message_id: row[4].as_str().map(str::to_owned),
            result_hash: row[5].as_str().map(str::to_owned),
        })
    }
}

fn scalar(db: &Sqlite, sql: &str, params: &[Value]) -> Result<i64> {
    db.query(sql, params)?.first().and_then(|row| row.first()).and_then(Value::as_i64)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::opencode_session::{AIDL_SHA256, Deployment, OPENAPI_SHA256, RuntimeBinding};
    use crate::opencode_session::android_turn::Grant;
    use uuid::Uuid;

    fn make_plan() -> TurnPlan {
        let grant = Grant {
            model_profile_id: Uuid::new_v4().to_string(),
            profile_revision: 1,
            endpoint_profile_id: Uuid::new_v4().to_string(),
            authorization_receipt_id: Uuid::new_v4().to_string(),
            max_calls: 1,
        };
        let plan_hash = format!("sha256:{}", "a".repeat(64));
        let input_hash = format!("sha256:{}", "b".repeat(64));
        // 授权摘要必须与持久计划使用相同的计划号和模型调用号。
        let plan_id = Uuid::new_v4().to_string();
        let model_call_id = Uuid::new_v4().to_string();
        let grant_hash = grant.hash(&plan_id, &plan_hash, &model_call_id, &input_hash).unwrap();
        TurnPlan {
            turn_id: Uuid::new_v4().to_string(),
            start_request_id: Uuid::new_v4().to_string(),
            plan_id,
            plan_hash,
            upstream_session_id: "ses_test".into(),
            user_message_id: "msg_test".into(),
            user_text: "生成基础体靶场".into(),
            model_call_id,
            input_hash,
            grant,
            grant_hash,
        }
    }

    fn key(plan: &TurnPlan) -> ModelKey {
        ModelKey {
            turn_id: plan.turn_id.clone(),
            start_request_id: plan.start_request_id.clone(),
            plan_hash: plan.plan_hash.clone(),
            model_call_id: plan.model_call_id.clone(),
            input_hash: plan.input_hash.clone(),
        }
    }

    #[test]
    fn turn_survives_reopen_and_claims_once() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let directory = std::env::temp_dir().as_path()
            .join("out").join(format!("opencode-turn-journal-{}", Uuid::new_v4()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let projects = directory.join("projects");
        let core = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let installed = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.opencode.OfflineSessionService".into(),
            signer_sha256: format!("sha256:{}", "1".repeat(64)),
            runtime_artifact_sha256: format!("sha256:{}", "2".repeat(64)),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: "test-generation".into(),
                runtime_build: "test-build".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        let scope = wire::HandshakeScope {
            local_principal_id: Uuid::new_v4().to_string(),
            project_id: Uuid::new_v4().to_string(),
            service_store_id: Uuid::new_v4().to_string(),
        };
        let plan = make_plan();
        let key = key(&plan);
        let mut journal = AndroidTurnJournal::open(&core, &directory, &installed, &scope).unwrap();
        let StartOutcome::Created(summary) = journal.start_turn(&plan).unwrap() else { panic!("expected created") };
        assert_eq!(summary.phase, "queued");
        assert_eq!(summary.last_event_seq, "0");
        let ClaimOutcome::Claimed(claimed) = journal.claim_model(&key).unwrap() else { panic!("expected claimed") };
        assert_eq!(claimed.phase, "in_flight");
        assert_eq!(claimed.last_event_seq, "1");
        let ClaimOutcome::Existing(existing) = journal.claim_model(&key).unwrap() else { panic!("expected existing") };
        assert_eq!(existing, claimed);
        let page = journal.read_turn(&key, 0, 64).unwrap();
        assert_eq!(page.events.len(), 1);
        assert_eq!(page.events[0].seq, "1");
        assert_eq!(page.next_seq, "1");
        assert!(!page.has_more);
        let proposal = "{\"target\":\"box\"}";
        let result = ModelResult {
            assistant_message_id: "msg_result".into(),
            result_hash: crate::job_store::digest(
                &crate::opencode_session::android_store_binder::encode(&json!({"proposalJson":proposal})).unwrap()),
            proposal_json: proposal.into(),
        };
        let succeeded = journal.finish_model(&key, &result).unwrap();
        assert_eq!(succeeded.phase, "succeeded");
        assert_eq!(succeeded.last_event_seq, "2");
        assert_eq!(succeeded.assistant_message_id.as_deref(), Some("msg_result"));
        let (model, page) = journal.read_model(&key).unwrap();
        assert_eq!(model.phase, ModelPhase::Succeeded);
        assert_eq!(page, ModelPage::Inline { proposal_json: proposal.into() });
        assert_eq!(journal.finish_model(&key, &result).unwrap(), succeeded);
        assert_eq!(journal.stop_turn(&key).unwrap(), succeeded);
        assert!(matches!(journal.start_turn(&plan).unwrap(), StartOutcome::Existing(value) if value == succeeded));
        drop(journal);

        let mut journal = AndroidTurnJournal::open(&core, &directory, &installed, &scope).unwrap();
        let page = journal.read_turn(&key, 0, 64).unwrap();
        assert_eq!(page.turn, succeeded);
        assert_eq!(page.events.len(), 2);
        assert_eq!(page.events[1].phase, "succeeded");
        assert!(matches!(journal.claim_model(&key).unwrap(), ClaimOutcome::Existing(value) if value == succeeded));
        assert_eq!(journal.read_turn(&key, 3, 64).unwrap_err(), wire::INVALID_REQUEST);
        assert_eq!(journal.read_turn(&key, 0, 0).unwrap_err(), wire::LIMIT);
        let mut conflict = make_plan();
        conflict.turn_id = plan.turn_id.clone();
        conflict.start_request_id = plan.start_request_id.clone();
        assert!(journal.start_turn(&conflict).is_err());
    }


    #[test]
    fn v1_turn_migrates_without_rewriting_history() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let directory = std::env::temp_dir().as_path()
            .join("out").join(format!("opencode-turn-migrate-{}", Uuid::new_v4()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let core = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let installed = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.opencode.OfflineSessionService".into(),
            signer_sha256: format!("sha256:{}", "1".repeat(64)),
            runtime_artifact_sha256: format!("sha256:{}", "2".repeat(64)),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: "test-generation".into(),
                runtime_build: "test-build".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        let scope = wire::HandshakeScope {
            local_principal_id: Uuid::new_v4().to_string(),
            project_id: Uuid::new_v4().to_string(),
            service_store_id: Uuid::new_v4().to_string(),
        };
        let plan = make_plan();
        let key = key(&plan);
        let mut journal = AndroidTurnJournal::open(&core, &directory, &installed, &scope).unwrap();
        let created = journal.start_turn(&plan).unwrap();
        drop(journal);
        // 模拟上一代只有轮次与事件表的已持久数据库。
        let db = Sqlite::open(SqliteApi::from_provider(core.sqlite_provider().unwrap()).unwrap(),
            &directory.join(DB_NAME), false, false).unwrap();
        db.exec("DROP TABLE turn_result; PRAGMA user_version=1;").unwrap();
        drop(db);
        let journal = AndroidTurnJournal::open(&core, &directory, &installed, &scope).unwrap();
        assert!(matches!(journal.read_turn(&key, 0, 64).unwrap().turn, value if value == match created {
            StartOutcome::Created(value) | StartOutcome::Existing(value) => value,
        }));
        let db = Sqlite::open(SqliteApi::from_provider(core.sqlite_provider().unwrap()).unwrap(),
            &directory.join(DB_NAME), false, true).unwrap();
        assert_eq!(scalar(&db, "PRAGMA user_version", &[]).unwrap(), 2);
    }

    #[test]
    fn stop_before_claim_does_not_create_in_flight() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let directory = std::env::temp_dir().as_path()
            .join("out").join(format!("opencode-turn-stop-{}", Uuid::new_v4()));
        let projects = directory.join("projects");
        std::fs::create_dir_all(&projects).unwrap();
        let projects = directory.join("projects");
        let core = CoreHost::open(Path::new(&bundle), &projects).unwrap();
        let installed = wire::InstalledBinding {
            schema: "gg-android-opencode-installed-binding/1".into(),
            deployment: Deployment::Preinstalled,
            package_name: "com.aimeta.gamegen".into(),
            service_class: "com.aimeta.gamegen.opencode.OfflineSessionService".into(),
            signer_sha256: format!("sha256:{}", "1".repeat(64)),
            runtime_artifact_sha256: format!("sha256:{}", "2".repeat(64)),
            binding: RuntimeBinding {
                component_id: "opencode".into(),
                generation: "test-generation".into(),
                runtime_build: "test-build".into(),
                aidl_sha256: AIDL_SHA256.into(),
                open_api_sha256: OPENAPI_SHA256.into(),
            },
        };
        let scope = wire::HandshakeScope {
            local_principal_id: Uuid::new_v4().to_string(),
            project_id: Uuid::new_v4().to_string(),
            service_store_id: Uuid::new_v4().to_string(),
        };
        let plan = make_plan();
        let key = key(&plan);
        let mut journal = AndroidTurnJournal::open(&core, &directory, &installed, &scope).unwrap();
        journal.start_turn(&plan).unwrap();
        let stopped = journal.stop_turn(&key).unwrap();
        assert_eq!(stopped.phase, "cancelled");
        assert_eq!(stopped.last_event_seq, "1");
        assert!(matches!(journal.claim_model(&key).unwrap(), ClaimOutcome::Existing(value) if value == stopped));
        assert_eq!(journal.read_turn(&key, 0, 64).unwrap().events[0].phase, "cancelled");
        assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::Cancelled);
        // 重复停止只回读同一持久状态，不增加事件或再次认领。
        assert_eq!(journal.stop_turn(&key).unwrap(), stopped);
        assert_eq!(journal.read_turn(&key, 0, 64).unwrap().events.len(), 1);
    }
}