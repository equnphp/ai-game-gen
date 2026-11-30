-- SaveCoordinator扩展1：仅作用于受管jobs-v1.sqlite，同一个gg_sqlite provider。
-- 本文件是固定DDL合同，未执行。不改PRAGMA user_version或service_meta.schema_version=1。
-- native先核旧jobs-v1结构/已有扩展hash、取得单写actor/迁移锁，在一个事务执行。
-- 无IF NOT EXISTS；已安装时核精确结构/hash而非重复建表。实际DDL hash由native另行计算写meta。
CREATE TABLE save_service_meta (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 extension_version INTEGER NOT NULL CHECK(extension_version=1),
 extension_ddl_sha256 TEXT NOT NULL, next_handoff_ordinal INTEGER NOT NULL CHECK(next_handoff_ordinal>=0)
) STRICT;
CREATE TABLE save_capture_intents (
 handoff_id TEXT PRIMARY KEY, principal_scope_id TEXT NOT NULL, origin_kind TEXT NOT NULL CHECK(origin_kind IN('rpc1','legacy_internal')),
 origin_request_id TEXT, request_hash TEXT, binding_id TEXT NOT NULL, planned_owner_id TEXT NOT NULL UNIQUE,
 project_id TEXT NOT NULL, branch_id TEXT NOT NULL, expected_revision_text TEXT, purpose TEXT, label TEXT,
 draft_choice_json TEXT CHECK(draft_choice_json IS NULL OR json_valid(draft_choice_json)),
 state TEXT NOT NULL CHECK(state IN('capturing','captured','artifact_retaining','handed_off','cancel_pending','cancelled','failed','needs_project','unknown')),
 snapshot_json TEXT CHECK(snapshot_json IS NULL OR json_valid(snapshot_json)), current_owner_id TEXT,
 cancel_requested INTEGER NOT NULL CHECK(cancel_requested IN(0,1)),
 artifact_request_id TEXT, artifact_job_id TEXT, recovery TEXT NOT NULL, last_error_json TEXT CHECK(last_error_json IS NULL OR json_valid(last_error_json)),
 handoff_ordinal INTEGER NOT NULL UNIQUE, created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 UNIQUE(principal_scope_id,origin_request_id),
 CHECK(origin_kind='legacy_internal' OR (origin_request_id IS NOT NULL AND request_hash IS NOT NULL AND expected_revision_text IS NOT NULL AND purpose IS NOT NULL AND label IS NOT NULL AND draft_choice_json IS NOT NULL)),
 CHECK(purpose IS NULL OR purpose IN('preview','game_export','project_writer','lan','archive')),
 CHECK(state NOT IN('captured','artifact_retaining','handed_off') OR snapshot_json IS NOT NULL),
 FOREIGN KEY(binding_id) REFERENCES source_bindings(binding_id), FOREIGN KEY(current_owner_id) REFERENCES snapshot_owners(owner_id),
 FOREIGN KEY(artifact_job_id) REFERENCES jobs(job_id)
) STRICT;
-- planned_owner_id是已分配的未来owner身份，不是已创建consumer；snapshot未知时不得向旧NOT NULL表写假数据。
CREATE TABLE save_requests (
 principal_scope_id TEXT NOT NULL, request_id TEXT NOT NULL, method TEXT NOT NULL CHECK(method IN('save.capture','save.handoff.cancel','save.handoff.recover')),
 request_hash TEXT NOT NULL, handoff_id TEXT NOT NULL,
 request_json TEXT NOT NULL CHECK(json_valid(request_json)),
 status TEXT NOT NULL CHECK(status IN('pending','unknown','succeeded','failed')),
 response_json TEXT CHECK(response_json IS NULL OR json_valid(response_json)), created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 PRIMARY KEY(principal_scope_id,request_id), FOREIGN KEY(handoff_id) REFERENCES save_capture_intents(handoff_id)
) STRICT;
CREATE TABLE save_core_operations (
 core_request_id TEXT PRIMARY KEY, handoff_id TEXT NOT NULL, owner_id TEXT NOT NULL, binding_id TEXT NOT NULL,
 operation TEXT NOT NULL CHECK(operation IN('snapshot.capture','snapshot.retain','snapshot.release')),
 request_utf8 BLOB NOT NULL, request_sha256 TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN('prepared','submitted','known','unknown')),
 result_json TEXT CHECK(result_json IS NULL OR json_valid(result_json)),
 created_at_ms INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL,
 FOREIGN KEY(handoff_id) REFERENCES save_capture_intents(handoff_id), FOREIGN KEY(binding_id) REFERENCES source_bindings(binding_id)
) STRICT;
-- owner_id这里允许是planned ID；原始Core字节必须在调用前持久化，native Task句柄和token不得存入表。
CREATE TABLE save_owner_links (
 handoff_id TEXT NOT NULL, owner_id TEXT NOT NULL,
 role TEXT NOT NULL CHECK(role IN('capture','recovery_current','replaced')),
 PRIMARY KEY(handoff_id,owner_id),
 FOREIGN KEY(handoff_id) REFERENCES save_capture_intents(handoff_id), FOREIGN KEY(owner_id) REFERENCES snapshot_owners(owner_id)
) STRICT;
CREATE INDEX save_handoffs_by_principal_ordinal ON save_capture_intents(principal_scope_id,handoff_ordinal);
CREATE INDEX save_core_ops_by_handoff ON save_core_operations(handoff_id,state);
