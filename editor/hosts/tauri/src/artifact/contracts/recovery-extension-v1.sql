-- 同jobs-v1.sqlite/同gg_sqlite provider的恢复扩展1；固定DDL合同，未执行。
-- 不改原PRAGMA user_version/service_meta、Core DDL、Artifact12或Save既有表结构。
-- native单写actor核精确旧结构/扩展version/hash后同事务安装；无IF NOT EXISTS。
CREATE TABLE artifact_recovery_meta (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1), extension_version INTEGER NOT NULL CHECK(extension_version=1), extension_ddl_sha256 TEXT NOT NULL
) STRICT;
CREATE TABLE artifact_recovery_pauses (
 pause_id TEXT PRIMARY KEY, job_id TEXT NOT NULL, plan_id TEXT NOT NULL, original_plan_hash TEXT NOT NULL,
 reason TEXT NOT NULL CHECK(reason='restart_interrupted_pure_compile'),
 state TEXT NOT NULL CHECK(state IN('awaiting_project','eligible','blocked','reconciling','consumed')),
 consumed_attempt_id TEXT, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 FOREIGN KEY(job_id) REFERENCES jobs(job_id), FOREIGN KEY(plan_id) REFERENCES plans(plan_id)
) STRICT;
CREATE UNIQUE INDEX one_unconsumed_recovery_pause ON artifact_recovery_pauses(job_id) WHERE state<>'consumed';
CREATE TABLE artifact_resume_attempts (
 attempt_id TEXT PRIMARY KEY, job_id TEXT NOT NULL, pause_id TEXT NOT NULL UNIQUE, principal_scope_id TEXT NOT NULL, resume_request_id TEXT NOT NULL,
 ordinal INTEGER NOT NULL CHECK(ordinal>=1), state TEXT NOT NULL CHECK(state IN('queued','rebuilding','running','interrupted','succeeded','failed','cancelled')),
 original_plan_hash TEXT NOT NULL, snapshot_json TEXT NOT NULL CHECK(json_valid(snapshot_json)), component_set_hash TEXT NOT NULL, source_input_hash TEXT NOT NULL,
 active_binding_id TEXT, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 UNIQUE(job_id,ordinal), UNIQUE(principal_scope_id,resume_request_id),
 FOREIGN KEY(job_id) REFERENCES jobs(job_id), FOREIGN KEY(pause_id) REFERENCES artifact_recovery_pauses(pause_id), FOREIGN KEY(active_binding_id) REFERENCES source_bindings(binding_id)
) STRICT;
CREATE UNIQUE INDEX one_running_recovery_attempt ON artifact_resume_attempts(job_id) WHERE state IN('queued','rebuilding','running');
CREATE TABLE artifact_resume_requests (
 principal_scope_id TEXT NOT NULL, request_id TEXT NOT NULL, job_id TEXT NOT NULL, expected_pause_id TEXT NOT NULL, accepted_pause_id TEXT, attempt_id TEXT,
 request_hash TEXT NOT NULL, request_json TEXT NOT NULL CHECK(json_valid(request_json)),
 status TEXT NOT NULL CHECK(status IN('pending','unknown','succeeded','failed')), response_json TEXT CHECK(response_json IS NULL OR json_valid(response_json)),
 created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 PRIMARY KEY(principal_scope_id,request_id), FOREIGN KEY(job_id) REFERENCES jobs(job_id),
 FOREIGN KEY(accepted_pause_id) REFERENCES artifact_recovery_pauses(pause_id), FOREIGN KEY(attempt_id) REFERENCES artifact_resume_attempts(attempt_id)
) STRICT;
-- expected_pause_id可为被拒绝的过期/不存在输入，不能用FK阻止持久失败回执；accepted_pause_id才是实际CAS目标。
CREATE TABLE artifact_recovery_core_operations (
 core_request_id TEXT PRIMARY KEY, job_id TEXT NOT NULL, attempt_id TEXT, owner_id TEXT NOT NULL, binding_id TEXT NOT NULL,
 operation TEXT NOT NULL CHECK(operation IN('snapshot.retain','snapshot.release')), request_utf8 BLOB NOT NULL, request_sha256 TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN('prepared','submitted','known','unknown')), result_json TEXT CHECK(result_json IS NULL OR json_valid(result_json)),
 created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 FOREIGN KEY(job_id) REFERENCES jobs(job_id), FOREIGN KEY(attempt_id) REFERENCES artifact_resume_attempts(attempt_id),
 FOREIGN KEY(owner_id) REFERENCES snapshot_owners(owner_id), FOREIGN KEY(binding_id) REFERENCES source_bindings(binding_id)
) STRICT;
-- attempt_id=NULL可记录初次prepare/execute的Artifact owner原操作，供以后恢复；Save capture/release仍归Save操作journal。
CREATE TABLE artifact_handoff_audit (
 event_id TEXT PRIMARY KEY, handoff_id TEXT NOT NULL, artifact_request_id TEXT NOT NULL, artifact_job_id TEXT NOT NULL,
 event_kind TEXT NOT NULL CHECK(event_kind IN('claim_opened','claim_aborted_before_transfer','transfer_committed','capture_release_confirmed','artifact_failed_after_transfer')),
 capture_owner_id TEXT NOT NULL, artifact_owner_id TEXT, receipt_refs_json TEXT NOT NULL CHECK(json_valid(receipt_refs_json)), created_at_ms INTEGER NOT NULL,
 FOREIGN KEY(handoff_id) REFERENCES save_handoffs(handoff_id), FOREIGN KEY(artifact_job_id) REFERENCES jobs(job_id),
 FOREIGN KEY(capture_owner_id) REFERENCES snapshot_owners(owner_id), FOREIGN KEY(artifact_owner_id) REFERENCES snapshot_owners(owner_id)
) STRICT;
-- 审计append-only；一旦transfer_committed存在，不允许把该handoff改回CAPTURED。清pre-H claim必须保留旧request/job关联审计。
