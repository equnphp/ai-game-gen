//! APK 导出作业的持久化：与 H5 共用同一个 jobs-v1 作业库与 jobs、job_stages、requests、plans、snapshot_owners 表。
//! 公开 `jobs.phase` 枚举不变（prepare/execute/recovery/terminal），细分的七个阶段记在 `job_stages.stage_id`，
//! 顺序与回执字段按 wiring.json。每个阶段在原作业表记录 attempt、输入输出摘要与回执；重启后按原请求和已封存实物对账。
use crate::job_store::{
    Result, digest, need, now,
    journal::{Journal, only, directory_lease, node},
    sqlite::{Sqlite, SqliteApi},
    uuid_text,
};
use crate::core_host::CoreHost;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub(crate) const PROFILE: &str = "apk-webview-v1";
pub(crate) const RULESET: &str =
    "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
/// 七个阶段的固定顺序；pure 表示不产生用户可见的外部效果。
pub(crate) const STAGES: [(&str, bool); 7] = [
    ("prepare", true),
    ("compile", true),
    ("project", true),
    ("assemble", true),
    ("sign", false),
    ("verify", true),
    ("publish", false),
];
const PRINCIPAL: &str = "a772f58f-fcee-46ca-8ac3-404f2228c984";
const WORKSPACE: &str = "19e213fb-d005-4ca9-803d-e4ba2a7b862b";
const SNAPSHOT_FIELDS: [&str; 6] = [
    "projectId",
    "branchId",
    "snapshotId",
    "headRevision",
    "manifestHash",
    "schemaCatalogHash",
];

/// 作业所属的来源绑定：工程、分支与目录来自保存协调器给出的固定快照。
#[derive(Clone, Debug)]
pub struct SourceBinding {
    pub project_id: String,
    pub branch_id: String,
    pub directory: String,
    pub host_instance_id: String,
    pub session_id: String,
    pub core_instance_id: String,
}

#[derive(Clone, Debug)]
pub struct JobRow {
    pub job_id: String,
    pub state: String,
    pub phase: String,
    pub recovery: String,
    pub snapshot: Value,
    /// 保留快照完成后才登记；之前为 None。
    pub consumer_id: Option<String>,
}

/// 已登记的计划：bridge 的 planId/planHash 与预检闭包摘要。
#[derive(Clone, Debug)]
pub struct PlanRow {
    pub plan_id: String,
    pub semantic_plan_hash: String,
    pub bridge_plan_id: String,
    pub bridge_plan_hash: String,
    pub source_closure_hash: String,
}

#[derive(Clone, Debug)]
pub struct StageRow {
    pub state: String,
    pub attempt: i64,
    pub input_hash: Option<String>,
    pub output_hash: Option<String>,
    pub receipt: Option<Value>,
    pub diagnostics: Value,
}

pub struct ApkJobs {
    journal: Journal,
    instance_id: String,
}

fn id() -> String {
    Uuid::new_v4().to_string()
}
fn text(value: &Value) -> Result<String> {
    value
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "JOB_STORE_CORRUPT".to_string())
}
fn optional_text(value: &Value) -> Result<Option<String>> {
    if value.is_null() {
        Ok(None)
    } else {
        text(value).map(Some)
    }
}
fn optional_json(value: &Value) -> Result<Option<Value>> {
    if value.is_null() {
        Ok(None)
    } else {
        serde_json::from_str(value.as_str().ok_or("JOB_STORE_CORRUPT")?)
            .map(Some)
            .map_err(|_| "JOB_STORE_CORRUPT".to_string())
    }
}
fn json_text(value: &Value) -> Result<String> {
    serde_json::to_string(value).map_err(|_| "INVALID_MESSAGE".to_string())
}

/// 固定快照六字段：与 H5 的引用形状一致。
pub fn valid_snapshot(snapshot: &Value) -> bool {
    SNAPSHOT_FIELDS.iter().all(|key| snapshot[*key].is_string())
        && uuid_text(snapshot["projectId"].as_str().unwrap_or_default())
        && uuid_text(snapshot["branchId"].as_str().unwrap_or_default())
        && uuid_text(snapshot["snapshotId"].as_str().unwrap_or_default())
        && snapshot["manifestHash"]
            .as_str()
            .is_some_and(|v| v.starts_with("sha256:") && v.len() == 71)
        && snapshot["schemaCatalogHash"]
            .as_str()
            .is_some_and(|v| v.starts_with("sha256:") && v.len() == 71)
}

/// 外层六字段与 APK 首片规则闭合；签名引用必须非空（字符串或对象）。
pub fn valid_options(options: &Value) -> bool {
    let credential = options.get("signingCredentialRef");
    options.as_object().is_some_and(|v| v.len() == 6)
        && options["targetProfileId"] == PROFILE
        && options["targetRulesetHash"] == RULESET
        && options["exportConfigDocumentId"]
            .as_str()
            .is_some_and(uuid_text)
        && options["buildType"] == "debug"
        && options["includeSourceMaps"] == false
        && credential.is_some_and(|v| {
            v.as_str().is_some_and(|s| !s.is_empty()) || v.as_object().is_some_and(|o| !o.is_empty())
        })
}

impl ApkJobs {
    /// 只核指定已完成作业与当前会话；宿主打开前仍须核原文件授权和字节。
    pub(crate) fn validate_published_job(host: &CoreHost, projects_root: &Path, project: &str, branch: &str, directory: &str, job: &str) -> Result<()> {
        need(uuid_text(project) && uuid_text(branch) && uuid_text(job)
            && !directory.is_empty() && !directory.contains(['/', '\\', '\0']), "INVALID_MESSAGE")?;
        let projects = std::path::absolute(projects_root).map_err(|_| "PATH_UNSAFE")?;
        let _projects = directory_lease(&projects)?;
        let dir = projects.parent().ok_or("PATH_UNSAFE")?.join("local-jobs");
        need(node(&dir, true)?, "NOT_FOUND")?;
        let _dir = directory_lease(&dir)?;
        let path = dir.join("jobs-v1.sqlite");
        need(node(&path, false)?, "NOT_FOUND")?;
        let api = SqliteApi::from_provider(host.sqlite_provider()?)?;
        // 禁止初始化或迁移，读取期间不接管当前作业的单写者锁。
        let db = Sqlite::open(api, &path, false, true)?;
        let rows = db.query("SELECT j.snapshot_json FROM jobs j JOIN source_bindings b ON b.binding_id=j.binding_id JOIN job_stages p ON p.job_id=j.job_id AND p.stage_id='publish' WHERE j.job_id=? AND j.kind='game_export' AND j.profile_id=? AND j.principal_scope_id=? AND b.principal_scope_id=? AND b.workspace_id=? AND b.project_id=? AND b.branch_id=? AND b.directory_name=? AND b.state IN('active','awaiting_project_reopen') AND j.state='SUCCEEDED' AND p.state='SUCCEEDED'",
            &[json!(job),json!(PROFILE),json!(PRINCIPAL),json!(PRINCIPAL),json!(WORKSPACE),json!(project),json!(branch),json!(directory)])?;
        need(rows.len() == 1, "NOT_FOUND")?;
        let snapshot: Value = serde_json::from_str(&text(&rows[0][0])?).map_err(|_| "JOB_STORE_CORRUPT")?;
        need(valid_snapshot(&snapshot) && snapshot["projectId"] == project && snapshot["branchId"] == branch, "JOB_STORE_CORRUPT")
    }
    pub fn open(host: &CoreHost, projects_root: &Path) -> Result<Self> {
        let projects = std::path::absolute(projects_root).map_err(|_| "PATH_UNSAFE".to_string())?;
        let provider = SqliteApi::from_provider(host.sqlite_provider()?)?;
        let journal = Journal::open(provider, &projects)?;
        Ok(Self {
            journal,
            instance_id: id(),
        })
    }
    pub fn artifact_root(&self) -> PathBuf {
        self.journal.path.with_file_name("artifacts")
    }

    /// 幂等登记 prepare。同一 requestId 且同一命令摘要返回原 job；正文不同返回 IDEMPOTENCY_CONFLICT。
    pub fn claim(
        &mut self,
        request_id: Uuid,
        source: &SourceBinding,
        snapshot: &Value,
        options: &Value,
        command: &Value,
    ) -> Result<(String, String)> {
        self.claim_with_retain(request_id, Uuid::new_v4(), source, snapshot, options, command)
    }

    /// 与 claim 相同，但保留请求号由调用方给定：调用方用同一请求号向 Core 固定快照，重启后按它查回原回执。
    #[allow(clippy::too_many_arguments)]
    pub fn claim_with_retain(
        &mut self,
        request_id: Uuid,
        retain_request_id: Uuid,
        source: &SourceBinding,
        snapshot: &Value,
        options: &Value,
        command: &Value,
    ) -> Result<(String, String)> {
        need(valid_snapshot(snapshot), "SNAPSHOT_VALIDATION_FAILED")?;
        need(valid_options(options), "TARGET_PROFILE_UNSUPPORTED")?;
        need(
            source.project_id == snapshot["projectId"].as_str().unwrap_or_default()
                && source.branch_id == snapshot["branchId"].as_str().unwrap_or_default(),
            "SNAPSHOT_MISMATCH",
        )?;
        let rid = request_id.to_string();
        let command_hash = digest(command.to_string().as_bytes());
        let db = &self.journal.db;
        let prior = db.query(
            "SELECT r.job_id,r.request_hash,o.retain_request_id FROM requests r JOIN jobs j USING(job_id) JOIN snapshot_owners o ON o.job_id=j.job_id AND o.owner_role='artifact_job' WHERE r.principal_scope_id=? AND r.request_id=? AND r.method='artifact.prepare'",
            &[json!(PRINCIPAL), json!(rid)],
        )?;
        if let Some(row) = prior.first() {
            need(row[1] == json!(command_hash), "IDEMPOTENCY_CONFLICT")?;
            return Ok((text(&row[0])?, text(&row[2])?));
        }
        let job = id();
        let owner = id();
        let binding_id = id();
        // 保留请求号随作业持久化：调用方用同一个 requestId 向 Core 固定快照，对账时据此查回原回执。
        let retain_id = retain_request_id.to_string();
        let snapshot_text = snapshot.to_string();
        db.transaction(|db| {
            let next = only(db, "SELECT next_job_ordinal FROM service_meta WHERE singleton=1", &[])?
                .as_i64()
                .and_then(|n| n.checked_add(1))
                .ok_or("LIMIT_EXCEEDED")?;
            db.run("UPDATE service_meta SET next_job_ordinal=? WHERE singleton=1", &[json!(next)])?;
            db.run(
                "INSERT INTO source_bindings(binding_id,principal_scope_id,workspace_id,project_id,branch_id,directory_name,host_instance_id,session_id,core_instance_id,core_protocol,state,created_at_ms) VALUES(?,?,?,?,?,?,?,?,?,'1.1','active',?)",
                &[
                    json!(binding_id),
                    json!(PRINCIPAL),
                    json!(WORKSPACE),
                    json!(source.project_id),
                    json!(source.branch_id),
                    json!(source.directory),
                    json!(source.host_instance_id),
                    json!(source.session_id),
                    json!(source.core_instance_id),
                    json!(now()),
                ],
            )?;
            db.run(
                "INSERT INTO jobs(job_id,origin_request_id,principal_scope_id,job_ordinal,kind,state,phase,binding_id,snapshot_json,profile_id,options_json,input_grants_json,output_grant_locator,cancel_requested,recovery,target_compatibility,created_at_ms,updated_at_ms) VALUES(?,?,?,?,'game_export','PREPARED','prepare',?,?,?,?,'[]',NULL,0,'none','not_checked',?,?)",
                &[
                    json!(job),
                    json!(rid),
                    json!(PRINCIPAL),
                    json!(next),
                    json!(binding_id),
                    json!(snapshot_text),
                    json!(PROFILE),
                    json!(options.to_string()),
                    json!(now()),
                    json!(now()),
                ],
            )?;
            for (ordinal, (stage, pure)) in STAGES.iter().enumerate() {
                // SQLite 包装只绑定整数、文本与空值：布尔以 0/1 写入 STRICT 列。
                db.run(
                    "INSERT INTO job_stages(job_id,stage_id,ordinal,state,pure,cancellable,attempt,input_hash,output_hash,receipt_json,diagnostics_json) VALUES(?,?,?,'PREPARED',?,1,0,NULL,NULL,NULL,'[]')",
                    &[json!(job), json!(stage), json!(ordinal as i64), json!(i64::from(*pure))],
                )?;
            }
            db.run(
                "INSERT INTO requests(principal_scope_id,request_id,method,request_hash,job_id,plan_id,status,response_json,created_at_ms,updated_at_ms) VALUES(?,?,'artifact.prepare',?,?,NULL,'pending',NULL,?,?)",
                &[json!(PRINCIPAL), json!(rid), json!(command_hash), json!(job), json!(now()), json!(now())],
            )?;
            db.run(
                "INSERT INTO snapshot_owners(owner_id,job_id,binding_id,owner_role,snapshot_json,consumer_id,retain_request_id,release_request_id,state,source_needed,bridge_closed,created_at_ms,updated_at_ms) VALUES(?,?,?,'artifact_job',?,NULL,?,NULL,'retain_pending',1,1,?,?)",
                &[json!(owner), json!(job), json!(binding_id), json!(snapshot_text), json!(retain_id), json!(now()), json!(now())],
            )?;
            Ok(())
        })?;
        Ok((job, retain_id))
    }

    pub fn job(&self, job_id: &str) -> Result<JobRow> {
        let rows = self.journal.db.query(
            "SELECT j.state,j.phase,j.recovery,j.snapshot_json,o.consumer_id FROM jobs j JOIN snapshot_owners o ON o.job_id=j.job_id AND o.owner_role='artifact_job' WHERE j.job_id=? AND j.kind='game_export' AND j.profile_id=?",
            &[json!(job_id), json!(PROFILE)],
        )?;
        let row = rows.first().ok_or("NOT_FOUND")?;
        Ok(JobRow {
            job_id: job_id.to_owned(),
            state: text(&row[0])?,
            phase: text(&row[1])?,
            recovery: text(&row[2])?,
            snapshot: serde_json::from_str(&text(&row[3])?).map_err(|_| "JOB_STORE_CORRUPT".to_string())?,
            consumer_id: optional_text(&row[4])?,
        })
    }

    pub fn plan(&self, job_id: &str) -> Result<PlanRow> {
        let rows = self.journal.db.query(
            "SELECT plan_id,semantic_plan_hash,plan_json,bridge_plan_id,bridge_plan_hash FROM plans WHERE job_id=? AND state IN('prepared','started')",
            &[json!(job_id)],
        )?;
        let row = rows.first().ok_or("PLAN_STALE")?;
        let plan: Value = serde_json::from_str(&text(&row[2])?).map_err(|_| "JOB_STORE_CORRUPT".to_string())?;
        Ok(PlanRow {
            plan_id: text(&row[0])?,
            semantic_plan_hash: text(&row[1])?,
            bridge_plan_id: text(&row[3])?,
            bridge_plan_hash: text(&row[4])?,
            source_closure_hash: plan["sourceClosureHash"].as_str().ok_or("JOB_STORE_CORRUPT")?.to_owned(),
        })
    }

    pub fn stage(&self, job_id: &str, stage: &str) -> Result<StageRow> {
        need(STAGES.iter().any(|(id, _)| *id == stage), "INVALID_MESSAGE")?;
        let rows = self.journal.db.query(
            "SELECT state,attempt,input_hash,output_hash,receipt_json,diagnostics_json FROM job_stages WHERE job_id=? AND stage_id=?",
            &[json!(job_id), json!(stage)],
        )?;
        let row = rows.first().ok_or("NOT_FOUND")?;
        Ok(StageRow {
            state: text(&row[0])?,
            attempt: row[1].as_i64().ok_or("JOB_STORE_CORRUPT")?,
            input_hash: optional_text(&row[2])?,
            output_hash: optional_text(&row[3])?,
            receipt: optional_json(&row[4])?,
            diagnostics: serde_json::from_str(&text(&row[5])?).map_err(|_| "JOB_STORE_CORRUPT".to_string())?,
        })
    }

    // 在发布效果产生之前，把原 attempt、effect 和已验签字节绑定到同一持久阶段。
    pub(crate) fn bind_publish_effect(&mut self, job_id: &str, attempt: i64, effect: &str, signed: &Value) -> Result<()> {
        need(uuid_text(effect) && attempt > 0, "INVALID_MESSAGE")?;
        let sign = self.stage(job_id, "sign")?;
        let verify = self.stage(job_id, "verify")?;
        let sign_receipt = sign.receipt.ok_or("NOT_READY")?;
        let verify_receipt = verify.receipt.ok_or("NOT_READY")?;
        let sha = signed["signedApkSha256"].as_str().ok_or("NOT_READY")?;
        let bytes = signed["signedApkBytes"].as_u64().filter(|n| *n > 0 && *n <= 268_435_456).ok_or("NOT_READY")?;
        need(sha.len() == 71 && sha.starts_with("sha256:") && sha[7..].bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "INVALID_MESSAGE")?;
        need(sign.state == "SUCCEEDED" && verify.state == "SUCCEEDED" && sign.output_hash.as_deref() == Some(sha)
            && verify.output_hash.as_deref() == Some(sha) && sign_receipt["signedApkSha256"] == sha
            && sign_receipt["signedApkBytes"] == bytes && verify_receipt["signedApkSha256"] == sha
            && verify_receipt["signedApkBytes"] == bytes, "SAF_SIGNED_MISMATCH")?;
        let intent = json!({"schema":"gg-apk-private-publish-intent/1", "effectId":effect,
            "attempt":attempt, "signedApkSha256":sha, "signedApkBytes":bytes});
        let db = &self.journal.db;
        db.transaction(|db| {
            db.run("UPDATE job_stages SET receipt_json=? WHERE job_id=? AND stage_id='publish' AND state='RUNNING' AND attempt=? AND input_hash=? AND receipt_json IS NULL",
                &[json!(intent.to_string()), json!(job_id), json!(attempt), json!(digest(sha.as_bytes()))])?;
            need(only(db, "SELECT changes()", &[])?.as_i64() == Some(1), "SAF_EFFECT_CONFLICT")
        })
    }

    // 只允许活动工程和分支读取原 effect；历史无绑定记录时绝不猜测或新建。
    pub(crate) fn publish_recovery(&self, job_id: &str, project: &str, branch: &str) -> Result<Value> {
        need(uuid_text(job_id) && uuid_text(project) && uuid_text(branch), "INVALID_MESSAGE")?;
        let rows = self.journal.db.query("SELECT j.snapshot_json FROM jobs j JOIN source_bindings b ON b.binding_id=j.binding_id WHERE j.job_id=? AND j.kind='game_export' AND j.profile_id=? AND j.principal_scope_id=? AND b.principal_scope_id=? AND b.workspace_id=? AND b.project_id=? AND b.branch_id=? AND b.state='active'",
            &[json!(job_id), json!(PROFILE), json!(PRINCIPAL), json!(PRINCIPAL), json!(WORKSPACE), json!(project), json!(branch)])?;
        need(rows.len() == 1, "SAF_JOB_SCOPE_MISMATCH")?;
        let snapshot: Value = serde_json::from_str(&text(&rows[0][0])?).map_err(|_| "JOB_STORE_CORRUPT")?;
        need(snapshot["projectId"] == project && snapshot["branchId"] == branch, "SAF_JOB_SCOPE_MISMATCH")?;
        let publish = self.stage(job_id, "publish")?;
        need(matches!(publish.state.as_str(), "RUNNING" | "FAILED"), "NOT_READY")?;
        let intent = publish.receipt.ok_or("SAF_EFFECT_UNBOUND")?;
        let effect = intent["effectId"].as_str().filter(|v| uuid_text(v)).ok_or("SAF_EFFECT_UNBOUND")?;
        let sha = intent["signedApkSha256"].as_str().ok_or("SAF_EFFECT_UNBOUND")?;
        let bytes = intent["signedApkBytes"].as_u64().filter(|n| *n > 0 && *n <= 268_435_456).ok_or("SAF_EFFECT_UNBOUND")?;
        need(sha.len() == 71 && sha.starts_with("sha256:") && sha[7..].bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "SAF_EFFECT_UNBOUND")?;
        need(intent["schema"] == "gg-apk-private-publish-intent/1" && intent["attempt"] == publish.attempt
            && publish.input_hash.as_deref() == Some(digest(sha.as_bytes()).as_str()), "SAF_EFFECT_UNBOUND")?;
        let sign = self.stage(job_id, "sign")?;
        let verify = self.stage(job_id, "verify")?;
        let s = sign.receipt.ok_or("NOT_READY")?;
        let v = verify.receipt.ok_or("NOT_READY")?;
        need(sign.state == "SUCCEEDED" && verify.state == "SUCCEEDED" && sign.output_hash.as_deref() == Some(sha)
            && verify.output_hash.as_deref() == Some(sha) && s["signedApkSha256"] == sha
            && s["signedApkBytes"] == bytes && v["signedApkSha256"] == sha && v["signedApkBytes"] == bytes,
            "SAF_SIGNED_MISMATCH")?;
        Ok(json!({"jobId":job_id,"effectId":effect,"attempt":publish.attempt,"signedApkSha256":sha,"signedApkBytes":bytes}))
    }

    // 正常成功与对账共用原 effect 的事务结清；重复相同成功只读原回执。
    pub(crate) fn finish_publish_normal(&mut self, job_id: &str, attempt: i64, effect: &str, signed: &Value, receipt: &Value) -> Result<()> {
        let job = self.job(job_id)?;
        let project = job.snapshot["projectId"].as_str().ok_or("JOB_STORE_CORRUPT")?;
        let branch = job.snapshot["branchId"].as_str().ok_or("JOB_STORE_CORRUPT")?;
        let stage = self.stage(job_id, "publish")?;
        if stage.state == "SUCCEEDED" {
            let rows = self.journal.db.query("SELECT 1 FROM jobs j JOIN source_bindings b ON b.binding_id=j.binding_id WHERE j.job_id=? AND j.kind='game_export' AND j.profile_id=? AND j.principal_scope_id=? AND b.principal_scope_id=? AND b.workspace_id=? AND b.project_id=? AND b.branch_id=? AND b.state='active'",
                &[json!(job_id),json!(PROFILE),json!(PRINCIPAL),json!(PRINCIPAL),json!(WORKSPACE),json!(project),json!(branch)])?;
            need(rows.len() == 1 && job.state == "SUCCEEDED" && stage.attempt == attempt
                && receipt["effectId"] == effect && stage.receipt.as_ref() == Some(receipt)
                && receipt["readbackSha256"] == signed["signedApkSha256"]
                && receipt["readbackBytes"] == signed["signedApkBytes"], "SAF_EFFECT_CONFLICT")?;
            return Ok(());
        }
        let expected = match self.publish_recovery(job_id, project, branch) {
            Ok(value) => value,
            Err(code) if code == "NOT_READY" && self.stage(job_id, "publish")?.state == "SUCCEEDED" => {
                return self.finish_publish_normal(job_id, attempt, effect, signed, receipt);
            }
            Err(code) => return Err(code),
        };
        need(expected["attempt"] == attempt && expected["effectId"] == effect
            && expected["signedApkSha256"] == signed["signedApkSha256"]
            && expected["signedApkBytes"] == signed["signedApkBytes"] && receipt["effectId"] == effect,
            "SAF_EFFECT_CONFLICT")?;
        let reply = json!({"ok":true,"state":"verified","effectId":effect,"attempt":attempt,
            "readbackSha256":receipt["readbackSha256"],"readbackBytes":receipt["readbackBytes"],
            "outputScopeHash":receipt["outputScopeHash"],"documentIdentity":receipt["documentIdentity"]});
        match self.finish_publish_recovery(job_id, project, branch, &expected, &reply) {
            Err(code) if code == "NOT_READY" && self.stage(job_id, "publish")?.state == "SUCCEEDED" =>
                self.finish_publish_normal(job_id, attempt, effect, signed, receipt),
            result => result,
        }
    }

    // 对账结果与当前原 effect 完全一致时，才在同一事务结清发布阶段与作业。
    pub(crate) fn finish_publish_recovery(&mut self, job_id: &str, project: &str, branch: &str, expected: &Value, reply: &Value) -> Result<()> {
        need(reply["ok"] == true && reply["state"] == "verified" && reply["effectId"] == expected["effectId"]
            && reply["attempt"] == expected["attempt"] && reply["readbackSha256"] == expected["signedApkSha256"]
            && reply["readbackBytes"] == expected["signedApkBytes"], "SAF_RECONCILE_MISMATCH")?;
        let hash = expected["signedApkSha256"].as_str().ok_or("SAF_RECONCILE_MISMATCH")?;
        let scope = reply["outputScopeHash"].as_str().ok_or("SAF_RECONCILE_MISMATCH")?;
        need(scope.len() == 71 && scope.starts_with("sha256:") && scope[7..].bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "SAF_RECONCILE_MISMATCH")?;
        let name = reply["documentIdentity"]["name"].as_str().filter(|n| !n.contains("://")).ok_or("SAF_RECONCILE_MISMATCH")?;
        need(reply["documentIdentity"]["bytes"] == expected["signedApkBytes"], "SAF_RECONCILE_MISMATCH")?;
        let receipt = json!({"effectId":expected["effectId"],"outputScopeHash":scope,"documentIdentity":{"name":name,"bytes":expected["signedApkBytes"]},
            "expectedSha256":hash,"expectedBytes":expected["signedApkBytes"],"readbackSha256":hash,"readbackBytes":expected["signedApkBytes"]});
        let db = &self.journal.db;
        db.transaction(|db| {
            need(&self.publish_recovery(job_id, project, branch)? == expected, "SAF_EFFECT_CONFLICT")?;
            db.run("UPDATE job_stages SET state='SUCCEEDED',output_hash=?,receipt_json=?,diagnostics_json='[]' WHERE job_id=? AND stage_id='publish' AND state IN('RUNNING','FAILED') AND attempt=?",
                &[json!(hash), json!(receipt.to_string()), json!(job_id), expected["attempt"].clone()])?;
            need(only(db, "SELECT changes()", &[])?.as_i64() == Some(1), "SAF_EFFECT_CONFLICT")?;
            db.run("UPDATE jobs SET state='SUCCEEDED',phase='terminal',recovery='none',updated_at_ms=? WHERE job_id=?", &[json!(now()),json!(job_id)])
        })
    }

    /// 保留快照完成：登记 Core 返回的 consumer，之后才允许进入 execute。保留请求号以登记时的那一个为准。
    pub fn retained(&mut self, job_id: &str, retain_request_id: &str, consumer_id: &str) -> Result<()> {
        need(uuid_text(consumer_id) && uuid_text(retain_request_id), "INVALID_MESSAGE")?;
        self.journal.db.run(
            "UPDATE snapshot_owners SET consumer_id=?,state='active',updated_at_ms=? WHERE job_id=? AND owner_role='artifact_job' AND retain_request_id=? AND state='retain_pending'",
            &[json!(consumer_id), json!(now()), json!(job_id), json!(retain_request_id)],
        )?;
        let owner = self.journal.db.query(
            "SELECT consumer_id,state FROM snapshot_owners WHERE job_id=? AND owner_role='artifact_job'",
            &[json!(job_id)],
        )?;
        // UPDATE 影响行数为零时（请求号不符）不能推进作业。
        need(
            owner.first().is_some_and(|row| row[0] == json!(consumer_id) && row[1] == "active"),
            "RETAIN_REQUEST_MISMATCH",
        )?;
        self.set_phase(job_id, "QUEUED", "prepare", "none")
    }

    /// 开始一个阶段：只有前一阶段已成功、当前阶段尚未完成时才进入 RUNNING，并递增 attempt。
    pub fn begin(&mut self, job_id: &str, stage: &str, input_hash: &str) -> Result<i64> {
        let index = STAGES.iter().position(|(id, _)| *id == stage).ok_or("INVALID_MESSAGE")?;
        if index > 0 {
            need(self.stage(job_id, STAGES[index - 1].0)?.state == "SUCCEEDED", "NOT_READY")?;
        } else {
            // 首个阶段必须等保留快照完成（作业离开 PREPARED）后才能开始。
            need(self.job(job_id)?.state != "PREPARED", "NOT_READY")?;
        }
        let current = self.stage(job_id, stage)?;
        need(
            matches!(current.state.as_str(), "PREPARED" | "QUEUED" | "NEEDS_USER"),
            "NOT_READY",
        )?;
        self.journal.db.run(
            "UPDATE job_stages SET state='RUNNING',attempt=attempt+1,input_hash=?,output_hash=NULL,receipt_json=NULL,diagnostics_json='[]' WHERE job_id=? AND stage_id=?",
            &[json!(input_hash), json!(job_id), json!(stage)],
        )?;
        self.set_phase(job_id, "RUNNING", "execute", "none")?;
        Ok(current.attempt + 1)
    }

    /// 阶段成功：回执与输出摘要在同一事务登记；最后一个阶段成功时作业进入 terminal/SUCCEEDED。
    pub fn finish(&mut self, job_id: &str, stage: &str, output_hash: &str, receipt: &Value) -> Result<()> {
        need(receipt.is_object(), "INVALID_MESSAGE")?;
        self.journal.db.run(
            "UPDATE job_stages SET state='SUCCEEDED',output_hash=?,receipt_json=? WHERE job_id=? AND stage_id=? AND state='RUNNING'",
            &[json!(output_hash), json!(receipt.to_string()), json!(job_id), json!(stage)],
        )?;
        if stage == STAGES[STAGES.len() - 1].0 {
            self.set_phase(job_id, "SUCCEEDED", "terminal", "none")?;
        } else {
            self.set_phase(job_id, "QUEUED", "execute", "none")?;
        }
        Ok(())
    }

    /// 阶段失败：签名与发布的未知结果按 reconcile 恢复，其余失败停在 terminal。
    pub fn fail(&mut self, job_id: &str, stage: &str, diagnostics: &Value, unknown_effect: bool) -> Result<()> {
        need(diagnostics.is_array(), "INVALID_MESSAGE")?;
        self.journal.db.run(
            "UPDATE job_stages SET state='FAILED',diagnostics_json=? WHERE job_id=? AND stage_id=?",
            &[json!(diagnostics.to_string()), json!(job_id), json!(stage)],
        )?;
        if unknown_effect {
            self.set_phase(job_id, "NEEDS_USER", "recovery", "reconcile")
        } else {
            self.set_phase(job_id, "FAILED", "terminal", "none")
        }
    }

    /// 计划登记：bridge 的 planId/planHash 与来源闭包摘要随同一次 prepare 固定；过期时间沿 H5 的十分钟。
    pub fn record_plan(
        &mut self,
        job_id: &str,
        plan_id: &str,
        semantic_plan_hash: &str,
        plan: &Value,
        component_set_hash: &str,
        bridge_plan_id: &str,
        bridge_plan_hash: &str,
    ) -> Result<()> {
        let expires = now() + 600_000;
        self.journal.db.run(
            "INSERT INTO plans(plan_id,job_id,semantic_plan_hash,plan_json,source_input_hash,component_set_hash,expires_at_ms,expires_service_instance_id,state,bridge_plan_id,bridge_plan_hash) VALUES(?,?,?,?,?,?,?,?,'prepared',?,?)",
            &[
                json!(plan_id),
                json!(job_id),
                json!(semantic_plan_hash),
                json!(plan.to_string()),
                json!(digest(plan.to_string().as_bytes())),
                json!(component_set_hash),
                json!(expires),
                json!(self.instance_id),
                json!(bridge_plan_id),
                json!(bridge_plan_hash),
            ],
        )?;
        Ok(())
    }

    /// 原请求结果：同一 requestId 的回执只写一次，正文不同返回 IDEMPOTENCY_CONFLICT；重启后按它对账而不重放。
    pub fn record_reply(
        &mut self,
        job_id: &str,
        request_id: &str,
        method: &str,
        request_hash: &str,
        reply: &Value,
    ) -> Result<()> {
        let ok = reply["ok"].as_bool().ok_or("INVALID_MESSAGE")?;
        let status = if ok { "succeeded" } else { "failed" };
        let db = &self.journal.db;
        db.transaction(|db| {
            let prior = db.query(
                "SELECT request_hash,status FROM requests WHERE principal_scope_id=? AND request_id=?",
                &[json!(PRINCIPAL), json!(request_id)],
            )?;
            match prior.first() {
                Some(row) => {
                    need(row[0] == json!(request_hash), "IDEMPOTENCY_CONFLICT")?;
                    need(row[1] == "pending" || row[1] == json!(status), "IDEMPOTENCY_CONFLICT")?;
                    db.run(
                        "UPDATE requests SET status=?,response_json=?,updated_at_ms=? WHERE principal_scope_id=? AND request_id=?",
                        &[json!(status), json!(reply.to_string()), json!(now()), json!(PRINCIPAL), json!(request_id)],
                    )
                }
                None => db.run(
                    "INSERT INTO requests(principal_scope_id,request_id,method,request_hash,job_id,plan_id,status,response_json,created_at_ms,updated_at_ms) VALUES(?,?,?,?,?,NULL,?,?,?,?)",
                    &[
                        json!(PRINCIPAL),
                        json!(request_id),
                        json!(method),
                        json!(request_hash),
                        json!(job_id),
                        json!(status),
                        json!(reply.to_string()),
                        json!(now()),
                        json!(now()),
                    ],
                ),
            }
        })
    }

    pub fn reply(&self, request_id: &str) -> Result<Option<Value>> {
        let rows = self.journal.db.query(
            "SELECT status,response_json FROM requests WHERE principal_scope_id=? AND request_id=?",
            &[json!(PRINCIPAL), json!(request_id)],
        )?;
        match rows.first() {
            None => Ok(None),
            Some(row) => Ok(Some(json!({"status":row[0],"reply":optional_json(&row[1])?}))),
        }
    }

    fn set_phase(&mut self, job_id: &str, state: &str, phase: &str, recovery: &str) -> Result<()> {
        self.journal.db.run(
            "UPDATE jobs SET state=?,phase=?,recovery=?,updated_at_ms=? WHERE job_id=?",
            &[json!(state), json!(phase), json!(recovery), json!(now()), json!(job_id)],
        )?;
        Ok(())
    }
}
