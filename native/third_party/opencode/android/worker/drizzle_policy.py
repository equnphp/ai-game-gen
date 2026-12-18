"""Android OpenCode dev-2 精确依赖图准入；默认严格档不调用本模块。"""

import hashlib
import json
from pathlib import Path


POLICY_LOGICAL = "contracts/opencode/android-opencode-drizzle-graph.2/graph-policy.json"
POLICY_PATH = Path(__file__).resolve().parents[4] / POLICY_LOGICAL
POLICY_BYTES = 45398
POLICY_SHA256 = "e093e8ca37f49304a4345990c2d4de33dcbc86e59ea1727188520fd6fe92adca"
PROFILE_ID = "gg-android-opencode-drizzle-relations-dev-2"


class PolicyError(ValueError):
    pass


def need(condition, message):
    if not condition:
        raise PolicyError(message)


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")


def digest(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def identity(logical_name, raw):
    return {"logicalName": logical_name, "bytes": len(raw), "sha256": digest(raw)}


def load_policy():
    # 只信任仓库内固定机器文件，不接受 APK、worker 或环境变量提供的替代策略。
    if POLICY_PATH.is_symlink() or not POLICY_PATH.is_file():
        raise PolicyError("缺少 dev-2 固定机器策略")
    raw = POLICY_PATH.read_bytes()
    need(len(raw) == POLICY_BYTES and digest(raw) == "sha256:" + POLICY_SHA256, "dev-2 机器策略原字节不符")
    policy = json.loads(raw)
    need(policy.get("format") == "gg-android-opencode-drizzle-graph-policy/1"
         and policy.get("profileId") == PROFILE_ID and policy.get("channel") == "development"
         and policy.get("abi") == "arm64-v8a" and policy.get("capability") == "offline-session-v1",
         "dev-2 策略身份不符")
    return raw, policy


def verify_graph(policy, graph, bundle):
    # 完整图、实际 CJS 及关系子图均按原字节/规范字节逐项比对，不做目录级放行。
    graph_raw = canonical(graph)
    observed = {**identity("private/graph.json", graph_raw), "format": graph.get("format"),
                "inputCount": len(graph.get("inputs", [])), "importCount": len(graph.get("imports", [])),
                "outputBuiltins": graph.get("outputBuiltins")}
    need(observed == policy["graph"], "dev-2 完整依赖图与机器策略不符")
    output = {**identity("assets/opencode/runtime.cjs", bundle), "exports": ["runtime"], "externalImports": []}
    need(output == policy["output"], "dev-2 实际 CJS 与机器策略不符")

    expected = policy["drizzleRelations"]
    names = {row["logicalName"] for row in expected["inputs"]}
    rows = [row for row in graph["inputs"] if row["logicalName"] in names]
    incoming = [edge for edge in graph["imports"] if edge["target"] in names and edge["from"] not in names]
    internal = [edge for edge in graph["imports"] if edge["target"] in names and edge["from"] in names]
    outgoing = [edge for edge in graph["imports"] if edge["from"] in names and edge["target"] not in names]
    importers = [edge for edge in graph["imports"] if edge["target"] == "node_modules/drizzle-orm/_relations.js"]
    observed_relations = {"inputs": rows, "inputCount": len(rows),
                          "bytesInOutput": sum(row["bytesInOutput"] for row in rows),
                          "relationsImporters": importers, "incomingEdges": incoming,
                          "internalEdges": internal, "outgoingEdges": outgoing}
    for key, value in observed_relations.items():
        need(value == expected[key], f"dev-2 关系依赖子图不符: {key}")


def verify_receipts(policy, policy_raw, bundle_receipt, packages_receipt, bundle,
                    graph_raw=None, bundle_receipt_raw=None, packages_receipt_raw=None):
    # 构建回执只承载证据；策略、图和实际 CJS 仍由当前入口独立重算。
    pin = identity(POLICY_LOGICAL, policy_raw)
    for label, receipt in (("bundle", bundle_receipt), ("packages", packages_receipt)):
        need(receipt.get("drizzleProfile") == PROFILE_ID, f"{label} 未选用 dev-2")
        need(receipt.get("drizzlePolicy") == pin, f"{label} 的 dev-2 策略身份不符")
        need(receipt.get("graph") == {key: policy["graph"][key] for key in ("logicalName", "bytes", "sha256")}, f"{label} 的规范图身份不符")
        need(receipt.get("bundle") == {key: policy["output"][key] for key in ("logicalName", "bytes", "sha256")},
             f"{label} 的 CJS 身份不符")
    graph = bundle_receipt.get("drizzleGraph")
    need(isinstance(graph, dict), "bundle 回执缺少可独立复核的规范图")
    if graph_raw is not None:
        need(identity("private/graph.json", graph_raw) == {key: policy["graph"][key] for key in ("logicalName", "bytes", "sha256")}, "外部规范图原字节不符")
        need(canonical(json.loads(graph_raw)) == canonical(graph), "回执内规范图与外部图不一致")
    verify_graph(policy, graph, bundle)
    result = {}
    if bundle_receipt_raw is not None:
        result["bundleReceipt"] = identity("assets/opencode/bundle-receipt.json", bundle_receipt_raw)
    if packages_receipt_raw is not None:
        result["packagesReceipt"] = identity("assets/opencode/packages-receipt.json", packages_receipt_raw)
    return result
