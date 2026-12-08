use super::{
    DeviceJobs, Disposition, FixedJob, JobState, LABEL, PRINCIPAL, PURPOSE, Result, Source, decode,
    encode, hash_json, id, is_digest, need, now, strval, uuid_text,
};
use crate::core_host::CoreHost;
use serde_json::{Value, json};

const STAGE: &str = "publish";

fn hex(value: &Value, count: usize) -> bool {
    value.as_str().is_some_and(|s| {
        s.len() == count
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}

fn directory_id(value: &Value) -> bool {
    value.as_object().is_some_and(|m| m.len() == 2)
        && hex(&value["volumeSerial"], 16)
        && hex(&value["directoryFileId"], 32)
}

fn verify_evidence(value: &Value, scope: &Value, stage: &str, source: &Source) -> Result<Value> {
    let extra = match stage {
        "prepared" => None,
        "submitting" => Some("stagedId"),
        "known" => Some("directoryId"),
        _ => return Err("INVALID_MESSAGE".into()),
    };
    let input = value.as_object().ok_or("INVALID_MESSAGE")?;
    need(
        input.keys().all(|k| {
            matches!(k.as_str(), "target" | "manifestHash" | "scopeHash")
                || extra == Some(k.as_str())
        }),
        "INVALID_MESSAGE",
    )?;
    let target = &value["target"];
    need(
        target.as_object().is_some_and(|m| m.len() == 7)
            && target["scopeHash"] == *scope
            && target["projectId"] == source.project_id
            && target["branchId"] == source.branch_id
            && target["purpose"] == PURPOSE
            && is_digest(&target["scopeHash"])
            && hex(&target["volumeSerial"], 16)
            && hex(&target["directoryFileId"], 32)
            && target["leaf"].as_str().is_some_and(|leaf| {
                !leaf.is_empty()
                    && leaf.len() <= 1024
                    && leaf != "."
                    && leaf != ".."
                    && !leaf
                        .chars()
                        .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
                    && !leaf.ends_with(['.', ' '])
            })
            && is_digest(&value["manifestHash"]),
        "GRANT_INVALID",
    )?;
    if let Some(supplied) = input.get("scopeHash") {
        need(supplied == scope, "GRANT_INVALID")?;
    }
    let preimage = json!({"branchId":target["branchId"],"directoryFileId":target["directoryFileId"],"leaf":target["leaf"],
        "projectId":target["projectId"],"purpose":target["purpose"],"volumeSerial":target["volumeSerial"]});
    need(json!(hash_json(&preimage)?) == *scope, "GRANT_INVALID")?;
    let mut evidence = json!({"target":target,"manifestHash":value["manifestHash"]});
    if let Some(field) = extra {
        need(
            directory_id(&value[field]) && value[field]["volumeSerial"] == target["volumeSerial"],
            "EXTERNAL_EFFECT_MISMATCH",
        )?;
        evidence[field] = value[field].clone();
    }
    Ok(evidence)
}

fn same_effect(previous: &Value, new: &Value) -> Result<()> {
    need(
        previous["target"] == new["target"] && previous["manifestHash"] == new["manifestHash"],
        "EXTERNAL_EFFECT_MISMATCH",
    )
}

impl DeviceJobs {
    pub fn read(&self, job_id: &str) -> Result<JobState> {
        need(uuid_text(job_id), "INVALID_MESSAGE")?;
        let rows=self.journal.db.query("SELECT j.state,j.phase,j.recovery,e.state,e.receipt_json,j.options_json FROM jobs j LEFT JOIN external_effects e ON e.job_id=j.job_id AND e.stage_id='publish' WHERE j.job_id=? AND j.principal_scope_id=? AND j.kind='game_export' AND j.profile_id='h5-v1' AND EXISTS(SELECT 1 FROM save_capture_intents i JOIN artifact_handoff_audit a USING(handoff_id) WHERE a.artifact_job_id=j.job_id AND i.label=?)",
            &[json!(job_id),json!(PRINCIPAL),json!(LABEL)])?;
        need(rows.len() < 2, "JOB_STORE_CORRUPT")?;
        let row = rows.first().ok_or("NOT_FOUND")?;
        // 用作业已保存的选项辨认实际档位，恢复时不依赖当前安装。
        let options = decode(&row[5])?;
        let ruleset = strval(&options["targetRulesetHash"])?;
        let route_id = super::Route::from_ruleset(ruleset)
            .map_err(|_| "JOB_STORE_CORRUPT")?
            .id();
        let evidence = (!row[4].is_null()).then(|| decode(&row[4])).transpose()?;
        let mut effect = row[3].as_str();
        if effect == Some("known")
            && evidence
                .as_ref()
                .is_some_and(|v| v["outcome"] == "known_failure")
        {
            effect = Some("conflict");
        }
        Ok(JobState {
            job_id: job_id.into(),
            state: strval(&row[0])?.into(),
            phase: strval(&row[1])?.into(),
            route_id,
            recovery: strval(&row[2])?.into(),
            publish_state: effect.map(str::to_owned),
            publish_evidence: evidence,
        })
    }

    fn effect_scope(&self, job_id: &str) -> Result<(Value, String)> {
        let rows = self.journal.db.query(
            "SELECT output_grant_locator,state FROM jobs WHERE job_id=? AND principal_scope_id=?",
            &[json!(job_id), json!(PRINCIPAL)],
        )?;
        let row = rows.first().ok_or("NOT_FOUND")?;
        Ok((row[0].clone(), strval(&row[1])?.to_owned()))
    }

    pub fn publish_prepared(
        &mut self,
        source: &Source,
        job: &FixedJob,
        value: &Value,
    ) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        let (scope, state) = self.effect_scope(job_id)?;
        let evidence = verify_evidence(value, &scope, "prepared", source)?;
        let prior = self.read(job_id)?;
        if prior.publish_state.as_deref() == Some("prepared") {
            return need(
                prior.publish_evidence.as_ref() == Some(&evidence),
                "IDEMPOTENCY_CONFLICT",
            );
        }
        need(
            state == "RUNNING" && prior.publish_state.is_none(),
            "NOT_READY",
        )?;
        self.journal.db.transaction(|db| {
            db.run(
                "INSERT INTO job_stages VALUES(?,'publish',3,'PREPARED',0,1,0,?,NULL,NULL,'[]')",
                &[json!(job_id), evidence["manifestHash"].clone()],
            )?;
            db.run(
                "INSERT INTO external_effects VALUES(?,?,'publish','game_export',?,'prepared',?)",
                &[
                    json!(id()),
                    json!(job_id),
                    json!(encode(&evidence["target"])?),
                    json!(encode(&evidence)?),
                ],
            )
        })
    }

    pub fn publish_submitting(
        &mut self,
        source: &Source,
        job: &FixedJob,
        value: &Value,
    ) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        let (scope, state) = self.effect_scope(job_id)?;
        let evidence = verify_evidence(value, &scope, "submitting", source)?;
        let prior = self.read(job_id)?;
        if prior.publish_state.as_deref() == Some("submitting") {
            // 只读复核可对账，重复回调不能被误解为允许重放外部 rename。
            need(
                prior.publish_evidence.as_ref() == Some(&evidence),
                "IDEMPOTENCY_CONFLICT",
            )?;
            return Err("EXTERNAL_EFFECT_UNKNOWN".into());
        }
        need(
            state == "RUNNING" && prior.publish_state.as_deref() == Some("prepared"),
            "NOT_READY",
        )?;
        same_effect(
            prior.publish_evidence.as_ref().ok_or("JOB_STORE_CORRUPT")?,
            &evidence,
        )?;
        self.journal.db.transaction(|db|{
            db.run("UPDATE external_effects SET state='submitting',receipt_json=? WHERE job_id=? AND stage_id='publish'",
                &[json!(encode(&evidence)?),json!(job_id)])?;
            db.run("UPDATE job_stages SET state='COMMITTING',cancellable=0,attempt=1 WHERE job_id=? AND stage_id='publish'",
                &[json!(job_id)])?;
            db.run("UPDATE jobs SET state='COMMITTING',updated_at_ms=? WHERE job_id=?",
                &[json!(now()),json!(job_id)])
        })
    }

    pub(crate) fn publish_conflict(&mut self, source: &Source, job: &FixedJob) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        let prior = self.read(job_id)?;
        if prior.publish_state.as_deref() != Some("submitting") {
            return Ok(());
        }
        let mut evidence = prior.publish_evidence.ok_or("JOB_STORE_CORRUPT")?;
        // 同步无覆盖改名返回确知冲突时，目的地保留原目录，提交结果已知且失败。
        evidence["outcome"] = json!("known_failure");
        evidence["errorCode"] = json!("OUTPUT_CONFLICT");
        self.journal.db.transaction(|db| {
            db.run("UPDATE external_effects SET state='known',receipt_json=? WHERE job_id=? AND stage_id=?",
                &[json!(encode(&evidence)?),json!(job_id),json!(STAGE)])?;
            db.run("UPDATE job_stages SET state='FAILED',receipt_json=? WHERE job_id=? AND stage_id=?",
                &[json!(encode(&evidence)?),json!(job_id),json!(STAGE)])
        })
    }

    pub fn publish_known(&mut self, source: &Source, job: &FixedJob, value: &Value) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        self.record_known(source, job_id, value, false)
    }

    fn record_known(
        &self,
        source: &Source,
        job_id: &str,
        value: &Value,
        recovering: bool,
    ) -> Result<()> {
        let (scope, state) = self.effect_scope(job_id)?;
        let evidence = verify_evidence(value, &scope, "known", source)?;
        let prior = self.read(job_id)?;
        if prior.publish_state.as_deref() == Some("known") {
            return need(
                prior.publish_evidence.as_ref() == Some(&evidence),
                "IDEMPOTENCY_CONFLICT",
            );
        }
        need(
            if recovering {
                state == "NEEDS_USER" && prior.publish_state.as_deref() == Some("unknown")
            } else {
                state == "COMMITTING" && prior.publish_state.as_deref() == Some("submitting")
            },
            "NOT_READY",
        )?;
        let saved = prior.publish_evidence.as_ref().ok_or("JOB_STORE_CORRUPT")?;
        same_effect(saved, &evidence)?;
        need(
            saved["stagedId"] == evidence["directoryId"],
            "EXTERNAL_EFFECT_MISMATCH",
        )?;
        self.journal.db.transaction(|db|{
            db.run("UPDATE external_effects SET state='known',receipt_json=? WHERE job_id=? AND stage_id=?",
                &[json!(encode(&evidence)?),json!(job_id),json!(STAGE)])?;
            db.run("UPDATE job_stages SET state='SUCCEEDED',output_hash=?,receipt_json=? WHERE job_id=? AND stage_id=?",
                &[evidence["manifestHash"].clone(),json!(encode(&evidence)?),json!(job_id),json!(STAGE)])?;
            db.run("UPDATE jobs SET target_compatibility='format_checked',updated_at_ms=? WHERE job_id=?",
                &[json!(now()),json!(job_id)])
        })
    }

    pub fn recover_publication(
        &mut self,
        host: &mut CoreHost,
        source: &Source,
        job_id: &str,
        receipt: &Value,
    ) -> Result<()> {
        self.live(host, source)?;
        let owner = self.job_owner(source, job_id)?;
        need(owner[4] == 1, "SOURCE_STILL_NEEDED")?;
        let handoff = self.handoff_for_job(job_id)?;
        self.record_known(source, job_id, receipt, true)?;
        self.finish_job(host, source, job_id, &handoff, Disposition::Succeeded)
    }
}
