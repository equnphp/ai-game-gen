// 固定离线 worker 的启动适配器。stdin/stdout 只传约定的二进制帧。
// 此文件作为受管 OpenCode 输入经签名 APK 提供，编辑器与宿主仍使用原生实现。
const { readSync, writeSync } = require("node:fs");
const { createHash } = require("node:crypto");
const protocolVersion = "gg-android-opencode-pie-worker/1";
const maxHeader = 32 * 1024;
const maxImage = 8 * 1024 * 1024;
const maxBundle = 32 * 1024 * 1024;
const maxPage = 2 * 1024 * 1024;
const maxResultImage = 8650752;
const maxGeneration = 9223372036854775807n;
const maxSequence = 18446744073709551615n;
const headerKeys = "protocolVersion runEpoch seq type requestId bindingHash baseGeneration baseImageHash requestHash op";
const sha = /^sha256:[0-9a-f]{64}$/u;
const uuid = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u;
const counter = /^(0|[1-9][0-9]{0,18})$/u;
const upstream = /^ses[A-Za-z0-9_-]{1,125}$/u;
const message = /^msg[A-Za-z0-9_-]{1,125}$/u;
const empty = { kind: "none", bytes: 0, sha256: null };
const cjsHeader = "// @bun @bun-cjs\n";
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

function requireThat(condition) {
    if (!condition) throw new Error("OPENCODE_WORKER_PROTOCOL");
}

function digest(bytes) {
    return "sha256:" + createHash("sha256").update(bytes).digest("hex");
}

function match(pattern, text) {
    return typeof text === "string" && pattern.exec(text)?.[0] === text;
}

function exactKeys(value, keys) {
    const names = keys.split(" ").filter(Boolean);
    requireThat(value !== null && typeof value === "object" && !Array.isArray(value)
        && Object.keys(value).length === names.length
        && names.every(key => Object.hasOwn(value, key)));
}

// 只接受实际合同里的 JSON 对象、字符串、null 和无符号整数。先核重复键，再解析载荷。
function readHeader(bytes) {
    const text = decoder.decode(bytes);
    const whitespace = /[ \t\n\r]*/y;
    const string = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
    const atomic = /null|0|[1-9][0-9]*/y;
    let offset = 0;
    function token(pattern) {
        pattern.lastIndex = offset;
        const part = pattern.exec(text);
        requireThat(part !== null);
        offset = pattern.lastIndex;
        return part[0];
    }
    function readString() {
        const value = JSON.parse(token(string));
        requireThat(!value.includes("\0") && value.isWellFormed());
        return value;
    }
    function readValue(depth) {
        requireThat(depth <= 32);
        token(whitespace);
        if (text[offset] === '"') return readString();
        if (text[offset] !== "{") {
            const part = token(atomic);
            if (part === "null") return null;
            const value = Number(part);
            requireThat(Number.isSafeInteger(value));
            return value;
        }
        const object = Object.create(null);
        offset++;
        token(whitespace);
        if (text[offset] === "}") {
            offset++;
            return object;
        }
        for (;;) {
            token(whitespace);
            const key = readString();
            requireThat(!Object.hasOwn(object, key));
            token(whitespace);
            requireThat(text[offset++] === ":");
            object[key] = readValue(depth + 1);
            token(whitespace);
            const next = text[offset++];
            if (next === "}") return object;
            requireThat(next === ",");
        }
    }
    const header = readValue(0);
    token(whitespace);
    requireThat(offset === text.length && header !== null && typeof header === "object");
    return header;
}

function ordered(value) {
    if (Array.isArray(value)) return value.map(ordered);
    if (value === null || typeof value !== "object") return value;
    const normalized = Object.create(null);
    for (const key of Object.keys(value).sort()) normalized[key] = ordered(value[key]);
    return normalized;
}

function jsonHash(value) {
    return digest(JSON.stringify(ordered(value)));
}

function readBytes(count, frameStart = false) {
    const bytes = Buffer.allocUnsafe(count);
    for (let seen = 0; seen < count;) {
        const size = readSync(0, bytes, seen, count - seen, null);
        if (size === 0) {
            if (frameStart && seen === 0) return null;
            throw new Error("OPENCODE_WORKER_PROTOCOL");
        }
        seen += size;
    }
    return bytes;
}

function readFrame() {
    const prefix = readBytes(8, true);
    if (prefix === null) return null;
    const headBytes = prefix.readUInt32LE(0);
    const bodyBytes = prefix.readUInt32LE(4);
    requireThat(headBytes > 0 && headBytes <= maxHeader);
    const header = readHeader(readBytes(headBytes));
    const info = header.payload;
    exactKeys(info, info.kind === "turn_result_image"
        ? "kind bytes sha256 imageBytes imageSha256 resultSha256" : "kind bytes sha256");
    requireThat(info.bytes === bodyBytes);
    switch (info.kind) {
        case "worker_bundle":
            requireThat(header.type === "boot" && bodyBytes > 0 && bodyBytes <= maxBundle);
            break;
        case "sqlite_image":
            requireThat(header.type === "call" && bodyBytes >= 512 && bodyBytes <= maxImage);
            break;
        case "turn_result_image":
            requireThat(header.type === "call" && header.op === "persistTurnResult"
                && bodyBytes >= 513 && bodyBytes <= maxResultImage);
            break;
        case "none":
            requireThat(header.type === "call" && bodyBytes === 0 && info.sha256 === null);
            break;
        default:
            throw new Error("OPENCODE_WORKER_PROTOCOL");
    }
    if (bodyBytes) requireThat(match(sha, info.sha256));
    const body = readBytes(bodyBytes);
    if (bodyBytes) requireThat(digest(body) === info.sha256);
    return { header, body };
}

function writeFully(bytes) {
    for (let sent = 0; sent < bytes.length;) {
        const count = writeSync(1, bytes, sent, bytes.length - sent, null);
        requireThat(count > 0);
        sent += count;
    }
}

function send(header, kind = "none", bytes = Buffer.alloc(0)) {
    const view = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    const limit = kind === "sqlite_image" ? maxImage : maxPage;
    const minimum = kind === "sqlite_image" ? 512 : 1;
    requireThat(kind === "none" ? view.length === 0 : view.length >= minimum && view.length <= limit);
    const raw = Buffer.from(JSON.stringify({
        ...header, payload: view.length === 0 ? empty : { kind, bytes: view.length, sha256: digest(view) },
    }));
    requireThat(raw.length <= maxHeader);
    const prefix = Buffer.alloc(8);
    prefix.writeUInt32LE(raw.length, 0);
    prefix.writeUInt32LE(view.length, 4);
    writeFully(prefix);
    writeFully(raw);
    writeFully(view);
}

function loadWorker() {
    const frame = readFrame();
    requireThat(frame !== null);
    const { header, body } = frame;
    exactKeys(header, "protocolVersion runEpoch seq type runtimeBuild closureHash bundleHash payload");
    requireThat(header.protocolVersion === protocolVersion && header.type === "boot"
        && header.seq === "1" && match(uuid, header.runEpoch)
        && typeof header.runtimeBuild === "string" && header.runtimeBuild.length > 0
        && header.runtimeBuild.length <= 128 && match(sha, header.closureHash)
        && header.payload.kind === "worker_bundle" && header.bundleHash === header.payload.sha256
        && Bun.version === "1.4.5");
    // CJS 来源、安装闭包及进程身份由 Service 事先审核；这里只接受该次 Boot 对应的实际字节。
    const source = decoder.decode(body);
    requireThat(source.startsWith(cjsHeader));
    const bundleRequire = (id) => {
        if (id === "bun:sqlite" || id === "crypto") return require(id);
        throw new Error("OPENCODE_WORKER_PROTOCOL");
    };
    const factory = new Function("return " + source.slice(cjsHeader.length))();
    const module = { exports: {} };
    factory(module.exports, bundleRequire, module, "/gamegen-opencode/runtime.cjs", "/gamegen-opencode");
    const runtime = module.exports.runtime;
    requireThat(runtime && match(sha, runtime.migrationsHash)
        && ["initStore", "verifyStore", "createSession", "readSession", "getCreateStatus",
            "persistTurnStart", "persistTurnResult", "inspectTurn"]
            .every(name => typeof runtime[name] === "function"));
    send({ ...header, type: "bootAck" });
    return { boot: header, runtime };
}

function bindingFor(header, runtimeBuild) {
    const binding = header.params.dbBinding;
    exactKeys(binding, "localPrincipalId projectId serviceStoreId componentId generation runtimeBuild");
    const { localPrincipalId, projectId, serviceStoreId, componentId, generation } = binding;
    requireThat(match(uuid, localPrincipalId) && match(uuid, projectId) && match(uuid, serviceStoreId)
        && componentId === "opencode" && typeof generation === "string" && generation.length > 0
        && generation.length <= 128 && binding.runtimeBuild === runtimeBuild);
    const stable = JSON.stringify([
        "gg-opencode-android-store/1", localPrincipalId, projectId, serviceStoreId, componentId,
        generation, runtimeBuild,
    ]);
    requireThat(digest(stable) === header.bindingHash);
    return stable;
}

function checkCall(header, boot, seq) {
    exactKeys(header, headerKeys + " params payload");
    requireThat(header.protocolVersion === protocolVersion && header.type === "call"
        && header.seq === seq.toString() && header.runEpoch === boot.runEpoch
        && match(uuid, header.requestId) && match(sha, header.bindingHash)
        && match(counter, header.baseGeneration) && BigInt(header.baseGeneration) <= maxGeneration);
    const params = header.params;
    switch (header.op) {
        case "health": exactKeys(params, ""); break;
        case "initStore":
            exactKeys(params, "dbBinding toMigrationsHash");
            requireThat(match(sha, params.toMigrationsHash));
            break;
        case "verifyStore":
            exactKeys(params, "dbBinding migrationsHash");
            requireThat(match(sha, params.migrationsHash));
            break;
        case "createSession":
            exactKeys(params, "dbBinding localSessionId");
            requireThat(match(uuid, params.localSessionId));
            break;
        case "readSession":
            exactKeys(params, "dbBinding upstreamSessionId limit");
            requireThat(match(upstream, params.upstreamSessionId)
                && Number.isInteger(params.limit) && params.limit >= 1 && params.limit <= 256);
            break;
        case "getCreateStatus":
            exactKeys(params, "dbBinding targetRequestId localSessionId");
            requireThat(match(uuid, params.targetRequestId) && match(uuid, params.localSessionId));
            break;
        case "persistTurnStart":
            exactKeys(params, "dbBinding turnId startRequestId planHash localSessionId upstreamSessionId userMessageId userText modelCallId inputHash grantHash startParamsHash");
            requireThat(match(uuid, params.turnId) && match(uuid, params.startRequestId)
                && match(sha, params.planHash) && match(uuid, params.localSessionId)
                && match(upstream, params.upstreamSessionId) && match(message, params.userMessageId)
                && typeof params.userText === "string" && params.userText.length > 0
                && Buffer.byteLength(params.userText, "utf8") <= 8192 && match(uuid, params.modelCallId)
                && match(sha, params.inputHash) && match(sha, params.grantHash)
                && match(sha, params.startParamsHash));
            break;
        case "persistTurnResult":
            exactKeys(params, "dbBinding turnId startRequestId planHash resultHash resultBytes");
            requireThat(match(uuid, params.turnId) && match(uuid, params.startRequestId)
                && match(sha, params.planHash) && match(sha, params.resultHash)
                && Number.isInteger(params.resultBytes) && params.resultBytes > 0
                && params.resultBytes <= 262144);
            break;
        case "inspectTurn":
            exactKeys(params, "dbBinding turnId startRequestId planHash");
            requireThat(match(uuid, params.turnId) && match(uuid, params.startRequestId)
                && match(sha, params.planHash));
            break;
        default:
            throw new Error("OPENCODE_WORKER_PROTOCOL");
    }
    const noImage = header.op === "health" || header.op === "initStore";
    const turnResult = header.op === "persistTurnResult";
    if (turnResult) {
        exactKeys(header.payload, "kind bytes sha256 imageBytes imageSha256 resultSha256");
        requireThat(header.payload.kind === "turn_result_image"
            && header.baseGeneration !== "0"
            && Number.isInteger(header.payload.imageBytes)
            && header.payload.imageBytes >= 512 && header.payload.imageBytes <= maxImage
            && header.payload.bytes === header.payload.imageBytes + params.resultBytes
            && header.baseImageHash === header.payload.imageSha256
            && match(sha, header.payload.sha256) && match(sha, header.payload.imageSha256)
            && match(sha, header.payload.resultSha256)
            && header.payload.resultSha256 === params.resultHash);
    } else {
        requireThat(noImage === (header.baseGeneration === "0")
            && header.payload.kind === (noImage ? "none" : "sqlite_image")
            && header.baseImageHash === header.payload.sha256
            && (noImage || header.baseGeneration !== "0"));
    }
    const stable = header.op === "health" ? null : bindingFor(header, boot.runtimeBuild);
    const preimage = header.op === "createSession"
        ? [stable, header.requestId, params.localSessionId]
        : { op: header.op, bindingHash: header.bindingHash, params };
    requireThat(jsonHash(preimage) === header.requestHash);
}

const errorCodes = new Set([
    "OPENCODE_IPC_INVALID_REQUEST", "OPENCODE_IPC_SCOPE_MISMATCH", "OPENCODE_IPC_STALE_EPOCH",
    "OPENCODE_IPC_UNAVAILABLE", "OPENCODE_IPC_BUSY", "OPENCODE_IPC_TIMEOUT",
    "OPENCODE_IPC_NOT_FOUND", "OPENCODE_IPC_CONFLICT", "OPENCODE_IPC_LIMIT",
    "OPENCODE_DB_IMAGE_INVALID", "OPENCODE_MIGRATION_MISMATCH", "OPENCODE_WORKER_PROTOCOL",
]);

async function executeCall(runtime, boot, { header, body }) {
    const { params, payload: _payload, ...anchor } = header;
    const reply = { ...anchor, type: "reply", ok: true };
    let kind = "none";
    let bytes = Buffer.alloc(0);
    switch (header.op) {
        case "health":
            reply.data = { healthy: true, runtimeBuild: boot.runtimeBuild, openCodeVersion: "1.3.14", bunVersion: Bun.version };
            break;
        case "initStore":
            if (params.toMigrationsHash !== runtime.migrationsHash) throw new Error("OPENCODE_MIGRATION_MISMATCH");
            kind = "sqlite_image";
            bytes = runtime.initStore(params.dbBinding);
            reply.data = { toMigrationsHash: runtime.migrationsHash };
            break;
        case "verifyStore":
            reply.data = runtime.verifyStore(body, params.dbBinding, params.migrationsHash);
            break;
        case "createSession": {
            const result = runtime.createSession(body, {
                binding: params.dbBinding, requestId: header.requestId, localSessionId: params.localSessionId,
            });
            const { localSessionId, upstreamSessionId, outcome } = result.receipt;
            reply.data = { localSessionId, upstreamSessionId, outcome };
            if (outcome === "created") {
                kind = "sqlite_image";
                bytes = result.image;
            }
            break;
        }
        case "readSession": {
            const messages = runtime.readSession(body, params.dbBinding, params.upstreamSessionId, params.limit);
            kind = "message_page";
            bytes = Buffer.from(JSON.stringify(messages));
            if (bytes.length > maxPage) throw new Error("OPENCODE_IPC_LIMIT");
            reply.data = { upstreamSessionId: params.upstreamSessionId };
            break;
        }
        case "getCreateStatus":
            reply.data = {
                targetRequestId: params.targetRequestId,
                ...runtime.getCreateStatus(body, {
                    binding: params.dbBinding, targetRequestId: params.targetRequestId, localSessionId: params.localSessionId,
                }),
            };
            break;
        case "persistTurnStart": {
            const result = runtime.persistTurnStart(body, params, header.requestHash);
            reply.data = { outcome: result.outcome, receipt: result.receipt, modelDispatch: result.modelDispatch };
            if (result.outcome === "written") {
                kind = "sqlite_image";
                bytes = result.image;
            }
            break;
        }
        case "persistTurnResult": {
            const split = header.payload.imageBytes;
            const image = body.subarray(0, split);
            const suffix = body.subarray(split);
            requireThat(digest(image) === header.payload.imageSha256
                && digest(suffix) === header.payload.resultSha256
                && suffix.length === params.resultBytes);
            const result = await runtime.persistTurnResult(image, params, suffix, header.requestHash);
            reply.data = { outcome: result.outcome, receipt: result.receipt };
            if (result.outcome === "written") {
                kind = "sqlite_image";
                bytes = result.image;
            }
            break;
        }
        case "inspectTurn":
            reply.data = runtime.inspectTurn(body, params);
            break;
    }
    return { reply, kind, bytes };
}

async function main() {
    const { boot, runtime } = loadWorker();
    for (let seq = 2n; seq <= maxSequence; seq++) {
        const frame = readFrame();
        if (frame === null) return;
        checkCall(frame.header, boot, seq);
        let response;
        try {
            response = await executeCall(runtime, boot, frame);
        } catch (error) {
            const code = error instanceof Error && errorCodes.has(error.message)
                ? error.message : "OPENCODE_IPC_UNAVAILABLE";
            const { params: _params, payload: _payload, ...anchor } = frame.header;
            send({ ...anchor, type: "reply", ok: false, error: { code } });
            continue;
        }
        send(response.reply, response.kind, response.bytes);
    }
}

main().catch(() => {
    // 不把原始请求、项目标识、库或上游错误写入诊断流。
    process.exitCode = 2;
});
