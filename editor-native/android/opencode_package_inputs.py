"""独立验收 OpenCode 预置开发组件的实际输入和安装身份。"""

import hashlib
import importlib.util
import json
from pathlib import Path
import re
import stat

from jsonschema import Draft202012Validator


_CONTRACTS = Path(__file__).resolve().parents[2] / "native/contracts/opencode"
_MATERIALS = _CONTRACTS / "android-opencode-service-materials.1"
_INSTALL_SCHEMA = _CONTRACTS / "android-opencode-service-install.1/service-install.schema.json"
_WORKER_SCHEMA = _CONTRACTS / "android-opencode-pie-store.1/worker.schema.json"
_INSTALL_SCHEMA_SHA = "sha256:6f9e7c39f6117f8b82159828375fb41cedac73a449fb516486a69a8561a20a6d"
_WORKER_SCHEMA_SHA = "sha256:a2b8bf60ed2aaa825c9571d8d2150b488ba8664c35f3c584fba926c3d380e4c8"
_TURN_SCHEMA = _CONTRACTS / "android-opencode-model-turn.1/android-turn.schema.json"
_STORE_POLICY = _CONTRACTS / "android-opencode-store-binder.1/store-policy.json"
_TURN_AIDL = Path(__file__).resolve().parent / "src/main/aidl/com/aimeta/gamegen/opencode/turn/v1"
_TURN_INPUTS = {
    "turnSchemaHash": (_TURN_SCHEMA, "sha256:6ae723d2a69d8bb585e5c3737c765e36b9b813712d2c5fd6e857065658272e0e"),
    "workerSchemaHash": (_WORKER_SCHEMA, _WORKER_SCHEMA_SHA),
    "storePolicyHash": (_STORE_POLICY, "sha256:df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0"),
}
_TURN_AIDL_SHA = "sha256:eee5864ad56dea2f316c5681acd7587793eb5a70fdcea75bee98ba2e6a74787f"
_HASH = re.compile(r"sha256:[0-9a-f]{64}")
_CLOSURE_ROLES = (
    "bunPie", "bootstrap", "workerBundle", "bundleReceipt", "offlinePackagesReceipt",
    "nativeLoadClosure", "migrationManifest", "licenseManifest",
)
_ACQUISITION = {
    "minSdk": 28,
    "opencodeArchiveHash": "sha256:86de01c1deff6eeab4c784e1d37da35de3aca414b2626744a8895b644949717c",
    "sourceBunLockHash": "sha256:ad40828f98eb7aec9b7103aa93d84a199e006f2f47f8678ad23d04b9045dc547",
    "bunArchiveHash": "sha256:587471d26c8cc685debc5655cd5bf6d95d052a3b4a4956bdc922f8c6f1779396",
    "workerSchemaHash": _WORKER_SCHEMA_SHA,
}
_INPUT_LIMIT = 32 * 1024 * 1024
_JSON_LIMIT = 1024 * 1024
_DRIZZLE_PATH = _CONTRACTS.parents[1] / "third_party/opencode/android/worker/drizzle_policy.py"


def _hash(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def turn_installation(installation_sha):
    """只绑定已验收的基础安装行原字节，不把扩展写回基础安装或构建闭包。"""
    if not _HASH.fullmatch(installation_sha):
        raise ValueError("turn-dev 缺少基础安装行原字节摘要")
    # FPS 约定使用声明次序和两个单字节 NUL，禁止目录排序、转码或补末尾分隔符。
    names = ("IOpenCodeTurnSession.aidl", "IOpenCodeModelBroker.aidl", "OpenCodeModelReply.aidl")
    aidl = _hash(b"\0".join((_TURN_AIDL / name).read_bytes() for name in names))
    if aidl != _TURN_AIDL_SHA:
        raise ValueError("turn-dev AIDL 原字节与冻结身份不符")
    row = {
        "schema": "gg-android-opencode-turn-install/1",
        "installedBindingHash": installation_sha,
        "turnAidlSha256": aidl,
        # 研发构建不依赖产品交接目录。固定 worker-store 和 host 两份合同的原字节身份。
        "supplementSchemaHash": "sha256:111fdf3a4665c230e4e2566c05d86f122f893ffd3ab7398a3d8b992cb74959ec",
        "scopeSchemaHash": "sha256:884b7cd32f2cbb7f0ac576638b171809304d6f8350abf6e4505c87e5c3f35715",
        "turnAction": "com.aimeta.gamegen.opencode.action.BIND_TURN_V1",
        "turnDescriptor": "com.aimeta.gamegen.opencode.turn.v1.IOpenCodeTurnSession",
        "brokerDescriptor": "com.aimeta.gamegen.opencode.turn.v1.IOpenCodeModelBroker",
    }
    for field, (path, expected) in _TURN_INPUTS.items():
        actual = _hash(path.read_bytes())
        if actual != expected:
            raise ValueError(f"turn-dev 安装合同原字节与冻结身份不符：{field}")
        row[field] = actual
    return json.dumps(row, sort_keys=True, separators=(",", ":")).encode("utf-8")


def _canonical_hash(value):
    raw = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False).encode()
    return _hash(raw)


# Android 模型代的实际 OpenCode 源码。锁定的是该代使用的十五个上游及补丁后模块；
# 不能把声明中的上游仓库版本、旧 dev-2 工件或未接入的源码副本当作本代的运行证明。
_SOURCE_SET = "sha256:d3c860d076eedff5f90e3276f3be4fe6434920dd4fb3f38ef63764023dbd1654"


def _check_embedded_source(receipt, bundle):
    base = _DRIZZLE_PATH.parent.parent
    acquisition = base / "acquisition.json"
    if (receipt.get("bundle") != bundle
            or receipt.get("graph", {}).get("sha256") != _canonical_hash(receipt.get("drizzleGraph"))
            or receipt.get("builder", {}).get("sha256") != _hash((base / "worker/build_bundle.py").read_bytes())
            or receipt.get("upstreamArchive", {}).get("sha256") != _ACQUISITION["opencodeArchiveHash"]
            or receipt.get("sourceBunLock", {}).get("sha256") != _ACQUISITION["sourceBunLockHash"]
            or receipt.get("sourceAcquisition", {}).get("sha256") != _hash(acquisition.read_bytes())
            or receipt.get("upstreamLicense", {}).get("sha256") != _hash((base / "LICENSE").read_bytes())):
        raise ValueError("OpenCode 源码、许可证、锁文件或打包产物与构建回执不符")
    policy = json.loads(acquisition.read_bytes())
    patches = receipt.get("patches")
    if not isinstance(patches, list) or len(patches) != len(policy["patches"]):
        raise ValueError("OpenCode 补丁数量不符")
    for applied, frozen in zip(patches, policy["patches"]):
        if (applied.get("logicalName") != frozen["path"] or applied.get("files") != frozen["files"]
                or applied.get("sha256") != "sha256:" + frozen["sha256"]
                or _hash((base / frozen["path"]).read_bytes()) != applied["sha256"]):
            raise ValueError("OpenCode 补丁来源与清单不一致")

    # 先核对全部逻辑名称和摘要，再把名称解释为工作区路径。
    graph = {}
    for row in receipt["drizzleGraph"]["inputs"]:
        name = row["logicalName"]
        if name.startswith("packages/"):
            if name in graph:
                raise ValueError("OpenCode 源文件重名")
            graph[name] = row
    if _canonical_hash({name: row["sha256"] for name, row in graph.items()}) != _SOURCE_SET:
        raise ValueError("OpenCode 模型代源码图不匹配")
    root = base / "embedded"
    if _is_link(root.lstat()):
        raise ValueError("OpenCode 源目录不能为链接")
    for name, row in graph.items():
        path = root
        for part in name.split("/"):
            path /= part
            if _is_link(path.lstat()):
                raise ValueError("OpenCode 源码不能经过链接")
        if not path.is_file() or path.stat().st_size != row["bytes"] or _hash(path.read_bytes()) != row["sha256"]:
            raise ValueError(f"OpenCode 编译输入已变动：{name}")


def _read_json(path, parse, expected_sha=None, limit=_JSON_LIMIT):
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    if not raw or len(raw) > limit or (expected_sha is not None and _hash(raw) != expected_sha):
        raise ValueError("OpenCode 机器输入为空、超限或与原字节摘要不符")
    return parse(raw)


def _drizzle_policy():
    # 最终打包器执行仓库内同一精确图校验，但不读取构建临时目录或 APK 自报策略。
    spec = importlib.util.spec_from_file_location("gg_opencode_drizzle_policy", _DRIZZLE_PATH)
    if spec is None or spec.loader is None:
        raise ValueError("无法加载 dev-2 校验模块")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def _validate(schema, value, definition=None):
    if definition is not None:
        schema = {"$defs": schema["$defs"], "$ref": "#/$defs/" + definition}
    problem = next(Draft202012Validator(schema).iter_errors(value), None)
    if problem is not None:
        raise ValueError(f"OpenCode 机器输入格式不符，字段 {'/'.join(map(str, problem.absolute_path))}")


def _is_link(info):
    # Windows junction 与 POSIX 链接均须在遍历前拒绝。
    return stat.S_ISLNK(info.st_mode) or bool(
        getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    )


def _inventory(root, names):
    directories = {p.as_posix() for name in names for p in Path(name).parents}
    pending = [root]
    found = {}
    while pending:
        directory = pending.pop()
        info = directory.lstat()
        if not stat.S_ISDIR(info.st_mode) or _is_link(info):
            raise ValueError("OpenCode 输入树包含不受支持的目录类型")
        for entry in directory.iterdir():
            name = entry.relative_to(root).as_posix()
            info = entry.lstat()
            if _is_link(info):
                raise ValueError(f"OpenCode 输入包含链接：{name}")
            if stat.S_ISDIR(info.st_mode) and name in directories:
                pending.append(entry)
            elif stat.S_ISREG(info.st_mode) and name in names:
                found[name] = entry
            else:
                raise ValueError(f"OpenCode 含未登记文件或路径别名：{name}")
    if set(found) != names:
        raise ValueError("OpenCode 输入树未覆盖固定文件集合")
    return found


def collect_component(root, installation_sha, asset_policy, parse, file_digest):
    """保留原有两项返回值，旧调用方只读取基础安装集合。"""
    paths, files, _ = collect_component_with_profile(root, installation_sha, asset_policy, parse, file_digest)
    return paths, files


def collect_component_with_profile(root, installation_sha, asset_policy, parse, file_digest):
    """档位直接来自已验的组件回执。调用者复制后还须重新比对实际字节。"""
    if not root.is_absolute() or not _HASH.fullmatch(installation_sha):
        raise ValueError("须提供绝对 OpenCode 开发组件路径和独立的安装行 SHA-256")
    install_schema = _read_json(_INSTALL_SCHEMA, parse, _INSTALL_SCHEMA_SHA)
    worker_schema = _read_json(_WORKER_SCHEMA, parse, _WORKER_SCHEMA_SHA)
    roles = {entry["role"]: entry["logicalName"] for entry in asset_policy["files"]}
    roles["bunPie"] = asset_policy["requiredNative"]["logicalName"]
    paths = _inventory(root, set(roles.values()))
    files = {}
    for name, source in paths.items():
        limit = asset_policy["requiredNative"]["bytes"] if name == roles["bunPie"] else _INPUT_LIMIT
        size = source.stat().st_size
        if not 0 < size <= limit:
            raise ValueError(f"OpenCode 文件长度越界：{name}")
        with source.open("rb") as stream:
            actual = file_digest(stream)
        if size != actual["bytes"]:
            raise ValueError(f"OpenCode 文件校验期间发生改变：{name}")
        files[name] = actual
    bootstrap_name = "assets/opencode/bootstrap.cjs"
    native_load_name = "assets/opencode/native-load.json"
    deferred = []
    for pinned in [asset_policy["requiredNative"], *asset_policy["pinnedFiles"]]:
        if files[pinned["logicalName"]] != {"bytes": pinned["bytes"], "sha256": pinned["sha256"]}:
            if pinned["logicalName"] not in (bootstrap_name, native_load_name):
                raise ValueError(f"OpenCode 固定资产与原字节不一致：{pinned['logicalName']}")
            deferred.append(pinned["logicalName"])
    bundle_receipt = _read_json(paths[roles["bundleReceipt"]], parse, files[roles["bundleReceipt"]]["sha256"], 32 * 1024 * 1024)
    packages_receipt = _read_json(paths[roles["offlinePackagesReceipt"]], parse, files[roles["offlinePackagesReceipt"]]["sha256"], 32 * 1024 * 1024)
    selected_policy = bundle_receipt.get("drizzleProfile")
    turn_dev = selected_policy == "turn-dev"
    if deferred and not turn_dev:
        raise ValueError("非 turn-dev 组件改变了 bootstrap 或 native-load 原字节")
    if turn_dev:
        if bundle_receipt.get("workerClosureAccepted") is not False:
            raise ValueError("turn-dev 回执没有明确保持闭包未接收")
        if bundle_receipt.get("bootstrap") != {
            "logicalName": bootstrap_name, "bytes": files[bootstrap_name]["bytes"], "sha256": files[bootstrap_name]["sha256"],
        }:
            raise ValueError("turn-dev 回执与实际 bootstrap 不一致")
        expected_bundle = {"logicalName": roles["workerBundle"], **files[roles["workerBundle"]]}
        _check_embedded_source(bundle_receipt, expected_bundle)
    elif selected_policy is not None or "drizzleGraph" in bundle_receipt:
        drizzle = _drizzle_policy()
        policy_raw, policy = drizzle.load_policy()
        with paths[roles["workerBundle"]].open("rb") as stream:
            worker_bundle = stream.read(32 * 1024 * 1024 + 1)
        drizzle.verify_receipts(policy, policy_raw, bundle_receipt, packages_receipt, worker_bundle)
        expected_bundle = {key: policy["output"][key] for key in ("logicalName", "bytes", "sha256")}
    elif "drizzleProfile" in packages_receipt:
        raise ValueError("OpenCode 两份回执的策略代次不一致")
    if files[roles["installation"]]["sha256"] != installation_sha:
        raise ValueError("OpenCode 基础安装行与独立原字节摘要不一致")
    installation = _read_json(paths[roles["installation"]], parse, installation_sha)
    _validate(install_schema, installation, "Installation")
    installed = installation["installed"]
    if installation["channel"] != "development" or installed["deployment"] != "preinstalled":
        raise ValueError("当前打包入口只接受 OpenCode 预置开发档")

    closure = _read_json(paths[roles["buildClosure"]], parse, files[roles["buildClosure"]]["sha256"])
    _validate(worker_schema, closure, "BuildClosure")
    if any(closure[key] != expected for key, expected in _ACQUISITION.items()):
        raise ValueError("OpenCode 构建闭包与固定来源不一致")
    if selected_policy is not None and closure["workerBundle"] != expected_bundle:
        raise ValueError("OpenCode BuildClosure 未绑定所选 worker 实际 CJS")
    for role in _CLOSURE_ROLES:
        name = roles[role]
        if closure[role] != {"logicalName": name, **files[name]}:
            raise ValueError(f"OpenCode 构建闭包文件身份不一致：{role}")
    schemas = {record["name"]: record["sha256"] for record in asset_policy["validationInputs"]}
    for role, schema_name in (("licenseManifest", "licenses.schema.json"), ("nativeLoadClosure", "native-load.schema.json")):
        schema = _read_json(_MATERIALS / schema_name, parse, schemas[schema_name])
        document = _read_json(paths[roles[role]], parse, files[roles[role]]["sha256"])
        if role == "nativeLoadClosure" and turn_dev:
            if (document.get("format") != "gg-android-opencode-development-native-load/1"
                    or document.get("bunPie") != closure["bunPie"]
                    or document.get("launch", {}).get("bootstrap") != bundle_receipt.get("bootstrap")):
                raise ValueError("turn-dev native-load 与实际闭包不一致")
        else:
            _validate(schema, document)
        if role == "licenseManifest":
            for entry in document["entries"]:
                row = entry["file"]
                if files.get(row["logicalName"]) != {"bytes": row["bytes"], "sha256": row["sha256"]}:
                    raise ValueError("OpenCode 许可索引与真实原件不一致")
        elif document["bunPie"] != closure["bunPie"]:
            raise ValueError("OpenCode 原生装载材料与原始 PIE 不一致")
    migrations = _read_json(paths[roles["migrationManifest"]], parse, files[roles["migrationManifest"]]["sha256"])
    _validate(worker_schema, migrations, "MigrationManifest")
    technical = {
        "policyHash": files[roles["policy"]]["sha256"],
        "closureHash": _canonical_hash(closure),
        "migrationsHash": _canonical_hash(migrations),
    }
    without_build = {key: value for key, value in closure.items() if key != "runtimeBuild"}
    build = "gg-oc-ap-1-" + _canonical_hash({
        "closure": without_build, "policyHash": technical["policyHash"],
    }).removeprefix("sha256:")
    generation = _canonical_hash({
        "channel": installation["channel"], "deployment": installed["deployment"],
        "packageName": installed["packageName"], "serviceClass": installed["serviceClass"],
        "componentId": installed["binding"]["componentId"], "signerSha256": installed["signerSha256"],
        "technical": technical,
    }).removeprefix("sha256:")
    binding = installed["binding"]
    if (installation["technical"] != technical or binding["generation"] != generation
            or closure["runtimeBuild"] != build or binding["runtimeBuild"] != build
            or binding["openApiSha256"] != closure["openApiHash"]
            or installed["runtimeArtifactSha256"] != files[roles["bunPie"]]["sha256"]):
        raise ValueError("OpenCode 安装原字节、构建代次或技术摘要不一致")
    return paths, files, {
        "opencodeDrizzleProfile": selected_policy,
        "opencodeWorkerClosureAccepted": bundle_receipt.get("workerClosureAccepted"),
    }
