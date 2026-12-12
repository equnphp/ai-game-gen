//! 受管宿主与 PIE 子进程的固定协议。调用方持有进程并负责管道截止、取消和回收。

#[path = "android_pie_frame.rs"]
mod frame;
pub use frame::Frame;

use super::{Result, android_wire as wire};
use crate::job_store::digest;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    sync::OnceLock,
};

const SCHEMA: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/android-opencode-pie-store.1/worker.schema.json"
);
const SCHEMA_HASH: &str = "sha256:a2b8bf60ed2aaa825c9571d8d2150b488ba8664c35f3c584fba926c3d380e4c8";
const VERIFY_STORE_SCHEMA: &[u8] = include_bytes!(
    "../../../native/contracts/opencode/android-opencode-store-binder.1/verify-store.schema.json"
);
const VERIFY_STORE_HASH: &str =
    "sha256:b521c68b95111627221e7310a8b38b7224752d0fa4cd9389745bba6b74e2236c";
const ANCHOR: [&str; 8] = [
    "protocolVersion",
    "runEpoch",
    "seq",
    "requestId",
    "bindingHash",
    "baseGeneration",
    "baseImageHash",
    "requestHash",
];
static VALIDATOR: OnceLock<Result<jsonschema::Validator>> = OnceLock::new();
static VERIFY_STORE_VALIDATOR: OnceLock<Result<jsonschema::Validator>> = OnceLock::new();

/// 由已验安装和当代连接供给。上层仍负责启动真正的已核 PIE 和选择实际 bundle 字节。
pub struct WorkerIdentity {
    pub runtime_build: String,
    pub closure_hash: String,
    pub bundle_hash: String,
    pub epoch: String,
}

pub struct WorkerWire {
    identity: WorkerIdentity,
    next: u64,
    closed: bool,
    verify_store: bool,
}

/// 请求参量由上层从已授权的会话或持久映像租约构造。
pub struct Call<'a> {
    pub op: &'a str,
    pub request_id: &'a str,
    pub binding_hash: &'a str,
    pub base_generation: u64,
    pub base_image_hash: Option<&'a str>,
    pub params: Value,
    pub image: &'a [u8],
}

impl WorkerWire {
    pub fn new(identity: WorkerIdentity) -> Self {
        Self {
            identity,
            next: 1,
            closed: false,
            verify_store: false,
        }
    }

    /// 只在同代组件登记和宿主的固定存储策略一致时启用只读扩展。
    pub fn with_store_policy(identity: WorkerIdentity, policy_hash: &str) -> Result<Self> {
        if policy_hash != super::android_store_binder::POLICY_HASH {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        Ok(Self {
            verify_store: true,
            ..Self::new(identity)
        })
    }

    pub fn boot(
        &mut self,
        input: &mut impl Read,
        output: &mut impl Write,
        bundle: &[u8],
    ) -> Result<()> {
        if self.closed || self.next != 1 {
            return Err(wire::STALE_EPOCH.into());
        }
        let info = &self.identity;
        let request = json!({
            "protocolVersion":frame::PROTOCOL, "type":"boot", "seq":"1",
            "runEpoch":info.epoch, "runtimeBuild":info.runtime_build,
            "closureHash":info.closure_hash, "bundleHash":info.bundle_hash,
            "payload":{"kind":"worker_bundle","bytes":bundle.len(),"sha256":info.bundle_hash},
        });
        self.exchange(input, output, request, bundle, |request, reply| {
            if reply.header["type"] != "bootAck" {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            echoed(
                request,
                &reply.header,
                &[
                    "protocolVersion",
                    "runEpoch",
                    "seq",
                    "runtimeBuild",
                    "closureHash",
                    "bundleHash",
                ],
            )
        })?;
        Ok(())
    }

    pub fn call(
        &mut self,
        input: &mut impl Read,
        output: &mut impl Write,
        call: Call<'_>,
    ) -> Result<Frame> {
        if self.closed || self.next < 2 {
            return Err(wire::STALE_EPOCH.into());
        }
        if call.op == "verifyStore" && !self.verify_store {
            return Err(wire::UNAVAILABLE.into());
        }
        if i64::try_from(call.base_generation).is_err() {
            return Err(wire::LIMIT.into());
        }
        if call.op == "readSession"
            && call.params["limit"]
                .as_u64()
                .is_none_or(|value| !(1..=256).contains(&value))
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        let no_image = matches!(call.op, "health" | "initStore");
        if no_image != (call.base_generation == 0)
            || no_image != call.base_image_hash.is_none()
            || no_image != call.image.is_empty()
        {
            return Err(wire::INVALID_REQUEST.into());
        }
        let db = &call.params["dbBinding"];
        let binding = if call.op == "health" {
            None
        } else {
            let binding = stable_binding([
                text(db, "localPrincipalId")?,
                text(db, "projectId")?,
                text(db, "serviceStoreId")?,
                text(db, "componentId")?,
                text(db, "generation")?,
                text(db, "runtimeBuild")?,
            ])?;
            if db["runtimeBuild"] != self.identity.runtime_build
                || digest(binding.as_bytes()) != call.binding_hash
            {
                return Err(wire::SCOPE_MISMATCH.into());
            }
            Some(binding)
        };
        let preimage = if call.op == "createSession" {
            json!([
                binding,
                call.request_id,
                text(&call.params, "localSessionId")?
            ])
        } else {
            json!({"op":call.op,"bindingHash":call.binding_hash,"params":call.params})
        };
        let raw = serde_json::to_vec(&preimage).map_err(|_| wire::INVALID_REQUEST)?;
        let request_hash = digest(&raw);
        let payload = if no_image {
            json!({"kind":"none","bytes":0,"sha256":null})
        } else {
            json!({"kind":"sqlite_image","bytes":call.image.len(),"sha256":call.base_image_hash})
        };
        let request = json!({
            "protocolVersion":frame::PROTOCOL, "type":"call", "seq":self.next.to_string(),
            "runEpoch":self.identity.epoch, "requestId":call.request_id, "bindingHash":call.binding_hash,
            "baseGeneration":call.base_generation.to_string(), "baseImageHash":call.base_image_hash,
            "requestHash":request_hash, "op":call.op, "params":call.params, "payload":payload,
        });
        let build = self.identity.runtime_build.clone();
        self.exchange(input, output, request, call.image, |request, reply| {
            check_call_reply(request, reply)?;
            if request["op"] == "health"
                && reply.header["ok"] == true
                && reply.header["data"]["runtimeBuild"] != build
            {
                return Err(wire::IDENTITY_MISMATCH.into());
            }
            Ok(())
        })
    }

    fn exchange(
        &mut self,
        input: &mut impl Read,
        output: &mut impl Write,
        request: Value,
        body: &[u8],
        check: impl FnOnce(&Value, &Frame) -> Result<()>,
    ) -> Result<Frame> {
        let validator = validator(request["op"] == "verifyStore")?;
        if !validator.is_valid(&request) {
            return Err(wire::INVALID_REQUEST.into());
        }
        // 一旦开始交换，任何失败都会封闭该流。调用方丢弃候选并终止进程。
        self.closed = true;
        frame::write_frame(output, &request, body)?;
        let reply = frame::read_frame(input)?;
        if !validator.is_valid(&reply.header) {
            return Err(wire::INVALID_REQUEST.into());
        }
        check(&request, &reply)?;
        self.next = self.next.checked_add(1).ok_or(wire::LIMIT)?;
        self.closed = false;
        Ok(reply)
    }
}

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value[field]
        .as_str()
        .ok_or_else(|| wire::INVALID_REQUEST.into())
}

pub(super) fn stable_binding(parts: [&str; 6]) -> Result<String> {
    let [principal, project, store, component, generation, build] = parts;
    serde_json::to_string(&(
        "gg-opencode-android-store/1",
        principal,
        project,
        store,
        component,
        generation,
        build,
    ))
    .map_err(|_| wire::INVALID_REQUEST.into())
}

fn echoed(request: &Value, reply: &Value, keys: &[&str]) -> Result<()> {
    if keys.iter().all(|key| request[*key] == reply[*key]) {
        Ok(())
    } else {
        Err(wire::IDENTITY_MISMATCH.into())
    }
}

fn check_call_reply(request: &Value, reply: &Frame) -> Result<()> {
    let response = &reply.header;
    if response["type"] != "reply" || response["op"] != request["op"] {
        return Err(wire::IDENTITY_MISMATCH.into());
    }
    echoed(request, response, &ANCHOR)?;
    if response["ok"] == false {
        return Ok(());
    }
    let params = &request["params"];
    let data = &response["data"];
    match text(request, "op")? {
        "initStore" => echoed(params, data, &["toMigrationsHash"])?,
        "verifyStore" => echoed(params, data, &["migrationsHash"])?,
        "createSession" => {
            echoed(params, data, &["localSessionId"])?;
            let expected = if data["outcome"] == "created" {
                "sqlite_image"
            } else {
                "none"
            };
            if response["payload"]["kind"] != expected {
                return Err(wire::INVALID_REQUEST.into());
            }
        }
        "readSession" => {
            echoed(params, data, &["upstreamSessionId"])?;
            let limit = params["limit"]
                .as_u64()
                .and_then(|limit| u16::try_from(limit).ok())
                .ok_or(wire::INVALID_REQUEST)?;
            wire::validate_pipe_messages(
                &reply.payload,
                reply.payload.len(),
                text(&response["payload"], "sha256")?,
                limit,
                text(params, "upstreamSessionId")?,
            )?;
        }
        "getCreateStatus" => {
            echoed(params, data, &["targetRequestId"])?;
            match text(data, "status")? {
                "known"
                    if data["localSessionId"] == params["localSessionId"]
                        && data["upstreamSessionId"].is_string()
                        && data["originalRequestHash"].is_string() => {}
                "needs_confirmation"
                    if (data["localSessionId"].is_null()
                        || data["localSessionId"] == params["localSessionId"])
                        && data["upstreamSessionId"].is_null()
                        && data["originalRequestHash"].is_null() => {}
                _ => return Err(wire::INVALID_REQUEST.into()),
            }
        }
        "health" => {}
        _ => return Err(wire::INVALID_REQUEST.into()),
    }
    Ok(())
}

fn validator(verify_store: bool) -> Result<&'static jsonschema::Validator> {
    let (cell, bytes, hash) = if verify_store {
        (
            &VERIFY_STORE_VALIDATOR,
            VERIFY_STORE_SCHEMA,
            VERIFY_STORE_HASH,
        )
    } else {
        (&VALIDATOR, SCHEMA, SCHEMA_HASH)
    };
    cell.get_or_init(|| {
        if digest(bytes) != hash {
            return Err(wire::IDENTITY_MISMATCH.into());
        }
        let schema = serde_json::from_slice(bytes).map_err(|_| wire::INVALID_REQUEST)?;
        jsonschema::draft202012::options()
            .with_retriever(wire::DenyRetriever)
            .build(&schema)
            .map_err(|_| wire::INVALID_REQUEST.into())
    })
    .as_ref()
    .map_err(Clone::clone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn verified_boot_allows_one_ordered_call_and_wrong_epoch_retires_stream() {
        let epoch = "00000000-0000-4000-8000-000000000010";
        let wrong_epoch = "00000000-0000-4000-8000-000000000020";
        let id = "00000000-0000-4000-8000-000000000030";
        let bundle = b"fixture";
        let closure = digest(b"closure");
        let bundle_hash = digest(bundle);
        let binding = digest(b"binding");
        let req_hash = digest(
            &serde_json::to_vec(&json!({"op":"health","bindingHash":binding,"params":{}})).unwrap(),
        );
        let empty = json!({"kind":"none","bytes":0,"sha256":null});
        let boot = json!({
            "protocolVersion":frame::PROTOCOL, "type":"bootAck","seq":"1", "runEpoch":epoch,
            "runtimeBuild":"android-test", "closureHash":closure, "bundleHash":bundle_hash, "payload":empty,
        });
        let mut health = json!({
            "protocolVersion":frame::PROTOCOL, "type":"reply", "op":"health", "ok":true,
            "seq":"2","runEpoch":epoch,"requestId":id,"bindingHash":binding,"requestHash":req_hash,
            "baseGeneration":"0","baseImageHash":null,
            "data":{"healthy":true,"runtimeBuild":"android-test","openCodeVersion":"1.3.14","bunVersion":"1.4.5"}, "payload":empty,
        });
        let call = || Call {
            op: "health",
            request_id: id,
            binding_hash: &binding,
            base_generation: 0,
            base_image_hash: None,
            params: json!({}),
            image: &[],
        };
        let mut wire = WorkerWire::new(WorkerIdentity {
            runtime_build: "android-test".into(),
            closure_hash: closure,
            bundle_hash,
            epoch: epoch.into(),
        });
        let mut bytes = Vec::new();
        frame::write_frame(&mut bytes, &boot, &[]).unwrap();
        frame::write_frame(&mut bytes, &health, &[]).unwrap();
        health["seq"] = json!("3");
        health["runEpoch"] = json!(wrong_epoch);
        frame::write_frame(&mut bytes, &health, &[]).unwrap();
        let mut input = Cursor::new(bytes);
        let mut output = Vec::new();
        wire.boot(&mut input, &mut output, bundle).unwrap();
        let reply = wire.call(&mut input, &mut output, call()).unwrap();
        assert_eq!(reply.header["data"]["healthy"], true);
        assert_eq!(
            wire.call(&mut input, &mut output, call()).unwrap_err(),
            wire::IDENTITY_MISMATCH
        );
        assert_eq!(
            wire.call(&mut input, &mut output, call()).unwrap_err(),
            wire::STALE_EPOCH
        );
    }
}
