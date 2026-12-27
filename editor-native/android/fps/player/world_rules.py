"""独立探索 /2 的本地构建配对。规则原字节不随玩家发布，验签由 Android 构建和签名入口负责。"""
from hashlib import sha256
from pathlib import Path
import json

ROOT = Path(__file__).resolve().parents[3]
RULE = "gg-world-explore-rules/2"
FILES = ("src/viewport/world/sim.rs", "src/viewport/world/terrain.rs",
         "src/viewport/world/footprint.rs", "src/viewport/world/contact.rs",
         "src/navigation/grid.rs")


def digest(raw):
    return "sha256:" + sha256(raw).hexdigest()


def identity(value):
    return digest(json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8"))


def sources(root):
    # 不能用文本方式读取，编译时原始换行也在同一个摘要内。
    rules = sha256(RULE.encode("ascii"))
    facts = []
    for path in FILES:
        data = (root / path).read_bytes()
        if not data:
            raise ValueError("WORLD_SOURCE_EMPTY")
        rules.update(data)
        facts.append({"path": path, "bytes": len(data), "sha256": digest(data)})
    return "sha256:" + rules.hexdigest(), facts


def check_native(root, native):
    rules, facts = sources(root)
    marker = (RULE + "=" + rules).encode("ascii")
    # 只识别编译时嵌入的规则标识，文件名和玩家配方均不能指定代次。
    if native.count(b"gg-world-explore-rules/") != 1 or native.count(marker) != 1:
        raise ValueError("WORLD_RULE_MISMATCH")
    return rules, facts


def receipt(root, native, template):
    rules, facts = check_native(root, native)
    if not template:
        raise ValueError("WORLD_TEMPLATE_EMPTY")
    # sourceRevision 只标识五份源码的精确版本，不把本地脏工作树冒充 Git HEAD。
    fields = {"rulesId": RULE, "rulesDigest": rules, "inputs": facts,
              "sourceRevision": identity(facts), "binarySha256": digest(native),
              "templateSha256": digest(template)}
    return dict(fields, buildId=identity(fields))
