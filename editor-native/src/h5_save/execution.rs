use super::{
    CompiledBlock, DeviceJobs, FixedJob, JobState, PRINCIPAL, Result, Source, decimal, encode,
    hash_json, is_digest, need, now, strval, uuid_value,
};
use serde_json::{Value, json};

impl DeviceJobs {
    pub(crate) fn plan_status(&self, plan_id: &str, plan_hash: &str) -> Result<JobState> {
        let rows=self.journal.db.query("SELECT p.job_id,p.semantic_plan_hash FROM plans p JOIN jobs j USING(job_id) WHERE plan_id=? AND j.principal_scope_id=?",
            &[json!(plan_id),json!(PRINCIPAL)])?;
        let row = rows.first().ok_or("NOT_READY")?;
        need(row[1] == plan_hash, "PLAN_STALE")?;
        self.read(strval(&row[0])?)
    }

    pub(crate) fn list_recovery(&self, source: &Source) -> Result<Vec<JobState>> {
        self.scope(source)?;
        let rows=self.journal.db.query("SELECT j.job_id FROM jobs j JOIN source_bindings b ON b.binding_id=j.binding_id JOIN save_capture_intents i ON i.artifact_job_id=j.job_id WHERE j.principal_scope_id=? AND j.kind='game_export' AND j.profile_id='h5-v1' AND j.state='NEEDS_USER' AND b.workspace_id=? AND b.project_id=? AND b.branch_id=? AND b.directory_name=? AND i.label=? ORDER BY j.job_ordinal DESC LIMIT 64",
            &[json!(PRINCIPAL),json!(super::WORKSPACE),json!(source.project_id),json!(source.branch_id),json!(source.directory),json!(super::LABEL)])?;
        rows.iter().map(|row| self.read(strval(&row[0])?)).collect()
    }

    pub(crate) fn work_attempt(&self, job_id: &str) -> Result<Option<String>> {
        self.read(job_id)?;
        let rows = self.journal.db.query(
            "SELECT receipt_json FROM job_stages WHERE job_id=? AND stage_id='package'",
            &[json!(job_id)],
        )?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        if row[0].is_null() {
            return Ok(None);
        }
        let value = super::decode(&row[0])?;
        let attempt = &value["attemptId"];
        need(uuid_value(attempt), "JOB_STORE_CORRUPT")?;
        Ok(Some(strval(attempt)?.to_owned()))
    }

    pub(crate) fn expire_plan(&self, job_id: &str) -> Result<()> {
        self.read(job_id)?;
        self.journal.db.run(
            "UPDATE plans SET state='expired' WHERE job_id=? AND state='prepared'",
            &[json!(job_id)],
        )
    }

    pub(crate) fn abandon_recovery(
        &mut self,
        host: &mut crate::core_host::CoreHost,
        source: &Source,
        job_id: &str,
    ) -> Result<()> {
        self.live(host, source)?;
        self.job_owner(source, job_id)?;
        let state = self.read(job_id)?;
        // 只有提交前失效的旧计划可主动结束，外部结果未知仍须回读举证。
        need(
            state.state == "NEEDS_USER"
                && state.recovery == "awaiting_grant"
                && matches!(state.publish_state.as_deref(), None | Some("prepared")),
            "TOO_LATE",
        )?;
        self.expire_plan(job_id)?;
        let handoff = self.handoff_for_job(job_id)?;
        self.finish_job(
            host,
            source,
            job_id,
            &handoff,
            super::Disposition::Cancelled,
        )
    }

    pub(crate) fn hold_bridge(&mut self, source: &Source, job: &FixedJob) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        let owner = self.job_owner(source, job_id)?;
        need(
            owner[3] == "active" && owner[4] == 1 && owner[5] == 1 && owner[8] == "PREPARED",
            "NOT_READY",
        )?;
        // 将内存 context 的意图先登记，崩溃恢复只能在原进程失去写锁后接管。
        self.journal.db.run(
            "UPDATE snapshot_owners SET bridge_closed=0,updated_at_ms=? WHERE owner_id=?",
            &[json!(now()), owner[0].clone()],
        )
    }

    pub(crate) fn freeze_plan(
        &mut self,
        source: &Source,
        job: &FixedJob,
        plan: &Value,
    ) -> Result<String> {
        let job_id = self.verify_job(source, job)?;
        let id = &plan["planId"];
        need(
            uuid_value(id)
                && plan["snapshot"] == job.snapshot
                && plan["jobId"] == job_id
                && is_digest(&plan["sourceClosureHash"])
                && is_digest(&plan["componentSetHash"])
                && uuid_value(&plan["bridgePlanId"])
                && is_digest(&plan["bridgePlanHash"]),
            "INVALID_MESSAGE",
        )?;
        let hash = hash_json(plan)?;
        let db = &self.journal.db;
        let expires = now().checked_add(600_000).ok_or("LIMIT_EXCEEDED")?;
        db.transaction(|db| {
            let row = db.query("SELECT j.origin_request_id,r.status,j.output_grant_locator FROM jobs j JOIN requests r ON r.job_id=j.job_id AND r.request_id=j.origin_request_id WHERE j.job_id=? AND j.principal_scope_id=? AND j.state='PREPARED' AND r.method='artifact.prepare'",
                &[json!(job_id),json!(PRINCIPAL)])?;
            let row = row.first().ok_or("NOT_READY")?;
            need(matches!(strval(&row[1])?, "pending" | "unknown") && row[2] == plan["outputScopeHash"], "GRANT_INVALID")?;
            let response = json!({"protocolVersion":"1.0","requestId":row[0],"ok":true,"data":{"plan":plan,"planHash":hash}});
            db.run("INSERT INTO plans VALUES(?,?,?,?,?,?,?,?,?,?,'prepared')",
                &[id.clone(),json!(job_id),json!(hash),json!(encode(plan)?),plan["sourceClosureHash"].clone(),plan["componentSetHash"].clone(),
                    json!(expires),json!(self.instance_id),plan["bridgePlanId"].clone(),plan["bridgePlanHash"].clone()])?;
            db.run("INSERT INTO job_stages VALUES(?,'prepare',0,'SUCCEEDED',1,1,1,?,?,NULL,?)",
                &[json!(job_id),plan["sourceClosureHash"].clone(),json!(hash),json!(encode(&plan["diagnostics"])?)])?;
            db.run("UPDATE requests SET plan_id=?,status='succeeded',response_json=?,updated_at_ms=? WHERE request_id=? AND principal_scope_id=?",
                &[id.clone(),json!(encode(&response)?),json!(now()),row[0].clone(),json!(PRINCIPAL)])
        })?;
        Ok(hash)
    }

    pub(crate) fn start_plan(
        &mut self,
        source: &Source,
        job: &FixedJob,
        plan_id: &str,
        plan_hash: &str,
    ) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        let db = &self.journal.db;
        db.transaction(|db| {
            let owner = self.job_owner(source, job_id)?;
            need(owner[3]=="active" && owner[4]==0 && owner[5]==1 && owner[8]=="PREPARED", "NOT_READY")?;
            let rows = db.query("SELECT semantic_plan_hash,expires_at_ms,expires_service_instance_id,state FROM plans WHERE plan_id=? AND job_id=?",
                &[json!(plan_id),json!(job_id)])?;
            let row = rows.first().ok_or("PLAN_STALE")?;
            need(row[0]==plan_hash && row[1].as_i64().is_some_and(|v|v>now())
                && row[2]==self.instance_id && row[3]=="prepared", "PLAN_STALE")?;
            db.run("UPDATE plans SET state='started' WHERE plan_id=?",&[json!(plan_id)])?;
            db.run("UPDATE jobs SET state='RUNNING',phase='execute',updated_at_ms=? WHERE job_id=?", &[json!(now()),json!(job_id)])?;
            db.run("INSERT INTO job_stages VALUES(?,'compile',1,'RUNNING',1,1,1,?,NULL,NULL,'[]')", &[json!(job_id),json!(plan_hash)])
        })
    }

    pub(crate) fn compiled(
        &mut self,
        source: &Source,
        job: &FixedJob,
        artifact: &Value,
        blocks: &[CompiledBlock],
        attempt_id: &str,
    ) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        need(super::uuid_text(attempt_id), "INVALID_MESSAGE")?;
        let owner = self.job_owner(source, job_id)?;
        need(
            owner[8] == "RUNNING"
                && uuid_value(&artifact["artifactId"])
                && artifact["kind"] == "runtime_bundle"
                && is_digest(&artifact["manifestHash"])
                && artifact["contentHash"] == artifact["manifestHash"],
            "ARTIFACT_CONTRACT_VIOLATION",
        )?;
        let bytes = strval(&artifact["bytes"])?;
        decimal(bytes)?;
        let db = &self.journal.db;
        let artifact_id = &artifact["artifactId"];
        db.transaction(|db| {
            let states = db.query("SELECT state FROM job_stages WHERE job_id=? AND stage_id='compile'",&[json!(job_id)])?;
            need(states==vec![vec![json!("RUNNING")]], "NOT_READY")?;
            db.run("INSERT INTO artifacts VALUES(?,?,'runtime_bundle',?,?,?,1,1,?,?)",
                &[artifact_id.clone(),json!(job_id),artifact["contentHash"].clone(),artifact["manifestHash"].clone(),json!(bytes),
                    json!(format!("{}/manifest.json",strval(artifact_id)?)),json!(now())])?;
            for block in blocks {
                let hash = &block.digest;
                need(is_digest(&json!(hash)), "ARTIFACT_CONTRACT_VIOLATION")?;
                db.run("INSERT INTO artifact_blocks VALUES(?,?,?,?,?)",
                    &[artifact_id.clone(),json!(hash),json!(block.bytes.to_string()),json!(block.purpose),
                        json!(format!("{}/blocks/{}",strval(artifact_id)?,&hash[7..]))])?;
            }
            db.run("INSERT INTO artifact_owners VALUES(?,'job_output',?,?,?)",&[artifact_id.clone(),json!(job_id),json!(PRINCIPAL),json!(now())])?;
            db.run("UPDATE job_stages SET state='SUCCEEDED',output_hash=?,receipt_json=? WHERE job_id=? AND stage_id='compile'",
                &[artifact["manifestHash"].clone(),json!(encode(artifact)?),json!(job_id)])?;
            db.run("INSERT INTO job_stages VALUES(?,'package',2,'RUNNING',1,1,1,?,NULL,?,'[]')",
                &[json!(job_id),artifact["manifestHash"].clone(),json!(encode(&json!({"attemptId":attempt_id}))?)])
        })
    }

    pub(crate) fn packaged(
        &mut self,
        source: &Source,
        job: &FixedJob,
        manifest_hash: &str,
        evidence: Option<Value>,
    ) -> Result<()> {
        let job_id = self.verify_job(source, job)?;
        need(
            is_digest(&json!(manifest_hash)),
            "ARTIFACT_CONTRACT_VIOLATION",
        )?;
        self.journal.db.transaction(|db| {
            let states=db.query("SELECT state FROM job_stages WHERE job_id=? AND stage_id='package'",&[json!(job_id)])?;
            need(states==vec![vec![json!("RUNNING")]], "NOT_READY")?;
            // WebAudio 的私有 proof 只绑定到本地作业回执，公开站点仅保存发布清单。
            if let Some(evidence) = &evidence {
                db.run("UPDATE job_stages SET state='SUCCEEDED',output_hash=?,receipt_json=? WHERE job_id=? AND stage_id='package'",
                    &[json!(manifest_hash),json!(encode(evidence)?),json!(job_id)])
            } else {
                db.run("UPDATE job_stages SET state='SUCCEEDED',output_hash=? WHERE job_id=? AND stage_id='package'",
                    &[json!(manifest_hash),json!(job_id)])
            }
        })
    }
}
