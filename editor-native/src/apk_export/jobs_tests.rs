//! 真实 SQLite 作业库上的 APK 作业持久化。需要环境变量 GG_TEST_NATIVE_BUNDLE 指向带原生清单的构建目录；
//! 缺失时跳过，不计为通过。
use super::jobs::{ApkJobs, SourceBinding, STAGES};
use crate::core_host::CoreHost;
use serde_json::{Value, json};
use std::path::Path;
use uuid::Uuid;

fn snapshot() -> Value {
    json!({"projectId": Uuid::new_v4().to_string(), "branchId": Uuid::new_v4().to_string(),
        "snapshotId": Uuid::new_v4().to_string(), "headRevision": "7",
        "manifestHash": format!("sha256:{}", "a".repeat(64)),
        "schemaCatalogHash": format!("sha256:{}", "b".repeat(64))})
}
fn options() -> Value {
    json!({"targetProfileId": "apk-webview-v1",
        "targetRulesetHash": "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046",
        "exportConfigDocumentId": Uuid::new_v4().to_string(), "buildType": "debug", "includeSourceMaps": false,
        "signingCredentialRef": "keystore:dev"})
}
fn source(snapshot: &Value) -> SourceBinding {
    SourceBinding {
        project_id: snapshot["projectId"].as_str().unwrap().to_owned(),
        branch_id: snapshot["branchId"].as_str().unwrap().to_owned(),
        directory: "fixture.ggproject".into(),
        host_instance_id: Uuid::new_v4().to_string(),
        session_id: Uuid::new_v4().to_string(),
        core_instance_id: Uuid::new_v4().to_string(),
    }
}
fn rejected<T>(work: impl FnOnce() -> Result<T, String>) -> String {
    match work() {
        Ok(_) => String::new(),
        Err(code) => code,
    }
}

#[test]
fn apk_jobs_persist_stages_plans_and_requests() {
    let Some(bundle) = std::env::var_os("GG_TEST_NATIVE_BUNDLE") else {
        eprintln!("skipped: GG_TEST_NATIVE_BUNDLE 未设置，作业库持久化测试未运行");
        return;
    };
    // Core 要求根目录是规范绝对路径：放在工作区 out 下，不依赖可能带重解析点的临时目录。
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("out").join(format!("apk-jobs-smoke-{}", Uuid::new_v4()));
    let projects = root.join("projects");
    std::fs::create_dir_all(&projects).unwrap();
    {
        let host = CoreHost::open(Path::new(&bundle), &projects).expect("打开 Core 宿主");
        let mut jobs = ApkJobs::open(&host, &projects).expect("打开作业库");
        let snapshot = snapshot();
        let source = source(&snapshot);
        let options = options();
        let command = json!({"method": "artifact.prepare", "snapshot": snapshot, "profileId": "apk-webview-v1",
            "options": options, "inputGrants": [], "outputScopeHash": format!("sha256:{}", "c".repeat(64))});
        let request = Uuid::new_v4();
        // 选项必须闭合：空签名引用在落库前就被拒绝。
        let mut unsigned = options.clone();
        unsigned["signingCredentialRef"] = Value::Null;
        assert_eq!(
            rejected(|| jobs.claim(request, &source, &snapshot, &unsigned, &command).map(|_| ())),
            "TARGET_PROFILE_UNSUPPORTED"
        );
        let (job, retain) = jobs.claim(request, &source, &snapshot, &options, &command).unwrap();
        assert_eq!(
            jobs.claim(request, &source, &snapshot, &options, &command).unwrap(),
            (job.clone(), retain.clone())
        );
        let mut other = command.clone();
        other["outputScopeHash"] = json!(format!("sha256:{}", "f".repeat(64)));
        assert_eq!(
            rejected(|| jobs.claim(request, &source, &snapshot, &options, &other).map(|_| ())),
            "IDEMPOTENCY_CONFLICT"
        );
        let mut foreign = snapshot.clone();
        foreign["branchId"] = json!(Uuid::new_v4().to_string());
        assert_eq!(
            rejected(|| jobs.claim(Uuid::new_v4(), &source, &foreign, &options, &command).map(|_| ())),
            "SNAPSHOT_MISMATCH"
        );
        let row = jobs.job(&job).unwrap();
        assert_eq!(row.state, "PREPARED");
        assert_eq!(row.phase, "prepare");
        for (ordinal, (stage, _)) in STAGES.iter().enumerate() {
            let row = jobs.stage(&job, stage).unwrap();
            assert_eq!(row.state, "PREPARED");
            assert_eq!(row.attempt, 0);
            let _ = ordinal;
        }
        // 前一阶段未成功时不得开始下一阶段；保留快照登记后才进入队列。
        assert_eq!(rejected(|| jobs.begin(&job, "compile", "in")), "NOT_READY");
        assert_eq!(rejected(|| jobs.begin(&job, "prepare", "in")), "NOT_READY");
        // 保留请求号必须是登记时的那一个：换一个请求号不能把作业推进到队列。
        assert_eq!(
            rejected(|| jobs.retained(&job, &Uuid::new_v4().to_string(), &Uuid::new_v4().to_string())),
            "RETAIN_REQUEST_MISMATCH"
        );
        let consumer = Uuid::new_v4().to_string();
        jobs.retained(&job, &retain, &consumer).unwrap();
        assert_eq!(jobs.job(&job).unwrap().consumer_id, Some(consumer));
        assert_eq!(jobs.job(&job).unwrap().state, "QUEUED");
        assert_eq!(jobs.begin(&job, "prepare", "sha256:in").unwrap(), 1);
        assert_eq!(jobs.stage(&job, "prepare").unwrap().state, "RUNNING");
        jobs.finish(&job, "prepare", "sha256:out", &json!({"diagnostics": []})).unwrap();
        assert_eq!(jobs.job(&job).unwrap().phase, "execute");
        jobs.record_plan(&job, &Uuid::new_v4().to_string(), &format!("sha256:{}", "d".repeat(64)),
            &json!({"planId": job}), &format!("sha256:{}", "e".repeat(64)), "bridge-plan", "bridge-hash").unwrap();
        // 原请求结果只写一次；正文不同即冲突；查询返回同一回执。
        let bridge = Uuid::new_v4().to_string();
        let reply = json!({"ok": true, "data": {"planId": "bridge-plan"}});
        jobs.record_reply(&job, &bridge, "bridge.prepare", "hash-a", &reply).unwrap();
        jobs.record_reply(&job, &bridge, "bridge.prepare", "hash-a", &reply).unwrap();
        assert_eq!(
            rejected(|| jobs.record_reply(&job, &bridge, "bridge.prepare", "hash-b", &reply)),
            "IDEMPOTENCY_CONFLICT"
        );
        assert_eq!(jobs.reply(&bridge).unwrap().unwrap()["reply"], reply);
        assert_eq!(jobs.begin(&job, "compile", "sha256:in").unwrap(), 1);
        // 签名或发布结果未知时进入 reconcile；其它失败停在 terminal。
        jobs.fail(&job, "compile", &json!([{"code": "COOK_FAILED"}]), false).unwrap();
        let row = jobs.job(&job).unwrap();
        assert_eq!((row.state.as_str(), row.phase.as_str(), row.recovery.as_str()), ("FAILED", "terminal", "none"));
        let request2 = Uuid::new_v4();
        let (job2, retain2) = jobs.claim(request2, &source, &snapshot, &options, &command).unwrap();
        jobs.retained(&job2, &retain2, &Uuid::new_v4().to_string()).unwrap();
        for stage in ["prepare", "compile", "project", "assemble", "sign", "verify"] {
            jobs.begin(&job2, stage, "sha256:in").unwrap();
            jobs.finish(&job2, stage, "sha256:out", &json!({"stage": stage})).unwrap();
        }
        jobs.begin(&job2, "publish", "sha256:in").unwrap();
        jobs.fail(&job2, "publish", &json!([{"code": "SAF_WRITE_UNKNOWN"}]), true).unwrap();
        let row = jobs.job(&job2).unwrap();
        assert_eq!((row.state.as_str(), row.phase.as_str(), row.recovery.as_str()), ("NEEDS_USER", "recovery", "reconcile"));
    }
    drop(root);
}