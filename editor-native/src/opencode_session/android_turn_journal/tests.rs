//! 用实际宿主 SQLite provider 演练单槽、原号与两阶段发布。发布结构仅作测试输入，不证明设备运行。
use super::*;
use crate::opencode_session::android_turn::Grant;
use crate::opencode_session::{AIDL_SHA256, Deployment, OPENAPI_SHA256, RuntimeBinding};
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
    let grant_hash = grant
        .hash(&plan_id, &plan_hash, &model_call_id, &input_hash)
        .unwrap();
    TurnPlan {
        turn_id: Uuid::new_v4().to_string(),
        start_request_id: Uuid::new_v4().to_string(),
        plan_id,
        plan_hash,
        upstream_session_id: "ses_test".into(),
        user_message_id: format!("msg_{}", Uuid::new_v4().simple()),
        user_text: "生成基础体靶场".into(),
        model_call_id,
        input_hash,
        grant,
        grant_hash,
    }
}

struct Fixture {
    core: CoreHost,
    dir: std::path::PathBuf,
    installed: wire::InstalledBinding,
    scope: wire::HandshakeScope,
}

impl Fixture {
    fn journal(&self) -> AndroidTurnJournal {
        AndroidTurnJournal::open(&self.core, &self.dir, &self.installed, &self.scope).unwrap()
    }
}

fn fixture() -> Option<Fixture> {
    let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
        eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置");
        return None;
    };
    let directory = std::env::temp_dir()
        .as_path()
        .join("out")
        .join(format!("opencode-turn-journal-{}", Uuid::new_v4()));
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

    Some(Fixture {
        core,
        dir: directory,
        installed,
        scope,
    })
}

fn publication(plan: &TurnPlan, proposal: Option<&str>) -> Published {
    let generation = if proposal.is_some() { 3 } else { 2 };
    Published {
        request_id: plan.start_request_id.clone(),
        generation,
        image_hash: digest(&[generation as u8]),
        create_receipt: None,
        turn_receipt: Some(TurnReceipt {
            task: if proposal.is_some() {
                TURN_RESULT_TASK
            } else {
                TURN_START_TASK
            },
            turn_id: plan.turn_id.clone(),
            start_request_id: plan.start_request_id.clone(),
            plan_hash: plan.plan_hash.clone(),
            user_message_id: plan.user_message_id.clone(),
            assistant_message_id: proposal.map(|_| "msg_real_worker".into()),
            result_hash: proposal.map(proposal_hash),
        }),
    }
}

fn proposal_hash(text: &str) -> String {
    digest(&encode(&json!({"proposalJson":text})).unwrap())
}

fn settled_usage() -> Value {
    json!({"billingState":"settled","currency":"CNY","actualMinorUnits":"12","inputTokens":"13",
           "outputTokens":"14","providerReceiptRef":Uuid::new_v4().to_string()})
}

fn begin(journal: &mut AndroidTurnJournal, plan: &TurnPlan) -> ModelKey {
    let key = plan.key();
    let StartOutcome::Created(initial) = journal.start_turn(plan).unwrap() else {
        panic!("expected created")
    };
    assert_eq!(initial.phase, "needs_confirmation");
    assert_eq!(initial.last_event_seq, "0");
    assert!(journal.read_turn(&key, 0, 1).is_err());
    assert!(journal.claim_model(&key).is_err());
    let user = publication(plan, None);
    let queued = journal.confirm_publication(&key, &user).unwrap();
    assert_eq!(queued.phase, "queued");
    assert_eq!(queued.last_event_seq, "1");
    assert_eq!(journal.confirm_publication(&key, &user).unwrap(), queued);
    let mut forged = publication(plan, None);
    forged.request_id = Uuid::new_v4().to_string();
    assert!(journal.confirm_publication(&key, &forged).is_err());
    forged.request_id = plan.start_request_id.clone();
    forged.image_hash = digest(b"other");
    assert!(journal.confirm_publication(&key, &forged).is_err());
    key
}

fn claim(journal: &mut AndroidTurnJournal, plan: &TurnPlan) -> ModelKey {
    let key = begin(journal, plan);
    let ClaimOutcome::Claimed(running) = journal.claim_model(&key).unwrap() else {
        panic!("expected claim")
    };
    assert_eq!(running.phase, "running");
    assert_eq!(running.last_event_seq, "2");
    assert_eq!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Existing(running)
    );
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::InFlight);
    key
}

#[test]
fn turn_survives_reopen_and_claims_once() {
    let Some(env) = fixture() else { return };
    let mut journal = env.journal();
    let plan = make_plan();
    let key = claim(&mut journal, &plan);
    assert_eq!(journal.start_turn(&make_plan()).unwrap_err(), wire::BUSY);
    let proposal = r#"{"target":"box"}"#;
    let hash = proposal_hash(proposal);
    let assistant = publication(&plan, Some(proposal));
    assert!(journal.confirm_publication(&key, &assistant).is_err());
    let result = ModelResult {
        assistant_message_id: "msg_untrusted".into(),
        result_hash: hash.clone(),
        proposal_json: proposal.into(),
    };
    let waiting = journal.finish_model(&key, &result).unwrap();
    assert_eq!(waiting.phase, "running");
    assert!(waiting.assistant_message_id.is_none() && waiting.result_hash.is_none());
    assert_eq!(journal.finish_model(&key, &result).unwrap(), waiting);
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::Succeeded);
    assert_eq!(
        journal.broker_receipt(&key).unwrap()["usage"]["actualMinorUnits"],
        Value::Null
    );
    drop(journal);
    let mut journal = env.journal();
    assert_eq!(journal.lookup_start(&key.start_request_id).unwrap(), key);
    assert_eq!(
        journal
            .model_key(&key.turn_id, &key.start_request_id, &key.plan_hash)
            .unwrap(),
        key
    );
    assert_eq!(
        journal.start_turn(&plan).unwrap(),
        StartOutcome::Existing(waiting.clone())
    );
    assert_eq!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Existing(waiting)
    );
    let (model, page) = journal.read_model(&key).unwrap();
    assert_eq!(model.result_hash, Some(hash.clone()));
    assert_eq!(
        page,
        ModelPage::Inline {
            proposal_json: proposal.into()
        }
    );
    assert!(
        journal
            .confirm_publication(&key, &publication(&plan, Some("wrong")))
            .is_err()
    );
    assert!(
        journal
            .record_model_result(&key, "other", &proposal_hash("other"))
            .is_err()
    );
    let mut wrong = publication(&plan, Some(proposal));
    wrong.turn_receipt.as_mut().unwrap().user_message_id = "msg_wrong".into();
    assert!(journal.confirm_publication(&key, &wrong).is_err());
    wrong = publication(&plan, Some(proposal));
    wrong.generation = 2;
    assert!(journal.confirm_publication(&key, &wrong).is_err());
    assert_eq!(
        journal.confirm_publication(&key, &assistant).unwrap().phase,
        "needs_confirmation"
    );
    let usage = settled_usage();
    let success = journal.record_usage(&key, &usage).unwrap();
    assert_eq!(success.phase, "succeeded");
    assert_eq!(success.assistant_message_id.as_deref(), Some("msg_real_worker"));
    assert_eq!(success.result_hash, Some(hash));
    assert_eq!(journal.confirm_publication(&key, &assistant).unwrap(), success);
    assert_eq!(journal.record_usage(&key, &usage).unwrap(), success);
    assert!(journal.record_usage(&key, &settled_usage()).is_err());
    assert_eq!(journal.stop_turn(&key).unwrap(), success);
    let page = journal.read_turn(&key, 0, 2).unwrap();
    assert_eq!(page.events[0].phase, "queued");
    assert_eq!(page.events[1].phase, "running");
    assert_eq!(page.next_seq, "2");
    assert!(page.has_more);
    let page = journal.read_turn(&key, 2, 2).unwrap();
    assert_eq!(page.events[0].phase, "needs_confirmation");
    assert_eq!(page.events[1].phase, "succeeded");
    assert_eq!(page.next_seq, "4");
    assert!(!page.has_more);
    assert_eq!(journal.read_turn(&key, 4, 1).unwrap().next_seq, "4");
    assert_eq!(journal.read_turn(&key, 5, 64).unwrap_err(), wire::INVALID_REQUEST);
    assert_eq!(journal.read_turn(&key, 0, 0).unwrap_err(), wire::LIMIT);
    assert_eq!(journal.read_turn(&key, 0, 65).unwrap_err(), wire::LIMIT);
    let mut changed = plan.clone();
    changed.user_text.push('!');
    assert_eq!(journal.start_turn(&changed).unwrap_err(), wire::CONFLICT);
    let mut changed = key.clone();
    changed.model_call_id = Uuid::new_v4().to_string();
    assert_eq!(journal.read_model(&changed).unwrap_err(), wire::CONFLICT);
    let mut other = env.scope.clone();
    other.project_id = Uuid::new_v4().to_string();
    assert!(
        matches!(AndroidTurnJournal::open(&env.core,&env.dir,&env.installed,&other),
        Err(code) if code == wire::SCOPE_MISMATCH)
    );
    drop(journal);
    let journal = env.journal();
    assert_eq!(journal.read_turn(&key, 4, 1).unwrap().turn, success);
    assert_eq!(journal.broker_receipt(&key).unwrap()["usage"], usage);
}

#[test]
fn stop_before_claim_does_not_create_in_flight() {
    let Some(env) = fixture() else { return };
    let mut journal = env.journal();
    let plan = make_plan();
    let key = begin(&mut journal, &plan);
    drop(journal);
    // 即使旧进程未提交派发，重开后同原号也不自动认领。
    let mut journal = env.journal();
    assert!(matches!(
        journal.start_turn(&plan).unwrap(),
        StartOutcome::Existing(_)
    ));
    assert!(matches!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Existing(_)
    ));
    let stopped = journal.stop_turn(&key).unwrap();
    assert_eq!(stopped.phase, "cancelled");
    assert_eq!(journal.stop_turn(&key).unwrap(), stopped);
    assert_eq!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Existing(stopped)
    );
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::Cancelled);
    assert_eq!(journal.broker_receipt(&key).unwrap()["outbound"], "none");
    assert!(
        journal
            .record_model_result(&key, "stale", &proposal_hash("stale"))
            .is_err()
    );
    let mut other = make_plan();
    other.grant.authorization_receipt_id = plan.grant.authorization_receipt_id;
    other.grant_hash = other
        .grant
        .hash(
            &other.plan_id,
            &other.plan_hash,
            &other.model_call_id,
            &other.input_hash,
        )
        .unwrap();
    assert_eq!(journal.start_turn(&other).unwrap_err(), wire::CONFLICT);
    assert!(matches!(
        journal.start_turn(&make_plan()).unwrap(),
        StartOutcome::Created(_)
    ));
}

#[test]
fn stopped_in_flight_keeps_late_response_and_unknown_cost() {
    let Some(env) = fixture() else { return };
    let mut journal = env.journal();
    let plan = make_plan();
    let key = claim(&mut journal, &plan);
    let stopped = journal.stop_turn(&key).unwrap();
    assert_eq!(stopped.phase, "cancel_requested");
    assert_eq!(journal.stop_turn(&key).unwrap(), stopped);
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::InFlight);
    let unknown = journal.mark_model_unknown(&key).unwrap();
    assert_eq!(unknown.phase, "needs_confirmation");
    assert_eq!(journal.mark_model_unknown(&key).unwrap(), unknown);
    assert_eq!(journal.broker_receipt(&key).unwrap()["outbound"], "possible");
    assert_eq!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Existing(unknown)
    );
    let text = "生".repeat(MAX_PROPOSAL_CHARS + 1);
    let hash = proposal_hash(&text);
    journal.record_model_result(&key, &text, &hash).unwrap();
    let (model, page) = journal.read_model(&key).unwrap();
    let bytes = journal.read_model_bytes(&key).unwrap();
    assert_eq!(model.phase, ModelPhase::Succeeded);
    assert_eq!(
        page,
        ModelPage::Pipe {
            bytes: bytes.len(),
            sha256: hash.clone()
        }
    );
    assert_eq!(digest(&bytes), hash);
    assert_eq!(journal.broker_receipt(&key).unwrap()["outbound"], "accepted");
    assert_eq!(
        journal.broker_receipt(&key).unwrap()["usage"]["actualMinorUnits"],
        Value::Null
    );
    assert_eq!(
        journal.read_turn(&key, 0, 64).unwrap().turn.phase,
        "needs_confirmation"
    );
}

#[test]
fn migration_keeps_original_ids_without_promoting_unverified_messages() {
    for version in [1, 2] {
        let Some(env) = fixture() else { return };
        let plan = make_plan();
        let key = plan.key();
        let db = Sqlite::open(
            SqliteApi::from_provider(env.core.sqlite_provider().unwrap()).unwrap(),
            &env.dir.join(DB_NAME),
            true,
            false,
        )
        .unwrap();
        db.exec(BASE_SCHEMA).unwrap();
        db.exec(&format!(
            "PRAGMA application_id={APPLICATION_ID}; PRAGMA user_version={version};"
        ))
        .unwrap();
        let hash = proposal_hash("old");
        let ids = [json!(env.scope.service_store_id), json!(plan.turn_id)];
        db.run(
            "INSERT INTO turn VALUES(?,?,?,?,?,?,?,?,?,?,?,?,'succeeded',1,'msg_legacy',?)",
            &[
                ids[0].clone(),
                ids[1].clone(),
                json!(plan.start_request_id),
                json!(plan.plan_id),
                json!(plan.plan_hash),
                json!(plan.upstream_session_id),
                json!(plan.user_message_id),
                json!(plan.user_text),
                json!(plan.model_call_id),
                json!(plan.input_hash),
                json!(plan.grant_hash),
                json!(plan.request_hash().unwrap()),
                json!(hash),
            ],
        )
        .unwrap();
        db.run("INSERT INTO turn_event VALUES(?,?,1,'succeeded')", &ids)
            .unwrap();
        if version == 2 {
            db.exec(RESULT_SCHEMA).unwrap();
            db.run(
                "INSERT INTO turn_result VALUES(?,?,?,'msg_legacy',?,'old')",
                &[
                    ids[0].clone(),
                    ids[1].clone(),
                    json!(plan.model_call_id),
                    json!(hash),
                ],
            )
            .unwrap();
        }
        drop(db);
        let mut journal = env.journal();
        assert_eq!(scalar(&journal.db, "PRAGMA user_version", &[]).unwrap(), 4);
        let page = journal.read_turn(&key, 0, 64).unwrap();
        assert_eq!(page.turn.phase, "needs_confirmation");
        assert!(page.turn.assistant_message_id.is_none());
        assert_eq!(page.events[0].phase, "needs_confirmation");
        assert_eq!(
            journal.claim_model(&key).unwrap(),
            ClaimOutcome::Existing(page.turn)
        );
        if version == 2 {
            assert_eq!(
                journal.read_model(&key).unwrap().1,
                ModelPage::Inline {
                    proposal_json: "old".into()
                }
            );
        } else {
            assert_eq!(
                journal.read_model(&key).unwrap().0.phase,
                ModelPhase::NeedsConfirmation
            );
        }
    }
}

#[test]
fn result_bytes_and_usage_have_strict_bounds() {
    let size = MAX_PIPE_BYTES - encode(&json!({"proposalJson":""})).unwrap().len();
    let text = "x".repeat(size);
    assert_eq!(
        checked_bytes(&text, &proposal_hash(&text)).unwrap().len(),
        MAX_PIPE_BYTES
    );
    assert_eq!(
        checked_bytes(&(text + "x"), &digest(b"x")).unwrap_err(),
        wire::LIMIT
    );
    assert!(checked_bytes("raw", &digest(b"raw")).is_err());
    assert!(checked_bytes("\0", &proposal_hash("\0")).is_err());
    let mut usage = settled_usage();
    broker::validate_usage(&usage).unwrap();
    usage["providerReceiptRef"] = Value::Null;
    assert!(broker::validate_usage(&usage).is_err());
    usage["billingState"] = json!("unreported");
    usage["actualMinorUnits"] = json!("0");
    assert!(broker::validate_usage(&usage).is_err());
    usage["actualMinorUnits"] = Value::Null;
    usage["outputTokens"] = json!("01");
    assert!(broker::validate_usage(&usage).is_err());
}

#[test]
fn self_managed_turn_requires_approved_input_and_both_publications() {
    use crate::opencode_session::android_host_plan::{HostAuthorization, HostPlan};
    let Some(env) = fixture() else { return };
    let mut journal = env.journal();
    let mut plan = make_plan();
    let now = crate::job_store::now();
    let expires = now + 120_000;
    let input = encode(&json!({"messages":[{"role":"user","content":plan.user_text}]})).unwrap();
    plan.input_hash = digest(&input);
    let limit = json!({"maxCalls":1,"maxInputTokens":1024,"maxOutputTokens":512,
        "timeoutMs":15000,"pricingVersion":null,"currency":null,"maxMinorUnits":null,"payer":"self_managed"});
    let approved = HostPlan::from_value(json!({
        "schema":"gg-android-opencode-turn-plan/1","planId":plan.plan_id,"binding":journal.binding,
        "branchId":Uuid::new_v4().to_string(),"localSessionId":Uuid::new_v4().to_string(),
        "upstreamSessionId":plan.upstream_session_id,"profileRevision":plan.grant.profile_revision,
        "modelProfileId":plan.grant.model_profile_id,"modelProfileHash":digest(b"profile"),
        "endpoint":{"endpointProfileId":plan.grant.endpoint_profile_id,"endpointRevision":"1",
            "endpointHash":digest(b"endpoint"),"providerId":"local","modelId":"model",
            "protocol":"chat_completions","egress":"owned_local","credentialVersion":null},
        "context":{"snapshotHash":digest(b"snapshot"),"contextHash":digest(b"context"),
            "schemaCatalogHash":digest(b"schema"),"skillVersions":[],
            "egressScopeHash":digest(b"egress"),"proposalSchemaHash":digest(b"proposal")},
        "promptHash":digest(plan.user_text.as_bytes()),"inputHash":plan.input_hash,
        "allowedTools":[],"limit":limit,"expiresAtUnixMs":expires,
    }))
    .unwrap();
    plan.plan_hash = approved.plan_hash().unwrap();
    plan.grant_hash = plan
        .grant
        .hash(
            &plan.plan_id,
            &plan.plan_hash,
            &plan.model_call_id,
            &plan.input_hash,
        )
        .unwrap();
    let authorization = HostAuthorization::from_value(json!({
        "schema":"gg-android-opencode-turn-authorization/1",
        "authorizationReceiptId":plan.grant.authorization_receipt_id,
        "planId":plan.plan_id,"planHash":plan.plan_hash,
        "localPrincipalId":env.scope.local_principal_id,"egressScopeHash":digest(b"egress"),
        "limit":limit,"expiresAtUnixMs":expires,
    }))
    .unwrap();
    let stored = StoredPlan {
        plan: approved,
        authorization,
        input,
    };
    assert!(journal.start_authorized_turn(&plan, &stored, expires).is_err());
    let mut altered = stored.clone();
    altered.input.push(0);
    assert!(journal.start_authorized_turn(&plan, &altered, now).is_err());
    assert!(matches!(
        journal.start_authorized_turn(&plan, &stored, now).unwrap(),
        StartOutcome::Created(_)
    ));
    let key = plan.key();
    journal
        .confirm_publication(&key, &publication(&plan, None))
        .unwrap();
    assert!(matches!(
        journal.claim_model(&key).unwrap(),
        ClaimOutcome::Claimed(_)
    ));
    // 同事务登记的费用冲突应同时撤回结果，不能留下半条成功回执。
    assert!(
        journal
            .record_model_response(&key, "{}", &proposal_hash("{}"), &settled_usage())
            .is_err()
    );
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::InFlight);
    let mut usage = empty_usage(true);
    usage["inputTokens"] = json!("10");
    usage["outputTokens"] = json!("6");
    let provider_id = "chatcmpl-provider_01";
    let hash = proposal_hash("{}");
    assert!(
        journal
            .record_provider_response(&key, "{}", &hash, &usage, provider_id)
            .is_err()
    );
    usage["providerReceiptRef"] = json!(Uuid::new_v4().to_string());
    for bad in [
        "",
        "sk-secret",
        "task\nother",
        "{}",
        "https://example.test/",
        "key with spaces",
        &"a".repeat(257),
    ] {
        assert!(
            journal
                .record_provider_response(&key, "{}", &hash, &usage, bad)
                .is_err()
        );
    }
    assert_eq!(journal.read_model(&key).unwrap().0.phase, ModelPhase::InFlight);
    let waiting = journal
        .record_provider_response(&key, "{}", &hash, &usage, provider_id)
        .unwrap();
    assert_eq!(waiting.phase, "running");
    assert_eq!(
        journal
            .record_provider_response(&key, "{}", &hash, &usage, provider_id)
            .unwrap(),
        waiting
    );
    assert!(
        journal
            .record_provider_response(&key, "{}", &hash, &usage, "task_alias")
            .is_err()
    );
    let mut different = usage.clone();
    different["providerReceiptRef"] = json!(Uuid::new_v4().to_string());
    assert!(
        journal
            .record_provider_response(&key, "{}", &hash, &different, provider_id)
            .is_err()
    );
    drop(journal);
    let mut journal = env.journal();
    let actual = journal.broker_receipt(&key).unwrap();
    assert_eq!(actual["providerId"], provider_id);
    assert_eq!(actual["usage"], usage);
    assert_eq!(actual["usage"]["billingState"], "not_applicable");
    assert_eq!(actual["usage"]["actualMinorUnits"], Value::Null);
    let success = journal
        .confirm_publication(&key, &publication(&plan, Some("{}")))
        .unwrap();
    assert_eq!(success.phase, "succeeded");
    assert_eq!(success.last_event_seq, "3");
    assert_eq!(journal.broker_receipt(&key).unwrap()["usage"], usage);
}

#[test]
fn provider_receipt_reuse_rolls_back_body_and_usage() {
    let Some(env) = fixture() else { return };
    let mut journal = env.journal();
    let first = make_plan();
    let key = claim(&mut journal, &first);
    let usage = settled_usage();
    let hash = proposal_hash("{}");
    journal
        .record_provider_response(&key, "{}", &hash, &usage, "completion-1")
        .unwrap();
    journal
        .confirm_publication(&key, &publication(&first, Some("{}")))
        .unwrap();
    let next = make_plan();
    let another = next.key();
    journal.start_turn(&next).unwrap();
    let mut start = publication(&next, None);
    start.generation = 4;
    start.image_hash = digest(b"four");
    journal.confirm_publication(&another, &start).unwrap();
    journal.claim_model(&another).unwrap();
    assert_eq!(
        journal
            .record_provider_response(&another, "{}", &hash, &usage, "completion-2")
            .unwrap_err(),
        wire::CONFLICT
    );
    assert_eq!(
        journal.read_model(&another).unwrap().0.phase,
        ModelPhase::InFlight
    );
    let receipt = journal.broker_receipt(&another).unwrap();
    assert!(receipt.get("providerId").is_none());
    assert_eq!(receipt["usage"], empty_usage(false));
    assert_eq!(
        journal.broker_receipt(&key).unwrap()["providerId"],
        "completion-1"
    );
}

#[test]
fn recovery_is_read_only_and_uses_latest_turn_in_the_same_session_and_slot() {
    let Some(env) = fixture() else { return };
    let first = make_plan();
    let upstream = &first.upstream_session_id;
    let mut journal = env.journal();
    assert_eq!(journal.verify_existing(&first).unwrap_err(), wire::NOT_FOUND);
    assert_eq!(journal.session_start(upstream).unwrap_err(), wire::NOT_FOUND);
    assert_eq!(
        journal.session_start("msg_wrong").unwrap_err(),
        wire::INVALID_REQUEST
    );
    let first_key = begin(&mut journal, &first);
    assert!(!journal.is_stopped(&first_key).unwrap());
    assert_eq!(
        journal.session_start(upstream).unwrap(),
        (first.plan_id.clone(), first.start_request_id.clone())
    );
    let snapshot = journal.read_turn(&first_key, 0, 64).unwrap();
    drop(journal);
    let mut journal = env.journal();
    assert_eq!(journal.verify_existing(&first).unwrap(), snapshot.turn);
    assert_eq!(
        journal.claim_model(&first_key).unwrap(),
        ClaimOutcome::Existing(snapshot.turn.clone())
    );
    assert_eq!(journal.read_turn(&first_key, 0, 64).unwrap(), snapshot);
    let mut other = first.clone();
    other.user_text.push('!');
    assert_eq!(journal.verify_existing(&other).unwrap_err(), wire::CONFLICT);
    other = first.clone();
    other.grant.authorization_receipt_id = Uuid::new_v4().to_string();
    other.grant_hash = other
        .grant
        .hash(
            &other.plan_id,
            &other.plan_hash,
            &other.model_call_id,
            &other.input_hash,
        )
        .unwrap();
    assert_eq!(journal.verify_existing(&other).unwrap_err(), wire::CONFLICT);
    let mut forged = first_key.clone();
    forged.input_hash = digest(b"other");
    assert_eq!(journal.is_stopped(&forged).unwrap_err(), wire::CONFLICT);
    journal.stop_turn(&first_key).unwrap();
    assert!(journal.is_stopped(&first_key).unwrap());

    let second = make_plan();
    journal.start_turn(&second).unwrap();
    journal.stop_turn(&second.key()).unwrap();
    let mut third = make_plan();
    third.upstream_session_id = "ses_other".to_owned();
    journal.start_turn(&third).unwrap();
    assert_eq!(
        journal.session_start(upstream).unwrap(),
        (second.plan_id.clone(), second.start_request_id.clone())
    );
    assert_eq!(
        journal.session_start("ses_other").unwrap(),
        (third.plan_id.clone(), third.start_request_id.clone())
    );
    assert_eq!(journal.verify_existing(&first).unwrap().phase, "cancelled");
    assert_eq!(journal.session_plan(upstream,&first.start_request_id).unwrap(),first.plan_id);
    assert_eq!(journal.session_plan("ses_other",&first.start_request_id).unwrap_err(),wire::SCOPE_MISMATCH);
    assert!(!journal.result_published(&first_key).unwrap());
    assert_eq!(
        journal.session_start(upstream).unwrap(),
        (second.plan_id.clone(), second.start_request_id.clone())
    );
    drop(journal);
    let mut scope = env.scope.clone();
    scope.service_store_id = Uuid::new_v4().to_string();
    scope.project_id = Uuid::new_v4().to_string();
    let mut another = AndroidTurnJournal::open(&env.core, &env.dir, &env.installed, &scope).unwrap();
    assert_eq!(another.session_start(upstream).unwrap_err(), wire::NOT_FOUND);
    assert_eq!(another.verify_existing(&first).unwrap_err(), wire::NOT_FOUND);
    assert_eq!(another.is_stopped(&first_key).unwrap_err(), wire::NOT_FOUND);
    // 授权唯一键跨槽生效，原回执不能拿到另一工程再使用一次。
    assert_eq!(another.start_turn(&first).unwrap_err(), wire::CONFLICT);
    assert!(matches!(
        another.start_turn(&make_plan()).unwrap(),
        StartOutcome::Created(_)
    ));
    drop(another);
    let journal = env.journal();
    assert_eq!(
        journal.session_start(upstream).unwrap(),
        (second.plan_id, second.start_request_id)
    );
}
