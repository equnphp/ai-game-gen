//! Android 模型轮次私有日志。宿主串行写入，网络调用始终在事务提交以后进行。
//! 轮次、模型和两次已提交映像分别记账。模型成功不能替代 OpenCode 助手消息的发布证明。

use super::{
    Result,
    android_host_plan::{HostBinding, HostPayer},
    android_image_store::{Published, TURN_RESULT_TASK, TURN_START_TASK, TurnReceipt},
    android_journal::identity,
    android_plan_store::StoredPlan,
    android_store_binder::encode,
    android_turn::{ModelKey, ModelResult, TurnPlan},
    android_turn_broker_wire::{MAX_PIPE_BYTES, MAX_PROPOSAL_CHARS, ModelPage, ModelPhase, ModelSummary},
    android_wire as wire,
};
use crate::{
    core_host::{CoreHost, wire as strict},
    job_store::{
        digest,
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
        uuid_text,
    },
};
use serde_json::{Value, json};
use std::{fs::File, path::Path};

#[path = "android_turn_journal/broker.rs"]
mod broker;
use broker::{checked_bytes, empty_usage};

#[cfg(test)]
#[path = "android_turn_journal/tests.rs"]
mod tests;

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
#[cfg(test)]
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

// v1、v2 的 turn_result 仍保留。其 assistant_message_id 来源不明，绝不能直接投影为发布证明。
// 新结果按规范 UTF-8 原字节保存。占用槽和消费授权均有独立唯一约束，停止不会释放原授权号。
const BROKER_SCHEMA: &str = "
CREATE TABLE turn_scope(
 store_id TEXT PRIMARY KEY,
 binding TEXT NOT NULL
) STRICT;
CREATE TABLE turn_broker(
 store_id TEXT NOT NULL, turn_id TEXT NOT NULL,
 authorization_id TEXT UNIQUE,
 payer TEXT CHECK(payer IN ('self_managed','provider_account')),
 expires_ms INTEGER,
 legacy_seq INTEGER NOT NULL DEFAULT 0,
 active_slot TEXT UNIQUE CHECK(active_slot IS NULL OR active_slot=store_id),
 stopped INTEGER NOT NULL DEFAULT 0 CHECK(stopped IN (0,1)),
 model_phase TEXT NOT NULL CHECK(model_phase IN ('queued','in_flight','needs_confirmation','succeeded','failed','cancelled')),
 outbound TEXT NOT NULL CHECK(outbound IN ('none','possible','accepted')),
 usage_json TEXT NOT NULL,
 result_hash TEXT,
 result_bytes BLOB CHECK(result_bytes IS NULL OR length(result_bytes) BETWEEN 1 AND 262144),
 PRIMARY KEY(store_id,turn_id),
 FOREIGN KEY(store_id,turn_id) REFERENCES turn(store_id,turn_id),
 CHECK((model_phase='succeeded')=(result_hash IS NOT NULL)),
 CHECK((result_hash IS NULL)=(result_bytes IS NULL))
) STRICT;
CREATE TABLE turn_publication(
 store_id TEXT NOT NULL, turn_id TEXT NOT NULL,
 task TEXT NOT NULL CHECK(task IN ('persistTurnStart','persistTurnResult')),
 request_id TEXT NOT NULL, generation INTEGER NOT NULL CHECK(generation>0),
 image_hash TEXT NOT NULL, receipt_json TEXT NOT NULL,
 PRIMARY KEY(store_id,turn_id,task),
 UNIQUE(store_id,generation),
 FOREIGN KEY(store_id,turn_id) REFERENCES turn(store_id,turn_id)
) STRICT;
CREATE INDEX turn_by_plan ON turn(store_id,plan_id);
CREATE INDEX turn_by_user ON turn(store_id,user_message_id);";

// 本地回执引用是 UUID，供应商的任务号仅在宿主私有账本中与其一一对应。旧记录没有任务号，不能推算。
const PROVIDER_SCHEMA: &str = "
CREATE TABLE turn_provider_task(
 store_id TEXT NOT NULL, turn_id TEXT NOT NULL,
 receipt_ref TEXT NOT NULL UNIQUE,
 provider_id TEXT NOT NULL CHECK(length(CAST(provider_id AS BLOB)) BETWEEN 1 AND 256),
 PRIMARY KEY(store_id,turn_id),
 FOREIGN KEY(store_id,turn_id) REFERENCES turn_broker(store_id,turn_id)
) STRICT;
PRAGMA user_version=4;";

pub struct AndroidTurnJournal {
    db: Sqlite,
    _directory: File,
    identity: String,
    binding: HostBinding,
    // 仅本次取得 Created 的持有者可以认领首次网络发送。恢复、重放及新连接均不重新授权。
    fresh: Option<String>,
}

impl AndroidTurnJournal {
    pub fn open(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        Self::open_mode(core, private_root, installed, scope, true)
    }

    /// 原号查询查缺即返回，禁止重建日志或给新代安装分配轮次。
    pub(crate) fn open_existing(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
    ) -> Result<Self> {
        Self::open_mode(core, private_root, installed, scope, false)
    }

    fn open_mode(
        core: &CoreHost,
        private_root: &Path,
        installed: &wire::InstalledBinding,
        scope: &wire::HandshakeScope,
        create: bool,
    ) -> Result<Self> {
        let identity = identity(installed, scope)?;
        let directory = directory_lease(private_root)?;
        for filename in [DB_NAME, "opencode-android-turns-v1.sqlite-journal"] {
            if !node(&private_root.join(filename), false)? && filename == DB_NAME && !create {
                return Err(wire::NOT_FOUND.into());
            }
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME),
            create,
            false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            let version = scalar(db, "PRAGMA user_version", &[])?;
            if !create && version != 4 {
                return Err(wire::UNAVAILABLE.into());
            }
            match (scalar(db, "PRAGMA application_id", &[])?, version) {
                (0, 0) if scalar(db, "SELECT COUNT(*) FROM sqlite_schema", &[])? == 0 => {
                    db.exec(BASE_SCHEMA)?;
                    db.exec(BROKER_SCHEMA)?;
                    db.exec(&format!(
                        "PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=3;"
                    ))?;
                }
                (APPLICATION_ID, version @ (1 | 2)) => migrate(db, version)?,
                (APPLICATION_ID, 3 | 4) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            if version < 4 {
                db.exec(PROVIDER_SCHEMA)?;
            }
            let slot = json!(scope.service_store_id);
            let rows = db.query(
                "SELECT binding FROM turn_scope WHERE store_id=?",
                std::slice::from_ref(&slot),
            )?;
            match rows.as_slice() {
                [] if create => db.run(
                    "INSERT INTO turn_scope(store_id,binding) VALUES(?,?)",
                    &[slot, json!(identity)],
                ),
                [row] if row[0] == identity => Ok(()),
                _ => Err(wire::SCOPE_MISMATCH.into()),
            }
        })?;
        let binding = HostBinding {
            local_principal_id: scope.local_principal_id.clone(),
            project_id: scope.project_id.clone(),
            service_store_id: scope.service_store_id.clone(),
            component_id: installed.binding.component_id.clone(),
            generation: installed.binding.generation.clone(),
            runtime_build: installed.binding.runtime_build.clone(),
        };
        Ok(Self {
            db,
            _directory: directory,
            identity,
            binding,
            fresh: None,
        })
    }

    pub fn check_binding(&self, expected: &str) -> Result<()> {
        if self.identity != expected {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        Ok(())
    }

    fn slot(&self) -> Value {
        json!(self.binding.service_store_id)
    }

    fn ids(&self, key: &ModelKey) -> [Value; 2] {
        [self.slot(), json!(key.turn_id)]
    }

    /// 正式入口只接受宿主计划库回读出的原输入、原授权与槽，过期只允许按原号读取。
    pub fn start_authorized_turn(
        &mut self,
        plan: &TurnPlan,
        stored: &StoredPlan,
        now_unix_ms: i64,
    ) -> Result<StartOutcome> {
        let approved = &stored.plan;
        let grant = &plan.grant;
        approved.ensure_not_expired(now_unix_ms)?;
        stored.authorization.ensure_not_expired(now_unix_ms)?;
        stored.authorization.authorization_for(approved)?;
        approved.validate_input(&stored.input)?;
        if approved.binding != self.binding
            || approved.plan_id != plan.plan_id
            || approved.plan_hash()? != plan.plan_hash
            || approved.input_hash != plan.input_hash
            || approved.upstream_session_id != plan.upstream_session_id
            || approved.prompt_hash != digest(plan.user_text.as_bytes())
            || approved.model_profile_id != grant.model_profile_id
            || approved.profile_revision as u64 != grant.profile_revision
            || approved.endpoint.endpoint_profile_id != grant.endpoint_profile_id
            || stored.authorization.authorization_receipt_id != grant.authorization_receipt_id
        {
            return Err(wire::SCOPE_MISMATCH.into());
        }
        self.begin(
            plan,
            Some((approved.limit.payer, stored.authorization.expires_at_unix_ms)),
        )
    }

    /// 已由调用方核授权的底层入口。未提供结算资料时账单保持 unreported，不能推导为零。
    pub fn start_turn(&mut self, plan: &TurnPlan) -> Result<StartOutcome> {
        self.begin(plan, None)
    }

    /// 在同一槽内只读验证原始请求，不分配 fresh、不修改事件、不把未知轮次插入数据库。
    pub fn verify_existing(&self, plan: &TurnPlan) -> Result<TurnSummary> {
        let request_hash = plan.request_hash()?;
        self.db.transaction(|_| {
            self.existing(plan, &request_hash)?
                .ok_or_else(|| wire::NOT_FOUND.into())
        })
    }

    fn existing(&self, plan: &TurnPlan, request_hash: &str) -> Result<Option<TurnSummary>> {
        let rows = self.db.query(
            "SELECT t.turn_id,t.start_request_id,t.plan_id,t.plan_hash,t.model_call_id,t.input_hash,t.grant_hash,
                t.request_hash,t.upstream_session_id,t.user_message_id,b.turn_id,b.authorization_id FROM turn t
             LEFT JOIN turn_broker b USING(store_id,turn_id)
             WHERE t.store_id=? AND (t.turn_id=? OR t.start_request_id=? OR t.model_call_id=? OR t.plan_id=?
                OR t.user_message_id=?) LIMIT 2",
            &[self.slot(), json!(plan.turn_id), json!(plan.start_request_id), json!(plan.model_call_id),
              json!(plan.plan_id), json!(plan.user_message_id)],
        )?;
        if rows.is_empty() {
            return Ok(None);
        }
        let [row] = rows.as_slice() else {
            return Err(wire::CONFLICT.into());
        };
        // v1/v2 仅保留 grant_hash，已包含 authorizationReceiptId。新行还要核对独立的授权唯一键。
        if row[..11]
            != [
                json!(plan.turn_id),
                json!(plan.start_request_id),
                json!(plan.plan_id),
                json!(plan.plan_hash),
                json!(plan.model_call_id),
                json!(plan.input_hash),
                json!(plan.grant_hash),
                json!(request_hash),
                json!(plan.upstream_session_id),
                json!(plan.user_message_id),
                json!(plan.turn_id),
            ]
            || (!row[11].is_null() && row[11] != plan.grant.authorization_receipt_id)
        {
            return Err(wire::CONFLICT.into());
        }
        Ok(Some(self.summary(&plan.turn_id)?))
    }

    /// turn 只追加，不按消息发布时间、最后回调时间或随机 UUID 排序。旧轮迟到的回执不改变会话最新轮次。
    pub fn session_start(&self, upstream_session_id: &str) -> Result<(String, String)> {
        super::check_upstream_id(upstream_session_id, "ses").map_err(|_| wire::INVALID_REQUEST)?;
        let rows = self.db.query(
            "SELECT plan_id,start_request_id FROM turn WHERE store_id=? AND upstream_session_id=?
             ORDER BY rowid DESC LIMIT 1",
            &[self.slot(), json!(upstream_session_id)],
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::NOT_FOUND.into());
        };
        let plan_id = text(&row[0])?;
        let start_id = text(&row[1])?;
        if !uuid_text(&plan_id) || !uuid_text(&start_id) {
            return Err(wire::UNAVAILABLE.into());
        }
        Ok((plan_id, start_id))
    }

    /// 按原请求定位，不因同一会话后来又有新轮次而改变恢复对象。
    pub fn session_plan(&self, upstream:&str, start:&str) -> Result<String> {
        super::check_upstream_id(upstream,"ses").map_err(|_|wire::INVALID_REQUEST)?;
        if !uuid_text(start) {return Err(wire::INVALID_REQUEST.into());}
        let rows=self.db.query("SELECT plan_id,upstream_session_id FROM turn WHERE store_id=? AND start_request_id=?",
            &[self.slot(),json!(start)])?;
        let [row]=rows.as_slice() else {return Err(wire::NOT_FOUND.into());};
        if row[1]!=upstream {return Err(wire::SCOPE_MISMATCH.into());}
        let id=text(&row[0])?;
        if !uuid_text(&id) {return Err(wire::UNAVAILABLE.into());}
        Ok(id)
    }

    /// 助手消息可以已持久化而费用仍待核实。不能以公开终态是否有助手 ID 决定是否重写。
    pub fn result_published(&self,key:&ModelKey) -> Result<bool> {
        self.db.transaction(|db|{
            self.check_key(key)?;
            let rows=db.query("SELECT assistant_message_id,result_hash FROM turn WHERE store_id=? AND turn_id=?",&self.ids(key))?;
            let [row]=rows.as_slice() else {return Err(wire::NOT_FOUND.into());};
            if row[0].is_null() && row[1].is_null() {return Ok(false);}
            self.require_complete(key,&text(&row[0])?,&text(&row[1])?)?;
            Ok(true)
        })
    }

    /// 已撤销或终态的轮次都不能由恢复路径发起新的消息写入；已发生的供应商事实仍可对账。
    pub fn is_stopped(&self, key: &ModelKey) -> Result<bool> {
        self.db.transaction(|db| {
            self.check_key(key)?;
            match scalar(
                db,
                "SELECT stopped FROM turn_broker WHERE store_id=? AND turn_id=?",
                &self.ids(key),
            )? {
                0 => Ok(false),
                1 => Ok(true),
                _ => Err(wire::UNAVAILABLE.into()),
            }
        })
    }

    fn begin(&mut self, plan: &TurnPlan, authority: Option<(HostPayer, i64)>) -> Result<StartOutcome> {
        let request_hash = plan.request_hash()?;
        let outcome = self.db.transaction(|db| {
            if let Some(summary)=self.existing(plan,&request_hash)? {
                return Ok(StartOutcome::Existing(summary));
            }
            let auth = json!(plan.grant.authorization_receipt_id);
            if scalar(db, "SELECT EXISTS(SELECT 1 FROM turn_broker WHERE authorization_id=?)",
                std::slice::from_ref(&auth))? != 0 { return Err(wire::CONFLICT.into()); }
            // 旧版本可能已有多个活动行，迁移不任意丢弃其中任何一条；全部对账后才可占新槽。
            if scalar(db, "SELECT EXISTS(SELECT 1 FROM turn_broker WHERE store_id=? AND
                (active_slot IS NOT NULL OR (authorization_id IS NULL AND stopped=0 AND model_phase NOT IN ('failed','cancelled'))))",
                &[self.slot()])? != 0 { return Err(wire::BUSY.into()); }
            // 用户正文仅保留在受管草稿。旧表的非空列留空，幂等通过完整 params 的摘要核对。
            db.run(
                "INSERT INTO turn(store_id,turn_id,start_request_id,plan_id,plan_hash,upstream_session_id,
                    user_message_id,user_text,model_call_id,input_hash,grant_hash,request_hash,phase)
                 VALUES(?,?,?,?,?,?,?,'',?,?,?,?,'pending')",
                &[self.slot(), json!(plan.turn_id), json!(plan.start_request_id), json!(plan.plan_id), json!(plan.plan_hash),
                    json!(plan.upstream_session_id), json!(plan.user_message_id), json!(plan.model_call_id),
                    json!(plan.input_hash), json!(plan.grant_hash), json!(request_hash)],
            )?;
            let payer = authority.map(|(payer, _)| payer);
            db.run("INSERT INTO turn_broker(store_id,turn_id,authorization_id,active_slot,model_phase,outbound,usage_json,payer,expires_ms)
                VALUES(?,?,?,?,'queued','none',?,?,?)", &[self.slot(), json!(plan.turn_id), auth, self.slot(),
                    json!(empty_usage(payer==Some(HostPayer::SelfManaged)).to_string()), json!(payer),
                    json!(authority.map(|(_, expires)| expires))])?;
            Ok(StartOutcome::Created(self.summary(&plan.turn_id)?))
        })?;
        if matches!(outcome, StartOutcome::Created(_)) {
            self.fresh = Some(plan.turn_id.clone());
        }
        Ok(outcome)
    }

    /// 只在独立核验已提交映像后调用。Published 必须来自该槽的宿主发布/重读流程，不能来自 Service 自报。
    pub fn confirm_publication(&mut self, key: &ModelKey, published: &Published) -> Result<TurnSummary> {
        key.validate()?;
        let receipt = published.turn_receipt.as_ref().ok_or(wire::INVALID_REQUEST)?;
        receipt.validate()?;
        if published.request_id != key.start_request_id
            || published.generation == 0
            || published.generation > i64::MAX as u64
            || !sha256(&published.image_hash)
            || published.create_receipt.is_some()
            || receipt.turn_id != key.turn_id
            || receipt.start_request_id != key.start_request_id
            || receipt.plan_hash != key.plan_hash
            || receipt.assistant_message_id.as_ref() == Some(&receipt.user_message_id)
        {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let data = [
            json!(published.request_id),
            json!(published.generation),
            json!(published.image_hash),
            json!(receipt.to_json().to_string()),
        ];
        self.db.transaction(|db| {
            self.check_key(key)?;
            let ids = self.ids(key);
            let user = db.query("SELECT user_message_id FROM turn WHERE store_id=? AND turn_id=?", &ids)?;
            if user.first().and_then(|row| row.first()).and_then(Value::as_str) != Some(receipt.user_message_id.as_str()) { return Err(wire::CONFLICT.into()); }
            let rows = db.query("SELECT request_id,generation,image_hash,receipt_json FROM turn_publication
                    WHERE store_id=? AND turn_id=? AND task=?", &[self.slot(), json!(key.turn_id), json!(receipt.task)])?;
            if let [row] = rows.as_slice() {
                if row.as_slice() != data { return Err(wire::CONFLICT.into()); }
                return self.summary(&key.turn_id);
            }
            if receipt.task == TURN_RESULT_TASK {
                let start = self.start_generation(key)?.ok_or(wire::CONFLICT)?;
                let (model, _) = self.model(key)?;
                if published.generation <= start || model.phase != ModelPhase::Succeeded
                    || model.result_hash != receipt.result_hash
                { return Err(wire::CONFLICT.into()); }
            }
            db.run("INSERT INTO turn_publication(store_id,turn_id,task,request_id,generation,image_hash,receipt_json)
                    VALUES(?,?,?,?,?,?,?)", &[self.slot(), json!(key.turn_id), json!(receipt.task),
                    data[0].clone(), data[1].clone(), data[2].clone(), data[3].clone()])?;
            if receipt.task == TURN_START_TASK {
                if self.phase(key)? == "pending" { self.transition(key, "queued")?; }
            } else {
                db.run("UPDATE turn SET assistant_message_id=?,result_hash=? WHERE store_id=? AND turn_id=?",
                    &[json!(receipt.assistant_message_id), json!(receipt.result_hash), self.slot(), json!(key.turn_id)])?;
                self.settle(key)?;
            }
            self.summary(&key.turn_id)
        })
    }

    fn start_generation(&self, key: &ModelKey) -> Result<Option<u64>> {
        let rows = self.db.query(
            "SELECT generation FROM turn_publication WHERE store_id=? AND turn_id=? AND task=?",
            &[self.slot(), json!(key.turn_id), json!(TURN_START_TASK)],
        )?;
        Ok(rows.first().and_then(|row| row[0].as_u64()))
    }

    /// 同号恢复只能读。领用、占额、公开 running 事件共用一个 IMMEDIATE 事务。
    pub fn claim_model(&mut self, key: &ModelKey) -> Result<ClaimOutcome> {
        let outcome = self.db.transaction(|db| {
            self.check_key(key)?;
            let phase = self.phase(key)?;
            if phase != "queued" || self.fresh.as_ref() != Some(&key.turn_id) {
                if phase == "pending" { return Err(wire::CONFLICT.into()); }
                return Ok(ClaimOutcome::Existing(self.summary(&key.turn_id)?));
            }
            if self.start_generation(key)?.is_none() { return Err(wire::CONFLICT.into()); }
            // 即使首笔映像操作耗尽了授权时间，也不得凭首次校验结果派发。
            if scalar(db, "SELECT EXISTS(SELECT 1 FROM turn_broker WHERE store_id=? AND turn_id=?
                    AND expires_ms IS NOT NULL AND expires_ms<=?)",
                &[self.slot(), json!(key.turn_id), json!(crate::job_store::now())])? != 0 {
                return Err("OPENCODE_MODEL_GRANT_INVALID".into());
            }
            db.run("UPDATE turn_broker SET model_phase='in_flight',outbound='possible'
                WHERE store_id=? AND turn_id=? AND active_slot=store_id AND stopped=0 AND model_phase='queued' AND outbound='none'",
                &self.ids(key))?;
            changed(db)?;
            self.transition(key, "running")?;
            Ok(ClaimOutcome::Claimed(self.summary(&key.turn_id)?))
        })?;
        if matches!(outcome, ClaimOutcome::Claimed(_)) {
            self.fresh = None;
        }
        Ok(outcome)
    }

    pub fn stop_turn(&mut self, key: &ModelKey) -> Result<TurnSummary> {
        self.db.transaction(|db| {
            self.check_key(key)?;
            let phase = self.phase(key)?;
            if matches!(
                phase.as_str(),
                "succeeded" | "cancelled" | "failed" | "cancel_requested"
            ) {
                return self.summary(&key.turn_id);
            }
            let (model, _) = self.model(key)?;
            let next = if model.phase == ModelPhase::Queued {
                // 唯一能确认取消的分支，未用授权在该事务中被永久撤销。
                db.run(
                    "UPDATE turn_broker SET stopped=1,model_phase='cancelled' WHERE store_id=? AND turn_id=?
                    AND model_phase='queued' AND outbound='none'",
                    &self.ids(key),
                )?;
                changed(db)?;
                "cancelled"
            } else {
                // 已有发送可能，停止不更改网络或结算事实；显式关闭未知轮次后才能重用槽。
                db.run(
                    "UPDATE turn_broker SET stopped=1,active_slot=CASE WHEN model_phase='in_flight'
                    THEN active_slot ELSE NULL END WHERE store_id=? AND turn_id=?",
                    &self.ids(key),
                )?;
                if phase == "needs_confirmation" {
                    "needs_confirmation"
                } else {
                    "cancel_requested"
                }
            };
            self.transition(key, next)?;
            self.summary(&key.turn_id)
        })
    }

    /// 以 readTurn/stopTurn 的三元组回查私有模型调用身份，禁止从请求参数补造后两项。
    pub fn model_key(&self, turn_id: &str, start_request_id: &str, plan_hash: &str) -> Result<ModelKey> {
        let key = self.lookup_start(start_request_id)?;
        if key.turn_id != turn_id || key.plan_hash != plan_hash {
            return Err(wire::CONFLICT.into());
        }
        Ok(key)
    }

    /// 重启后不依赖最近一次会话。这里只返回当前持久槽内的候选计划，调用方仍须复核原始授权与消息。
    pub(crate) fn original_plan_id(&self, start: &str) -> Result<String> {
        if !uuid_text(start) { return Err(wire::INVALID_REQUEST.into()); }
        let rows = self.db.query(
            "SELECT plan_id FROM turn WHERE store_id=? AND start_request_id=?",
            &[self.slot(), json!(start)],
        )?;
        let [row] = rows.as_slice() else { return Err(wire::NOT_FOUND.into()); };
        let id = text(&row[0])?;
        if !uuid_text(&id) { return Err(wire::UNAVAILABLE.into()); }
        Ok(id)
    }

    pub fn lookup_start(&self, start_request_id: &str) -> Result<ModelKey> {
        if !uuid_text(start_request_id) {
            return Err(wire::INVALID_REQUEST.into());
        }
        let rows = self.db.query(
            "SELECT turn_id,plan_hash,model_call_id,input_hash FROM turn
            WHERE store_id=? AND start_request_id=?",
            &[self.slot(), json!(start_request_id)],
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::NOT_FOUND.into());
        };
        let key = ModelKey {
            turn_id: text(&row[0])?,
            start_request_id: start_request_id.into(),
            plan_hash: text(&row[1])?,
            model_call_id: text(&row[2])?,
            input_hash: text(&row[3])?,
        };
        key.validate()?;
        Ok(key)
    }

    pub fn read_turn(&self, key: &ModelKey, after_seq: u64, limit: u16) -> Result<TurnPage> {
        if !(1..=64).contains(&limit) {
            return Err(wire::LIMIT.into());
        }
        // 查询与分页共用一个事务快照。任何读取都不派发、不抢占授权、不写事件。
        self.db.transaction(|db| {
            self.check_key(key)?;
            if self.phase(key)? == "pending" { return Err(wire::UNAVAILABLE.into()); }
            let turn = self.summary(&key.turn_id)?;
            let last = turn.last_event_seq.parse::<u64>().map_err(|_| wire::UNAVAILABLE)?;
            if after_seq > last { return Err(wire::INVALID_REQUEST.into()); }
            let rows = db.query(
                "SELECT e.seq,CASE WHEN e.phase='succeeded' AND e.seq<=b.legacy_seq THEN 'needs_confirmation' ELSE e.phase END
                 FROM turn_event e JOIN turn_broker b USING(store_id,turn_id)
                 WHERE e.store_id=? AND e.turn_id=? AND e.seq>? ORDER BY e.seq LIMIT ?",
                &[self.slot(), json!(key.turn_id), json!(after_seq), json!(limit)],
            )?;
            let mut cursor = after_seq;
            let mut events = Vec::with_capacity(rows.len());
            for row in rows {
                cursor += 1;
                if row[0].as_u64() != Some(cursor) { return Err(wire::UNAVAILABLE.into()); }
                events.push(TurnEvent { seq: cursor.to_string(), phase: visible_phase(&text(&row[1])?)?.into() });
            }
            if cursor > last || (cursor < last && events.len() < usize::from(limit)) {
                return Err(wire::UNAVAILABLE.into());
            }
            Ok(TurnPage { turn, events, next_seq: cursor.to_string(), has_more: cursor < last })
        })
    }

    fn check_key(&self, key: &ModelKey) -> Result<()> {
        key.validate()?;
        if self.lookup_start(&key.start_request_id)? != *key {
            return Err(wire::CONFLICT.into());
        }
        Ok(())
    }

    fn phase(&self, key: &ModelKey) -> Result<String> {
        let rows = self.db.query(
            "SELECT phase FROM turn WHERE store_id=? AND turn_id=?",
            &self.ids(key),
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::NOT_FOUND.into());
        };
        text(&row[0])
    }

    fn transition(&self, key: &ModelKey, phase: &str) -> Result<()> {
        if self.phase(key)? == phase {
            return Ok(());
        }
        if matches!(phase, "succeeded" | "failed" | "cancelled") {
            self.db.run(
                "UPDATE turn_broker SET active_slot=NULL,stopped=1 WHERE store_id=? AND turn_id=?",
                &self.ids(key),
            )?;
        }
        self.db.run(
            "UPDATE turn SET phase=?,last_event_seq=last_event_seq+1 WHERE store_id=? AND turn_id=?
            AND last_event_seq<9223372036854775807",
            &[json!(phase), self.slot(), json!(key.turn_id)],
        )?;
        changed(&self.db)?;
        self.db.run(
            "INSERT INTO turn_event(store_id,turn_id,seq,phase)
            SELECT store_id,turn_id,last_event_seq,phase FROM turn WHERE store_id=? AND turn_id=?",
            &self.ids(key),
        )
    }

    fn require_complete(&self, key: &ModelKey, assistant: &str, result_hash: &str) -> Result<()> {
        let (model, _) = self.model(key)?;
        if model.result_hash.as_deref() != Some(result_hash) {
            return Err(wire::UNAVAILABLE.into());
        }
        let proof = self.db.query(
            "SELECT p.task,p.request_id,p.receipt_json,t.user_message_id
            FROM turn_publication p JOIN turn t USING(store_id,turn_id)
            WHERE p.store_id=? AND p.turn_id=? ORDER BY p.generation",
            &self.ids(key),
        )?;
        if proof.len() != 2 {
            return Err(wire::UNAVAILABLE.into());
        }
        for (row, task) in proof.iter().zip([TURN_START_TASK, TURN_RESULT_TASK]) {
            let expected = TurnReceipt {
                task,
                turn_id: key.turn_id.clone(),
                start_request_id: key.start_request_id.clone(),
                plan_hash: key.plan_hash.clone(),
                user_message_id: text(&row[3])?,
                assistant_message_id: (task == TURN_RESULT_TASK).then(|| assistant.into()),
                result_hash: (task == TURN_RESULT_TASK).then(|| result_hash.into()),
            };
            expected.validate()?;
            if row[0] != task || row[1] != key.start_request_id || row[2] != expected.to_json().to_string() {
                return Err(wire::UNAVAILABLE.into());
            }
        }
        Ok(())
    }

    fn summary(&self, turn_id: &str) -> Result<TurnSummary> {
        let rows = self.db.query(
            "SELECT start_request_id,plan_hash,phase,last_event_seq,assistant_message_id,result_hash
             FROM turn WHERE store_id=? AND turn_id=?",
            &[self.slot(), json!(turn_id)],
        )?;
        let [row] = rows.as_slice() else {
            return Err(wire::NOT_FOUND.into());
        };
        let phase = visible_phase(&text(&row[2])?)?;
        let (assistant_message_id, result_hash) = if phase == "succeeded" {
            // 已有终态也须能回查同一用户、助手、模型原字节及两笔发布记录。
            let key = self.model_key(turn_id, &text(&row[0])?, &text(&row[1])?)?;
            let assistant = text(&row[4])?;
            let result = text(&row[5])?;
            self.require_complete(&key, &assistant, &result)?;
            (Some(assistant), Some(result))
        } else {
            (None, None)
        };
        Ok(TurnSummary {
            turn_id: turn_id.into(),
            start_request_id: text(&row[0])?,
            plan_hash: text(&row[1])?,
            phase: phase.into(),
            last_event_seq: row[3].as_u64().ok_or(wire::UNAVAILABLE)?.to_string(),
            assistant_message_id,
            result_hash,
        })
    }
}

fn visible_phase(value: &str) -> Result<&'static str> {
    Ok(match value {
        // pending 只用于宿主内部创建意图；在用户消息确认之前绝不能对外回 queued。
        "pending" | "needs_confirmation" => "needs_confirmation",
        "queued" => "queued",
        "running" | "in_flight" => "running",
        "cancel_requested" => "cancel_requested",
        "succeeded" => "succeeded",
        "failed" => "failed",
        "cancelled" => "cancelled",
        _ => return Err(wire::UNAVAILABLE.into()),
    })
}

fn sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn text(value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}

fn changed(db: &Sqlite) -> Result<()> {
    if scalar(db, "SELECT changes()", &[])? == 1 {
        Ok(())
    } else {
        Err(wire::CONFLICT.into())
    }
}

fn scalar(db: &Sqlite, sql: &str, params: &[Value]) -> Result<i64> {
    db.query(sql, params)?
        .first()
        .and_then(|row| row.first())
        .and_then(Value::as_i64)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}

// 旧记录没有独立发布证明。保留原结果和历史序号，逐条核旧摘要；不从旧助手号推导消息已提交。
// v1 无结果表，遗留的 in_flight/成功记录只能等待核验。所有迁移一起提交或回滚。
fn migrate(db: &Sqlite, version: i64) -> Result<()> {
    db.exec(BROKER_SCHEMA)?;
    db.run("INSERT INTO turn_broker(store_id,turn_id,model_phase,outbound,usage_json,stopped,legacy_seq)
        SELECT store_id,turn_id,
            CASE WHEN phase IN ('queued','cancelled','failed') THEN phase ELSE 'needs_confirmation' END,
            CASE WHEN phase IN ('queued','cancelled') THEN 'none' ELSE 'possible' END,?,
            CASE WHEN phase IN ('cancel_requested','failed','cancelled') THEN 1 ELSE 0 END,last_event_seq FROM turn",
        &[json!(empty_usage(false).to_string())])?;
    if version == 2 {
        // 按主键顺序逐行处理，避免旧库累计的提案超过通用查询器的回读上限。
        let mut cursor = (String::new(), String::new());
        loop {
            let rows = db.query("SELECT r.store_id,r.turn_id,r.proposal_json,r.result_hash FROM turn_result r
                JOIN turn t ON r.store_id=t.store_id AND r.turn_id=t.turn_id AND r.model_call_id=t.model_call_id
                WHERE (r.store_id,r.turn_id)>(?,?) AND t.phase='succeeded' AND t.result_hash=r.result_hash
                ORDER BY r.store_id,r.turn_id LIMIT 1", &[json!(cursor.0),json!(cursor.1)])?;
            let [row] = rows.as_slice() else {
                break;
            };
            cursor = (text(&row[0])?, text(&row[1])?);
            let raw = checked_bytes(&text(&row[2])?, &text(&row[3])?)?;
            db.run_blob_bounded("UPDATE turn_broker SET model_phase='succeeded',outbound='accepted',result_hash=?,result_bytes=?
                WHERE store_id=? AND turn_id=?", &[row[3].clone(),Value::Null,row[0].clone(),row[1].clone()],
                2, &raw, MAX_PIPE_BYTES)?;
            changed(db)?;
        }
    }
    db.exec(
        "UPDATE turn SET phase=CASE WHEN phase='queued' THEN 'pending' ELSE 'needs_confirmation' END
            WHERE phase IN ('queued','in_flight','succeeded');
        PRAGMA user_version=3;",
    )
}
