//! Android 模型计划的宿主持久登记。只保存已批准计划、授权和真实输入，不发起模型请求。

use super::{
    Result,
    android_host_plan::{HostAuthorization, HostPlan},
    android_wire as wire,
};
use crate::{
    core_host::CoreHost,
    job_store::{
        journal::{directory_lease, node},
        sqlite::{Sqlite, SqliteApi},
    },
};
use serde_json::{Value, json};
use std::{fs, path::Path};

const DB_NAME: &str = "plans-v1.sqlite";
const APPLICATION_ID: i64 = 0x4747504c;
const MAX_INPUT: usize = 1024 * 1024;
const SCHEMA: &str = "
CREATE TABLE plan(
 plan_id TEXT PRIMARY KEY,
 plan_hash TEXT NOT NULL UNIQUE,
 preimage TEXT NOT NULL,
 authorization TEXT NOT NULL,
 input_hash TEXT NOT NULL,
 input_bytes BLOB NOT NULL,
 state TEXT NOT NULL CHECK(state='prepared'),
 created_at_ms INTEGER NOT NULL
) STRICT;";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPlan {
    pub plan: HostPlan,
    pub authorization: HostAuthorization,
    pub input: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavePlanOutcome {
    Created(StoredPlan),
    Existing(StoredPlan),
}

pub struct AndroidPlanStore {
    db: Sqlite,
    _directory: fs::File,
}

impl AndroidPlanStore {
    pub fn open(core: &CoreHost, private_root: &Path) -> Result<Self> {
        Self::open_mode(core, private_root, true)
    }

    pub(crate) fn open_existing(core: &CoreHost, private_root: &Path) -> Result<Self> {
        Self::open_mode(core, private_root, false)
    }

    fn open_mode(core: &CoreHost, private_root: &Path, create: bool) -> Result<Self> {
        let lease = directory_lease(private_root)?;
        for filename in [DB_NAME, "plans-v1.sqlite-journal"] {
            if !node(&private_root.join(filename), false)? && filename == DB_NAME && !create {
                return Err(wire::NOT_FOUND.into());
            }
        }
        let db = Sqlite::open(
            SqliteApi::from_provider(core.sqlite_provider()?)?,
            &private_root.join(DB_NAME), create, false,
        )?;
        db.exec("PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL; PRAGMA journal_mode=DELETE;")?;
        db.transaction(|db| {
            match (scalar(db, "PRAGMA application_id")?, scalar(db, "PRAGMA user_version")?) {
                (0, 0) if create && scalar(db, "SELECT COUNT(*) FROM sqlite_schema")? == 0 => {
                    db.exec(SCHEMA)?;
                    db.exec(&format!("PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version=1;"))?;
                }
                (APPLICATION_ID, 1) => {}
                _ => return Err(wire::UNAVAILABLE.into()),
            }
            Ok(())
        })?;
        Ok(Self { db, _directory: lease })
    }

    /// 同一 planId 只接受完全相同的预像、授权和输入；过期内容不能重新登记或派发。
    pub fn save(
        &mut self,
        plan: &HostPlan,
        authorization: &HostAuthorization,
        input: &[u8],
        now_unix_ms: i64,
    ) -> Result<SavePlanOutcome> {
        plan.ensure_not_expired(now_unix_ms)?;
        authorization.ensure_not_expired(now_unix_ms)?;
        plan.validate_input(input)?;
        authorization.authorization_for(plan)?;
        if input.is_empty() || input.len() > MAX_INPUT {
            return Err(wire::LIMIT.into());
        }
        let preimage = canonical_text(&plan.to_value()?)?;
        let auth = canonical_text(&authorization.to_value()?)?;
        let plan_hash = plan.plan_hash()?;
        self.db.transaction(|db| {
            let rows = db.query(
                "SELECT plan_hash,preimage,authorization,input_hash,state FROM plan WHERE plan_id=?",
                &[json!(plan.plan_id)],
            )?;
            match rows.as_slice() {
                [] => {}
                [row] if row.len() == 5 => {
                    if row[0].as_str() != Some(plan_hash.as_str())
                        || row[1].as_str() != Some(preimage.as_str())
                        || row[2].as_str() != Some(auth.as_str())
                        || row[3].as_str() != Some(plan.input_hash.as_str())
                        || row[4].as_str() != Some("prepared")
                    { return Err(wire::CONFLICT.into()); }
                    let stored_input = db.read_blob(
                        "SELECT input_bytes FROM plan WHERE plan_id=?", &[json!(plan.plan_id)],
                    )?.ok_or(wire::UNAVAILABLE)?;
                    if stored_input != input { return Err(wire::CONFLICT.into()); }
                    return Ok(SavePlanOutcome::Existing(StoredPlan {
                        plan: plan.clone(), authorization: authorization.clone(), input: stored_input,
                    }));
                }
                _ => return Err(wire::CONFLICT.into()),
            }
            db.run_blob(
                "INSERT INTO plan(plan_id,plan_hash,preimage,authorization,input_hash,input_bytes,state,created_at_ms)
                 VALUES(?,?,?,?,?,?,'prepared',?)",
                &[json!(plan.plan_id), json!(plan_hash), json!(preimage), json!(auth),
                    json!(plan.input_hash), Value::Null, json!(now_unix_ms)],
                6, input,
            ).map_err(|error| if error.contains("UNIQUE") { wire::CONFLICT.to_owned() } else { error })?;
            Ok(SavePlanOutcome::Created(StoredPlan {
                plan: plan.clone(), authorization: authorization.clone(), input: input.to_vec(),
            }))
        })
    }

    /// 用于首次发送的加载入口，计划和授权分别受有效期约束。
    pub fn load(&self, plan_id: &str, now_unix_ms: i64) -> Result<StoredPlan> {
        let stored = self.load_for_recovery(plan_id)?;
        stored.plan.ensure_not_expired(now_unix_ms)?;
        stored.authorization.ensure_not_expired(now_unix_ms)?;
        Ok(stored)
    }

    /// 过期只影响新派发。只读恢复仍复核规范预像、原授权和实际输入，不能用此结果重新领用额度。
    /// 宿主须按原号调用 AndroidTurnJournal::verify_existing，并核对当前作用域和会话。
    pub fn load_for_recovery(&self, plan_id: &str) -> Result<StoredPlan> {
        if !crate::job_store::uuid_text(plan_id) { return Err(wire::INVALID_REQUEST.into()); }
        self.db.transaction(|db| {
            let rows = db.query(
                "SELECT preimage,authorization,plan_hash,input_hash,state FROM plan WHERE plan_id=?",
                &[json!(plan_id)],
            )?;
            let [row] = rows.as_slice() else { return Err(wire::NOT_FOUND.into()) };
            let preimage = row[0].as_str().ok_or(wire::UNAVAILABLE)?;
            let auth = row[1].as_str().ok_or(wire::UNAVAILABLE)?;
            let plan = HostPlan::from_value(parse_text(preimage)?)?;
            let authorization = HostAuthorization::from_value(parse_text(auth)?)?;
            if plan.plan_id != plan_id || plan.plan_hash()? != row[2].as_str().ok_or(wire::UNAVAILABLE)?
                || plan.input_hash != row[3].as_str().ok_or(wire::UNAVAILABLE)?
                || row[4] != "prepared" || canonical_text(&plan.to_value()?)? != preimage
                || canonical_text(&authorization.to_value()?)? != auth
            { return Err(wire::IDENTITY_MISMATCH.into()); }
            let input = db.read_blob_bounded(
                "SELECT input_bytes FROM plan WHERE plan_id=?", &[json!(plan_id)], MAX_INPUT,
            )?.ok_or(wire::UNAVAILABLE)?;
            plan.validate_input(&input)?;
            authorization.authorization_for(&plan)?;
            Ok(StoredPlan { plan, authorization, input })
        })
    }
}

fn canonical_text(value: &Value) -> Result<String> {
    String::from_utf8(super::android_store_binder::encode(value)?)
        .map_err(|_| wire::INVALID_REQUEST.into())
}

fn parse_text(text: &str) -> Result<Value> {
    crate::core_host::wire::parse(text.as_bytes(), 2 * 1024 * 1024)
        .map_err(|_| wire::INVALID_REQUEST.to_owned())
}

fn scalar(db: &Sqlite, sql: &str) -> Result<i64> {
    db.query(sql, &[]).map_err(|_| wire::UNAVAILABLE.to_owned())?.first()
        .and_then(|row| row.first()).and_then(Value::as_i64)
        .ok_or_else(|| wire::UNAVAILABLE.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job_store::digest;

    fn value_plan(input: &[u8]) -> HostPlan {
        let principal = "11111111-1111-4111-8111-111111111111";
        let limit = json!({"maxCalls":1,"maxInputTokens":1024,"maxOutputTokens":1024,
            "timeoutMs":60000,"pricingVersion":null,"currency":null,"maxMinorUnits":null,"payer":"self_managed"});
        HostPlan::from_value(json!({
            "schema":"gg-android-opencode-turn-plan/1",
            "planId":"22222222-2222-4222-8222-222222222222",
            "binding":{"localPrincipalId":principal,"projectId":"33333333-3333-4333-8333-333333333333",
                "serviceStoreId":"44444444-4444-4444-8444-444444444444",
                "componentId":"opencode","generation":"generation-1","runtimeBuild":"build-1"},
            "branchId":"55555555-5555-4555-8555-555555555555",
            "localSessionId":"66666666-6666-4666-8666-666666666666",
            "upstreamSessionId":"ses_plan1","profileRevision":1,
            "modelProfileId":"77777777-7777-4777-8777-777777777777",
            "modelProfileHash":digest(b"profile"),
            "endpoint":{"endpointProfileId":"88888888-8888-4888-9888-888888888888",
                "endpointRevision":"1","endpointHash":digest(b"endpoint"),
                "providerId":"local","modelId":"model","protocol":"chat_completions",
                "egress":"owned_local","credentialVersion":null},
            "context":{"snapshotHash":digest(b"snapshot"),"contextHash":digest(b"context"),
                "schemaCatalogHash":digest(b"schema"),"skillVersions":[],
                "egressScopeHash":digest(b"egress"),"proposalSchemaHash":digest(b"proposal")},
            "promptHash":digest(b"prompt"),"inputHash":digest(input),
            "allowedTools":[],"limit":limit,"expiresAtUnixMs":1_800_000_000_000i64,
        })).unwrap()
    }

    fn authorization(plan: &HostPlan) -> HostAuthorization {
        HostAuthorization::from_value(json!({
            "schema":"gg-android-opencode-turn-authorization/1",
            "authorizationReceiptId":"99999999-9999-4999-8999-999999999999",
            "planId":plan.plan_id,"planHash":plan.plan_hash().unwrap(),
            "localPrincipalId":plan.binding.local_principal_id,
            "egressScopeHash":plan.context.egress_scope_hash,
            "limit":serde_json::to_value(&plan.limit).unwrap(),
            "expiresAtUnixMs":plan.expires_at_unix_ms,
        })).unwrap()
    }

    #[test]
    fn approved_plan_input_and_authorization_survive_reopen() {
        let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
            eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
            return;
        };
        let root = std::env::temp_dir().join("out").join(format!("opencode-plan-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("projects")).unwrap();
        fs::create_dir_all(root.join("private")).unwrap();
        let core = CoreHost::open(Path::new(&bundle), &root.join("projects")).unwrap();
        let input = br#"{"messages":[{"role":"user","content":"box"}]}"#.to_vec();
        let plan = value_plan(&input);
        let auth = authorization(&plan);
        let mut store = AndroidPlanStore::open(&core, &root.join("private")).unwrap();
        let SavePlanOutcome::Created(created) = store.save(&plan, &auth, &input, 1_700_000_000_000).unwrap() else {
            panic!("expected created");
        };
        let SavePlanOutcome::Existing(existing) = store.save(&plan, &auth, &input, 1_700_000_000_000).unwrap() else {
            panic!("expected existing");
        };
        assert_eq!(created, existing);
        drop(store);

        let mut store = AndroidPlanStore::open(&core, &root.join("private")).unwrap();
        let loaded = store.load(&plan.plan_id, 1_700_000_000_000).unwrap();
        assert_eq!(loaded, created);
        assert_eq!(store.load(&plan.plan_id, 1_800_000_000_000).unwrap_err(), wire::SCOPE_MISMATCH);
        let mut changed = input.clone();
        changed.push(b' ');
        assert_eq!(store.save(&plan, &auth, &changed, 1_700_000_000_000).unwrap_err(), wire::IDENTITY_MISMATCH);
        assert_eq!(store.load("00000000-0000-4000-8000-000000000000", 1_700_000_000_000).unwrap_err(), wire::NOT_FOUND);
        // 过期不拦截原计划对账，但正常入口始终拒绝过期计划，恢复也不会刷新授权。
        assert_eq!(store.load_for_recovery(&plan.plan_id).unwrap(), created);
        assert_eq!(store.load(&plan.plan_id, plan.expires_at_unix_ms).unwrap_err(), wire::SCOPE_MISMATCH);
        assert_eq!(store.save(&plan, &auth, &input, plan.expires_at_unix_ms).unwrap_err(), wire::SCOPE_MISMATCH);
        assert_eq!(store.load_for_recovery("not-a-uuid").unwrap_err(),wire::INVALID_REQUEST);
        assert_eq!(store.load_for_recovery("00000000-0000-4000-8000-000000000000").unwrap_err(),wire::NOT_FOUND);
        // 历史路径也不能接受被替换的授权、正文或规范预像。
        let mut foreign = auth.clone();
        foreign.plan_hash = digest(b"other");
        store.db.run("UPDATE plan SET authorization=? WHERE plan_id=?",
            &[json!(canonical_text(&foreign.to_value().unwrap()).unwrap()), json!(plan.plan_id)]).unwrap();
        assert_eq!(store.load_for_recovery(&plan.plan_id).unwrap_err(), wire::IDENTITY_MISMATCH);
        store.db.run("UPDATE plan SET authorization=? WHERE plan_id=?",
            &[json!(canonical_text(&auth.to_value().unwrap()).unwrap()), json!(plan.plan_id)]).unwrap();
        store.db.run_blob("UPDATE plan SET input_bytes=? WHERE plan_id=?",
            &[Value::Null,json!(plan.plan_id)],1,&changed).unwrap();
        assert_eq!(store.load_for_recovery(&plan.plan_id).unwrap_err(), wire::IDENTITY_MISMATCH);
        store.db.run_blob("UPDATE plan SET input_bytes=?,preimage=preimage||' ' WHERE plan_id=?",
            &[Value::Null,json!(plan.plan_id)],1,&input).unwrap();
        assert_eq!(store.load_for_recovery(&plan.plan_id).unwrap_err(), wire::IDENTITY_MISMATCH);
    }
}