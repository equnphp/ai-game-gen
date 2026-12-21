"""组装 Android OpenCode 的预置开发输入。产物由主打包器独立验收。"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import tempfile
import zipfile

from jsonschema import Draft202012Validator

from drizzle_policy import load_policy, verify_receipts


WORKER = Path(__file__).resolve().parent
CONTRACTS = WORKER.parents[3] / "contracts" / "opencode"
SERVICE_SCHEMA = CONTRACTS / "android-opencode-service-install.1" / "service-install.schema.json"
ASSET_POLICY = CONTRACTS / "android-opencode-service-materials.1" / "asset-policy.json"
WORKER_SCHEMA = CONTRACTS / "android-opencode-pie-store.1" / "worker.schema.json"
STORE_POLICY = CONTRACTS / "android-opencode-store-binder.1" / "store-policy.json"
POLICY_SHA = "sha256:5f8836ac09c7019fd365681bd8fb5c34dd122ffde89c6831242f0ed0161f7a54"
WORKER_SCHEMA_SHA = "sha256:a2b8bf60ed2aaa825c9571d8d2150b488ba8664c35f3c584fba926c3d380e4c8"
SERVICE_SCHEMA_SHA = "sha256:6f9e7c39f6117f8b82159828375fb41cedac73a449fb516486a69a8561a20a6d"
BUN_ZIP_SHA = "sha256:587471d26c8cc685debc5655cd5bf6d95d052a3b4a4956bdc922f8c6f1779396"
BUN_ZIP_BYTES = 48952305
BUN_MEMBER = "bun-linux-aarch64-android/bun"
OPENAPI_SHA = "sha256:05be7298de072704de1b1d1b7140dab4c42c51cc96be5493b97f576de82c677e"
AIDL_SHA = "sha256:7cd706351f37f56ca8813e49a27c0cf028441ff1cdad9265e7723478a7e0afad"
HASH = re.compile(r"sha256:[a-f0-9]{64}")
CHUNK = 1024 * 1024
DOCUMENT_LIMIT = 32 * CHUNK


def canonical(value):
    # 安装身份预像仅使用闭合 ASCII 键、字符串和整数，保持与宿主相同。
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode()


def digest(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def unique_json(raw):
    def no_duplicates(items):
        fields = {}
        for key, value in items:
            if key in fields:
                raise ValueError("JSON 含重复字段")
            fields[key] = value
        return fields

    return json.loads(raw.decode("utf-8"), object_pairs_hook=no_duplicates)


def load_json(path, sha256):
    if path.is_symlink() or not path.is_file():
        raise ValueError("缺少机器输入文件")
    with path.open("rb") as stream:
        raw = stream.read(64 * 1024 + 1)
    if len(raw) > 64 * 1024:
        raise ValueError("机器输入文件过大")
    if digest(raw) != sha256:
        raise ValueError("固定机器输入摘要不一致")
    return unique_json(raw)


def load_document(path, limit=DOCUMENT_LIMIT):
    if path.is_symlink() or not path.is_file():
        raise ValueError("缺少 OpenCode 回执或规范图")
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    if not raw or len(raw) > limit:
        raise ValueError("OpenCode 回执或规范图为空或超限")
    return unique_json(raw), raw


def validate_definition(schema, label, value):
    validator = Draft202012Validator({"$defs": schema["$defs"], "$ref": "#/$defs/" + label})
    validator.validate(value)


def inspect(stream, logical_name, limit, output=None):
    size = 0
    checksum = hashlib.sha256()
    while block := stream.read(CHUNK):
        size += len(block)
        if size > limit:
            raise ValueError(f"文件超限 {logical_name}")
        checksum.update(block)
        if output is not None:
            output.write(block)
    if size == 0:
        raise ValueError(f"文件为空 {logical_name}")
    return {"logicalName": logical_name, "bytes": size, "sha256": "sha256:" + checksum.hexdigest()}


def copy_asset(stage, source, logical_name, expected, limit):
    if source.is_symlink() or not source.is_file():
        raise ValueError(f"无有效的输入实物 {logical_name}")
    dest = stage / logical_name
    dest.parent.mkdir(parents=True, exist_ok=True)
    with source.open("rb") as origin, dest.open("xb") as target:
        identity = inspect(origin, logical_name, limit, target)
    if identity != expected:
        raise ValueError(f"输入实物摘要或长度不匹配 {logical_name}")
    return identity


def stage_bun(stage, bun_zip, expected):
    if bun_zip.is_symlink() or not bun_zip.is_file():
        raise ValueError("缺少锁定的 Bun Android 原归档")
    # 读取归档前后使用同一打开的文件句柄，最终还独立校核成员原始字节。
    with bun_zip.open("rb") as archive:
        identity = inspect(archive, BUN_MEMBER, BUN_ZIP_BYTES)
        if identity["bytes"] != BUN_ZIP_BYTES or identity["sha256"] != BUN_ZIP_SHA:
            raise ValueError("Bun Android 归档身份不匹配")
        archive.seek(0)
        with zipfile.ZipFile(archive) as source:
            members = [item for item in source.infolist() if not item.is_dir()]
            if len(members) != 1 or members[0].filename != BUN_MEMBER:
                raise ValueError("Bun Android 归档成员不匹配")
            item = members[0]
            if item.file_size != expected["bytes"]:
                raise ValueError("Bun Android 成员长度不匹配")
            dest = stage / expected["logicalName"]
            dest.parent.mkdir(parents=True, exist_ok=True)
            with source.open(item) as pie, dest.open("xb") as target:
                identity = inspect(pie, expected["logicalName"], expected["bytes"], target)
    if identity != expected:
        raise ValueError("Bun Android 成员摘要不匹配")
    return identity


def dynamic_inputs(path, paths, expected_build_manifest):
    # 由同一构建作业提供原字节身份。此清单只绑定输入，不代表已安装或签名。
    manifest = load_json(path, expected_build_manifest)
    if (not isinstance(manifest, dict) or set(manifest) != {"format", "files"}
            or manifest["format"] != "gg-android-opencode-stage-worker-inputs/1"
            or not isinstance(manifest["files"], list) or len(manifest["files"]) != len(paths)):
        raise ValueError("worker 输入清单格式不符")
    observed = {}
    for item in manifest["files"]:
        if not isinstance(item, dict) or set(item) != {"logicalName", "bytes", "sha256"}:
            raise ValueError("worker 输入文件身份无效")
        name = item.get("logicalName")
        if (name not in paths
                or name in observed or type(item["bytes"]) is not int
                or not 0 < item["bytes"] <= 32 * CHUNK
                or not isinstance(item["sha256"], str) or not HASH.fullmatch(item["sha256"])):
            raise ValueError("worker 输入文件身份无效")
        observed[name] = item
    if set(observed) != set(paths):
        raise ValueError("worker 输入集合不齐")
    return observed


def write_component(args):
    policy = load_json(ASSET_POLICY, POLICY_SHA)
    service_schema = load_json(SERVICE_SCHEMA, SERVICE_SCHEMA_SHA)
    worker_schema = load_json(WORKER_SCHEMA, WORKER_SCHEMA_SHA)
    acquisition = unique_json((WORKER.parent / "acquisition.json").read_bytes())
    upstream = acquisition["upstream"]
    license_base = WORKER / "materials"
    fixed = {
        "bootstrap": WORKER / "bootstrap.cjs",
        "licenseManifest": license_base / "licenses.json",
        "license.bun": license_base / "licenses/bun/LICENSE.md",
        "license.drizzle-orm": license_base / "licenses/drizzle-orm/LICENSE",
        "license.opencode": WORKER.parent / "LICENSE",
        "license.zod": license_base / "licenses/zod/LICENSE",
        "nativeLoadClosure": license_base / "native-load.json",
        "policy": STORE_POLICY,
    }
    dynamic = {
        "bundleReceipt": args.worker_output / "bundle-receipt.json",
        "offlinePackagesReceipt": args.worker_output / "packages-receipt.json",
        "migrationManifest": args.worker_output / "migrations.json",
        "workerBundle": args.worker_output / "runtime.cjs",
    }
    logical_names = {item["role"]: item["logicalName"] for item in policy["files"]}
    pins = {item["logicalName"]: item for item in policy["pinnedFiles"]}
    dynamic_pins = dynamic_inputs(
        args.worker_manifest,
        [logical_names[role] for role in dynamic],
        args.worker_manifest_sha256,
    )
    # staging 按回执显式选档；turn-dev 仅用于开发候选，绝不提升闭包接受状态。
    bundle_receipt, bundle_receipt_raw = load_document(args.worker_output / "bundle-receipt.json")
    packages_receipt, packages_receipt_raw = load_document(args.worker_output / "packages-receipt.json")
    receipt_pins = None
    if getattr(args, "turn_dev", False):
        if bundle_receipt.get("drizzleProfile") != "turn-dev" or packages_receipt.get("drizzleProfile") not in (None, "turn-dev"):
            raise ValueError("turn-dev 组件必须使用同代 turn-dev 回执")
        bootstrap_raw = (WORKER / "bootstrap.cjs").read_bytes()
        pins["assets/opencode/bootstrap.cjs"] = {
            "logicalName": "assets/opencode/bootstrap.cjs", "bytes": len(bootstrap_raw), "sha256": digest(bootstrap_raw),
        }
    elif bundle_receipt.get("drizzleProfile") is not None or "drizzleGraph" in bundle_receipt:
        from drizzle_policy import PROFILE_ID
        if bundle_receipt.get("drizzleProfile") != PROFILE_ID:
            raise ValueError("未知 OpenCode 依赖图策略，禁止回退或混用")
        graph_policy_raw, graph_policy = load_policy()
        with (args.worker_output / "runtime.cjs").open("rb") as stream:
            worker_bundle = stream.read(32 * CHUNK + 1)
        _, graph_raw = load_document(args.worker_output / "private/graph.json")
        receipt_pins = verify_receipts(graph_policy, graph_policy_raw, bundle_receipt, packages_receipt,
                                       worker_bundle, graph_raw, bundle_receipt_raw, packages_receipt_raw)
        expected_dynamic = {
            logical_names["workerBundle"]: {key: graph_policy["output"][key] for key in ("logicalName", "bytes", "sha256")},
            logical_names["bundleReceipt"]: receipt_pins["bundleReceipt"],
            logical_names["offlinePackagesReceipt"]: receipt_pins["packagesReceipt"],
        }
        for name, expected_item in expected_dynamic.items():
            if dynamic_pins[name] != expected_item:
                raise ValueError(f"worker 输入清单与 dev-2 实物不一致：{name}")
        if bundle_receipt["offlinePackagesReceipt"] != expected_dynamic[logical_names["offlinePackagesReceipt"]]:
            raise ValueError("bundle 回执没有绑定当前依赖收据")
        if bundle_receipt["migrationManifest"] != dynamic_pins[logical_names["migrationManifest"]]:
            raise ValueError("bundle 回执没有绑定当前迁移清单")
    elif "drizzleProfile" in packages_receipt:
        raise ValueError("依赖收据与 bundle 的策略代次不一致")
    expected = pins | dynamic_pins
    if not HASH.fullmatch(args.dev_signer_sha256):
        raise ValueError("须提供预先登记的开发签名证书 DER 摘要")
    if args.output.exists() or args.output.is_symlink():
        raise FileExistsError(args.output)
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as workspace:
        stage = Path(workspace) / "component"
        asset = {}
        for role, source in (fixed | dynamic).items():
            name = logical_names[role]
            asset[role] = copy_asset(stage, source, name, expected[name], 32 * CHUNK)
        asset["bunPie"] = stage_bun(stage, args.bun_zip, policy["requiredNative"])
        if getattr(args, "turn_dev", False):
            # 先校验固定原件，再将本次开发组件的真实启动脚本写入加载清单。
            # 后续 runtimeBuild、安装代次与 APK 复验均使用同一份清单，禁止暂存后补改。
            if bundle_receipt.get("workerClosureAccepted") is not False or bundle_receipt.get("bootstrap") != asset["bootstrap"]:
                raise ValueError("turn-dev 构建回执与本次启动脚本不一致")
            name = logical_names["nativeLoadClosure"]
            native_load = unique_json((stage / name).read_bytes())
            if native_load.get("bunPie") != asset["bunPie"]:
                raise ValueError("turn-dev 加载清单与已校验的 Bun 不一致")
            native_load["launch"]["bootstrap"] = asset["bootstrap"]
            raw = canonical(native_load)
            (stage / name).write_bytes(raw)
            asset["nativeLoadClosure"] = {"logicalName": name, "bytes": len(raw), "sha256": digest(raw)}
        manifest = unique_json((stage / logical_names["migrationManifest"]).read_bytes())
        validate_definition(worker_schema, "MigrationManifest", manifest)
        entries = manifest["entries"]
        if (any(row["ordinal"] != i for i, row in enumerate(entries))
                or [row["name"] for row in entries] != sorted({row["name"] for row in entries})
                or [int(row["timestampMs"]) for row in entries] != sorted({int(row["timestampMs"]) for row in entries})):
            raise ValueError("迁移条目有重复或次序不一致")
        closure = {
            "format": "gg-android-opencode-pie-closure/1",
            "abi": "arm64-v8a",
            "minSdk": 28,
            "upstreamCommit": upstream["commit"],
            "opencodeArchiveHash": "sha256:" + upstream["archiveSha256"],
            "sourceBunLockHash": "sha256:" + upstream["lock"]["sha256"],
            "bunVersion": "1.4.5",
            "bunArchiveHash": BUN_ZIP_SHA,
            "workerSchemaHash": WORKER_SCHEMA_SHA,
            "openApiHash": OPENAPI_SHA,
        }
        for role in ("bunPie", "bootstrap", "workerBundle", "bundleReceipt", "offlinePackagesReceipt",
                     "nativeLoadClosure", "migrationManifest", "licenseManifest"):
            closure[role] = asset[role]
        policy_hash = asset["policy"]["sha256"]
        build_hash = digest(canonical({"closure": closure, "policyHash": policy_hash})).split(":")[1]
        closure["runtimeBuild"] = "gg-oc-ap-1-" + build_hash
        validate_definition(worker_schema, "BuildClosure", closure)
        technical = {
            "policyHash": policy_hash,
            "closureHash": digest(canonical(closure)),
            "migrationsHash": digest(canonical(manifest)),
        }
        channel = "development"
        component = "opencode"
        installed = {
            "deployment": "preinstalled",
            "packageName": "com.aimeta.gamegen",
            "serviceClass": "com.aimeta.gamegen.opencode.OfflineSessionService",
            "signerSha256": args.dev_signer_sha256,
        }
        generation = digest(canonical({
            "channel": channel, **installed, "componentId": component, "technical": technical,
        })).split(":")[1]
        installed.update({
            "schema": "gg-android-opencode-installed-binding/1",
            "runtimeArtifactSha256": asset["bunPie"]["sha256"],
            "binding": {
                "componentId": component, "generation": generation, "runtimeBuild": closure["runtimeBuild"],
                "aidlSha256": AIDL_SHA, "openApiSha256": OPENAPI_SHA,
            },
        })
        installation = {
            "format": "gg-android-opencode-service-install/1",
            "channel": channel,
            "runtimeFilename": Path(asset["bunPie"]["logicalName"]).name,
            "installed": installed,
            "technical": technical,
        }
        validate_definition(service_schema, "Installation", installation)
        (stage / logical_names["buildClosure"]).write_bytes(canonical(closure))
        raw = canonical(installation)
        (stage / logical_names["installation"]).write_bytes(raw)
        stage.rename(args.output)
        print(digest(raw))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--worker-output", type=Path, required=True)
    parser.add_argument("--worker-manifest", type=Path, required=True)
    parser.add_argument("--worker-manifest-sha256", required=True)
    parser.add_argument("--bun-zip", type=Path, required=True)
    parser.add_argument("--dev-signer-sha256", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--turn-dev", action="store_true", help="仅暂存 turn-dev 开发候选，不接受闭包")
    write_component(parser.parse_args())


if __name__ == "__main__":
    main()
