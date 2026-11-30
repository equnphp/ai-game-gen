-- Save legacy扩展1：固定架构DDL合同；本次未执行SQL、迁移、生成器或测试。
-- 仅适用于同gg_sqlite provider的受管jobs-v1 + Save扩展1；既有Recovery扩展按独立已知集合组合核验。
-- native持独占writer/迁移锁，在一个BEGIN IMMEDIATE事务执行DDL、回填、元数据提交。
-- 不改base表/Save表列、PRAGMA user_version、service_meta.schema_version或旧Save DDL hash。
-- 不使用IF NOT EXISTS：已安装核准确结构/本文件实际字节hash，未知/半装结构保留并阻断。
CREATE TABLE save_legacy_service_meta (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 extension_version INTEGER NOT NULL CHECK(extension_version=1),
 extension_ddl_sha256 TEXT NOT NULL,
 installed_at_ms INTEGER NOT NULL CHECK(installed_at_ms>=0)
) STRICT;
CREATE TABLE save_legacy_ordinals (
 handoff_id TEXT PRIMARY KEY,
 principal_scope_id TEXT NOT NULL,
 handoff_ordinal INTEGER NOT NULL UNIQUE CHECK(handoff_ordinal>0),
 assigned_at_ms INTEGER NOT NULL CHECK(assigned_at_ms>=0),
 FOREIGN KEY(handoff_id) REFERENCES save_handoffs(handoff_id)
) STRICT;
CREATE INDEX save_legacy_by_principal_ordinal ON save_legacy_ordinals(principal_scope_id,handoff_ordinal);
-- 原capture字节缺失时不能伪造save_core_operations.request_utf8；真实lookup回执独立追加。
-- 安装/回填/read/list不写此表；仅明确cancel已受理后的实际同源查询写入。
CREATE TABLE save_legacy_core_observations (
 observation_id TEXT PRIMARY KEY,
 handoff_id TEXT NOT NULL,
 owner_id TEXT NOT NULL,
 binding_id TEXT NOT NULL,
 core_request_id TEXT NOT NULL,
 lookup_request_id TEXT NOT NULL UNIQUE,
 response_json TEXT NOT NULL CHECK(json_valid(response_json)),
 response_sha256 TEXT NOT NULL,
 creation_verdict TEXT NOT NULL CHECK(creation_verdict IN('unresolved','created','not_created')),
 no_future_submission INTEGER NOT NULL CHECK(no_future_submission IN(0,1)),
 observed_at_ms INTEGER NOT NULL CHECK(observed_at_ms>=0),
 CHECK(creation_verdict<>'not_created' OR no_future_submission=1),
 FOREIGN KEY(handoff_id) REFERENCES save_capture_intents(handoff_id),
 FOREIGN KEY(owner_id) REFERENCES snapshot_owners(owner_id),
 FOREIGN KEY(binding_id) REFERENCES source_bindings(binding_id)
) STRICT;
CREATE INDEX save_legacy_observations_by_target ON save_legacy_core_observations(handoff_id,core_request_id,observed_at_ms);
-- 两张排序表共用save_service_meta.next_handoff_ordinal高水位；跨表重复只容许同一legacy handoff的等值迁移。
CREATE TRIGGER save_legacy_ordinal_insert_guard BEFORE INSERT ON save_legacy_ordinals
BEGIN
 SELECT RAISE(ABORT,'SAVE_ORDINAL_CONFLICT') WHERE NOT EXISTS(
  SELECT 1 FROM save_handoffs h WHERE h.handoff_id=NEW.handoff_id AND h.principal_scope_id=NEW.principal_scope_id);
 SELECT RAISE(ABORT,'SAVE_ORDINAL_CONFLICT') WHERE EXISTS(
  SELECT 1 FROM save_capture_intents i WHERE
   (i.handoff_ordinal=NEW.handoff_ordinal AND i.handoff_id<>NEW.handoff_id) OR
   (i.handoff_id=NEW.handoff_id AND (i.handoff_ordinal<>NEW.handoff_ordinal OR i.principal_scope_id<>NEW.principal_scope_id OR i.origin_kind<>'legacy_internal')));
END;
CREATE TRIGGER save_legacy_ordinal_update_guard BEFORE UPDATE ON save_legacy_ordinals
BEGIN
 SELECT RAISE(ABORT,'SAVE_ORDINAL_IMMUTABLE');
END;
CREATE TRIGGER save_legacy_ordinal_delete_guard BEFORE DELETE ON save_legacy_ordinals
BEGIN
 SELECT RAISE(ABORT,'SAVE_ORDINAL_IMMUTABLE');
END;
CREATE TRIGGER save_intent_legacy_ordinal_insert_guard BEFORE INSERT ON save_capture_intents
BEGIN
 SELECT RAISE(ABORT,'SAVE_ORDINAL_CONFLICT') WHERE NEW.handoff_ordinal<=0;
 SELECT RAISE(ABORT,'SAVE_ORDINAL_CONFLICT') WHERE EXISTS(
  SELECT 1 FROM save_legacy_ordinals l WHERE
   (l.handoff_ordinal=NEW.handoff_ordinal AND l.handoff_id<>NEW.handoff_id) OR
   (l.handoff_id=NEW.handoff_id AND (l.handoff_ordinal<>NEW.handoff_ordinal OR l.principal_scope_id<>NEW.principal_scope_id OR NEW.origin_kind<>'legacy_internal')));
END;
CREATE TRIGGER save_intent_ordinal_identity_update_guard BEFORE UPDATE OF handoff_id,principal_scope_id,handoff_ordinal,origin_kind ON save_capture_intents
WHEN NEW.handoff_id<>OLD.handoff_id OR NEW.principal_scope_id<>OLD.principal_scope_id OR NEW.handoff_ordinal<>OLD.handoff_ordinal OR NEW.origin_kind<>OLD.origin_kind
BEGIN
 SELECT RAISE(ABORT,'SAVE_ORDINAL_IMMUTABLE');
END;
