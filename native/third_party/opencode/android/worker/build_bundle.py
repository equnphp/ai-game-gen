#!/usr/bin/env python3
"""从冻结的源与双归档重建 Android OpenCode 离线 worker 开发候选。"""

import argparse
import base64
from datetime import datetime, timezone
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile

from drizzle_policy import PolicyError, identity as policy_identity, load_policy, verify_graph, verify_receipts


WORKER = Path(__file__).resolve().parent
VERSION = "1.3.11"
COMMIT = "cc50b778eb1dfb909b667af0d08d26ba88e8e529"
BUILTINS = {"bun:sqlite": "bun:sqlite", "node:crypto": "crypto", "crypto": "crypto"}
GRAPH = dict(target="bun", format="cjs", packages="bundle", allowUnresolved=[],
             env="disable", splitting=False, metafile=True)
SOURCE_PREFIXES = ("packages/opencode/src/", "packages/opencode/migration/", "packages/util/src/")
WORKER_ENTRY = "packages/opencode/src/session/offline-image.ts"
OPENCODE_LEAVES = frozenset("packages/opencode/src/" + name for name in (
    "id/id.ts", "permission/rules.ts", "project/project.sql.ts", "session/created-core.ts",
    "session/gamegen-offline.sql.ts", "session/gamegen-turn.sql.ts", "session/gamegen-turn.ts",
    "session/message-page-core.ts", "session/message-write-core.ts", "session/offline-image.ts",
    "session/offline-store.ts", "session/session.sql.ts", "snapshot/file-diff.ts", "storage/schema.sql.ts",
)) | {"packages/util/src/slug.ts"}
ASSETS = "assets/opencode/"
MAX_MEMBER = 32 * 1024 * 1024
POLICY = WORKER.parents[3] / "contracts/opencode/android-opencode-service-materials.1/asset-policy.json"
POLICY_HASH = "sha256:5f8836ac09c7019fd365681bd8fb5c34dd122ffde89c6831242f0ed0161f7a54"


class BuildError(Exception):
    pass


def need(condition, detail):
    if not condition:
        raise BuildError(detail)


def sha(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode("utf-8")


def unique_object(pairs):
    out = {}
    for key, value in pairs:
        need(key not in out, f"JSON 键重复: {key}")
        out[key] = value
    return out


def parse(raw):
    return json.loads(raw, object_pairs_hook=unique_object)


def write(path, raw):
    with path.open("xb") as file:
        file.write(raw)


def identity(name, raw):
    return {"logicalName": name, "bytes": len(raw), "sha256": sha(raw)}


def registered_hash(value):
    need(isinstance(value, str) and re.fullmatch(r"(?:sha256:)?[a-f0-9]{64}", value),
         "登记的 SHA-256 格式无效")
    return "sha256:" + value.removeprefix("sha256:")


def read_checked(path, expected, size=None):
    raw = path.read_bytes()
    need((size is None or len(raw) == size) and sha(raw) == registered_hash(expected),
         f"原字节摘要或长度不符: {path.name}")
    return raw


def logical(name):
    parts = name.split("/")
    need(all(part and part not in (".", "..") and not part.endswith((" ", "."))
             and not re.search(r'[\\:<>"|?*\x00-\x1f]', part)
             and not re.fullmatch(r"(?i:con|prn|aux|nul|com[0-9¹²³]|lpt[0-9¹²³])",
                                  part.split(".")[0]) for part in parts), f"不安全的归档路径: {name}")
    return name


def project_archive(raw, prefix, dest, keep):
    # 仅投影指定的常规文件，始终以归档原字节写出，不跟随 tar 中的链接。
    files, paths, declared = {}, {}, set()
    total = 0
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:gz") as archive:
        for count, member in enumerate(archive, 1):
            need(count <= 20_000, "归档成员过多")
            if member.name == prefix:
                need(member.isdir() and prefix not in declared, "归档根不合法")
                declared.add(prefix)
                continue
            need(member.name.startswith(prefix + "/"), f"归档根不符: {member.name}")
            name = logical(member.name[len(prefix) + 1:])
            if not keep(name):
                continue
            need(name not in declared and (member.isdir() or member.isfile()),
                 f"归档有重复成员、链接或特殊文件: {name}")
            declared.add(name)
            parts = name.split("/")
            for i in range(1, len(parts) + 1):
                node = "/".join(parts[:i])
                directory = i < len(parts) or member.isdir()
                spec = (node, directory)
                need(paths.setdefault(node.casefold(), spec) == spec, f"归档路径冲突: {node}")
            if member.isdir():
                continue
            total += member.size
            need(0 <= member.size <= MAX_MEMBER and total <= 128 * 1024 * 1024, "归档解包超过预算")
            stream = archive.extractfile(member)
            need(stream is not None, f"归档成员不可读: {name}")
            with stream:
                data = stream.read()
            need(len(data) == member.size, f"归档成员不完整: {name}")
            path = dest / name
            path.parent.mkdir(parents=True, exist_ok=True)
            write(path, data)
            files[name] = identity(name, data)
    return files


def subprocess_result(argv, work, env):
    return subprocess.run(argv, cwd=work, env=env, capture_output=True, timeout=120, check=False)


def run(argv, work, env):
    result = subprocess_result(argv, work, env)
    need(result.returncode == 0,
         f"{Path(argv[0]).name} 退出 {result.returncode}: {result.stderr.decode('utf-8', 'replace')[-3000:]}")
    return result.stdout


def environment(work):
    # 隔离 Bun 的安装、配置、临时目录及 Git 的全局配置。
    env = {key: os.environ[key] for key in ("SYSTEMROOT", "WINDIR") if key in os.environ}
    for sub in ("home", "cache", "tmp"):
        (work / sub).mkdir()
    home, cache, tmp = (str(work / sub) for sub in ("home", "cache", "tmp"))
    env.update(HOME=home, USERPROFILE=home, APPDATA=home, LOCALAPPDATA=home, XDG_CONFIG_HOME=home,
               XDG_CACHE_HOME=cache, BUN_INSTALL_CACHE_DIR=cache, BUN_CONFIG_NO_INSTALL="1",
               BUN_CONFIG_NO_TELEMETRY="1", DO_NOT_TRACK="1", CI="1", TEMP=tmp, TMP=tmp, TMPDIR=tmp,
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0")
    return env


def apply_patches(acquisition, work, git, env):
    need(acquisition["patchApplication"] == {"gitConfig": {"core.autocrlf": "false"}}, "未知补丁策略")
    rows = acquisition["patches"]
    need([row["path"].split("-")[0] for row in rows] == ["patches/0001", "patches/0002", "patches/0003", "patches/0004"],
         "补丁清单顺序不符")
    run([git, "init", "--quiet", "--template="], work, env)
    receipts = []
    for row in rows:
        name = logical(row["path"])
        patch_raw = read_checked(WORKER.parent / name, row["sha256"])
        patch = work / Path(name).name
        write(patch, patch_raw)
        argv = [git, "-c", "core.autocrlf=false", "apply"]
        stats = run([*argv, "--numstat", "-z", str(patch)], work, env)
        touched = [line.split(b"\t", 2)[2].decode("utf-8") for line in stats.rstrip(b"\0").split(b"\0")]
        intended = [logical(item["path"]) for item in row["files"]]
        need(len(touched) == len(set(intended)) and set(touched) == set(intended)
             and all(p.startswith(SOURCE_PREFIXES) for p in intended), f"补丁成员与登记不符: {name}")
        for item in row["files"]:
            file = work / item["path"]
            if item["originalSha256"] is None:
                need(not file.exists(), f"补丁新文件已存在: {item['path']}")
            else:
                read_checked(file, item["originalSha256"])
        run([*argv, "--whitespace=nowarn", str(patch)], work, env)
        for item in row["files"]:
            read_checked(work / item["path"], item["patchedSha256"])
        receipts.append({**identity(name, patch_raw), "files": row["files"]})
    return receipts


def archive_inputs(manifest, lock_raw, work, directory):
    need(manifest["graphEvidence"] == {"tool": "Bun.build", **GRAPH}, "Bun 构建选项与冻结清单不符")
    need(manifest["materialization"] == {
        "mode": "verified_registry_archive_projection", "bunInstall": False, "packageJsonRewrite": False,
        "networkDuringBuild": False, "lockAuthority": "archive-inputs.json",
        "buildBunVersion": VERSION, "androidBunVersion": "1.4.5",
    }, "双归档装配策略不符")
    rows = manifest["archives"]
    expected = ["drizzle-orm", "zod"]
    if manifest.get("turnProvider") is True:
        expected = ["drizzle-orm", "@ai-sdk/gateway", "@ai-sdk/provider", "@ai-sdk/provider-utils",
                   "@opentelemetry/api", "@standard-schema/spec", "@vercel/oidc", "ai", "eventsource-parser", "json-schema", "zod"]
    need([row["package"] for row in rows] == expected, "归档包集合或顺序不符")
    lock = lock_raw.decode("utf-8")
    packages, npm = {}, {}
    for row in rows:
        name, version = row["package"], row["version"]
        tar_name = f"{name.split('/')[-1]}-{version}.tgz"
        mount = f"node_modules/{name}"
        need(row["mount"] == mount and row["name"] == tar_name, f"包目标路径不符: {name}")
        raw = read_checked(directory / logical(tar_name), row["sha256"], row["archiveBytes"])
        sri = "sha512-" + base64.b64encode(hashlib.sha512(raw).digest()).decode("ascii")
        # Bun 的根锁是 JSONC。精确识别固定版本的顶层包解析行，不解析或安装 peer。
        pattern = rf'^\s+"{re.escape(name)}":\s*\["{re.escape(name + "@" + version)}",[^\n]*"{re.escape(sri)}"\],?\s*$'
        need(sri == row["integrity"] and len(re.findall(pattern, lock, re.M)) == 1,
             f"归档 SRI 与上游锁不符: {name}")
        files = project_archive(raw, "package", work / mount, lambda _: True)
        package_raw = (work / mount / "package.json").read_bytes()
        package = parse(package_raw)
        need((package["name"], package["version"]) == (name, version), f"包内身份不符: {name}")
        npm.update({f"{mount}/{key}": value for key, value in files.items()})
        notices = [files[p] for p in sorted(files)
                   if "/" not in p and re.fullmatch(r"(?:license|licence|notice|copying)(?:\..+)?", p, re.I)]
        packages[name] = {"archive": identity(tar_name, raw), "integrity": sri, "version": version,
                          "packageJson": files["package.json"], "licenseDeclared": package.get("license"),
                          "archiveNotices": notices, "members": [files[p] for p in sorted(files)]}
    return packages, npm


def migrations(work):
    paths = sorted((work / "packages/opencode/migration").glob("*/migration.sql"))
    need(1 <= len(paths) <= 1024, "迁移数量超限或为空")
    rows, entries = [], []
    prior = 0
    for ordinal, path in enumerate(paths):
        name = path.parent.name
        need(re.fullmatch(r"[0-9]{14}_[A-Za-z0-9_-]{1,96}", name), f"非法迁移名: {name}")
        timestamp = int(datetime.strptime(name[:14], "%Y%m%d%H%M%S").replace(tzinfo=timezone.utc).timestamp()) * 1000
        raw = path.read_bytes()
        need(prior < timestamp and 1 <= len(raw) <= 8388608, f"迁移排序或大小无效: {name}")
        prior = timestamp
        digest = sha(raw)
        rows.append({"name": name, "timestamp": timestamp, "sql": raw.decode("utf-8"), "sha256": digest})
        entries.append({"ordinal": ordinal, "name": name, "timestampMs": str(timestamp),
                        "sqlBytes": len(raw), "sqlSha256": digest})
    return rows, canonical({"format": "gg-android-opencode-pie-migrations/1", "entries": entries})


def license_evidence(upstream_license, packages):
    # 归档缺少 Drizzle 文本时，使用架构已锁定的开发材料，不将其提升为发行许可。
    policy = parse(read_checked(POLICY, POLICY_HASH))
    pins = {item["logicalName"]: item for item in policy["pinnedFiles"]}
    manifest_pin = pins[ASSETS + "licenses.json"]
    manifest_raw = read_checked(WORKER / "materials/licenses.json", manifest_pin["sha256"], manifest_pin["bytes"])
    rows = {row["component"]: row for row in parse(manifest_raw)["entries"]}
    for name, version, license_id, path in (
        ("opencode", "1.3.14", "MIT", WORKER.parent / "LICENSE"),
        ("drizzle-orm", packages["drizzle-orm"]["version"], "Apache-2.0", WORKER / "materials/licenses/drizzle-orm/LICENSE"),
        ("zod", packages["zod"]["version"], "MIT", WORKER / "materials/licenses/zod/LICENSE"),
    ):
        row = rows[name]
        item = row["file"]
        need(row["version"] == version and row["license"] == license_id
             and pins[item["logicalName"]] == item, f"开发许可材料登记不符: {name}")
        raw = read_checked(path, item["sha256"], item["bytes"])
        if name == "opencode":
            need(raw == upstream_license, "OpenCode 许可与上游源归档不符")
        else:
            package = packages[name]
            need(package["licenseDeclared"] == license_id, f"包内许可声明不符: {name}")
            if name == "zod":
                need(any(notice["sha256"] == item["sha256"] for notice in package["archiveNotices"]),
                     "Zod 许可与原归档不符")
            package["developmentLicenseMaterial"] = item
    return manifest_pin


def build_glue():
    # 保留 Bun 正常解析器的原始边记录，构建后再核对其实际选择的原件。
    return """const result = await Bun.build({
  ...OPTIONS, entrypoints:["./entry.ts"], outdir:"./bundle", naming:"runtime.cjs",
})
if (!result.success) throw Error(result.logs.map(String).join("\\n"))
if (result.outputs.length !== 1) throw Error("expected exactly one output")
const raw = typeof result.metafile === "string" ? result.metafile : JSON.stringify(result.metafile)
if (!raw) throw Error("expected Bun metafile")
await Bun.write("./metafile.json", raw)
""".replace("OPTIONS", canonical(GRAPH).decode())


def verify_graph(work, meta, bundle, npm, entry_imports, allow_cjs=False):
    def local(path):
        path = Path(path)
        if path.is_absolute():
            path = path.resolve().relative_to(work)
        return logical(path.as_posix().removeprefix("./"))

    output = meta["outputs"]
    need(len(output) == 1, "Bun 产生额外输出")
    name, product = next(iter(output.items()))
    need(name == "./runtime.cjs" and product["bytes"] == len(bundle) and not product["imports"]
         and product["entryPoint"] == "entry.ts" and product["exports"] == ["runtime"], "输出图形状不符")
    actual = {local(name): row for name, row in meta["inputs"].items()}
    need(len(actual) == len(meta["inputs"]) and {"entry.ts", WORKER_ENTRY} <= actual.keys(), "图入口缺失或重复")

    def input_identity(path, count=None):
        need(path == "entry.ts" or path in OPENCODE_LEAVES or path in npm,
             f"图输入来自未登记来源: {path}")
        need(PurePosixPath(path).suffix in (".ts", ".js", ".mjs", ".cjs"), f"图包含非脚本输入: {path}")
        data = (work / path).read_bytes()
        row = identity(path, data)
        need(count is None or count == len(data), f"Bun 图输入长度不符: {path}")
        if path in npm:
            need(row["sha256"] == npm[path]["sha256"], f"图输入与原归档不同: {path}")
        return row

    def relative_input(importer, path, candidates):
        base = local((work / importer).parent / path)
        if base in candidates:
            return base
        matches = [name for ext in (".ts", ".js", ".mjs", ".cjs")
                   for name in (base + ext, base + "/index" + ext) if name in candidates]
        need(len(matches) == 1, f"相对导入没有唯一已核输入: {importer} -> {path}")
        return matches[0]

    # Bun 首次解析时提供绝对路径，后续同一包的部分边只重复原裸 specifier。
    package_targets = {}
    for row in actual.values():
        for edge in row["imports"]:
            spec = edge.get("original")
            if not edge.get("external") and spec in entry_imports and Path(edge["path"]).is_absolute():
                target = local(edge["path"])
                if spec == "zod/v4" and target == "node_modules/zod/v4/index.js" and "node_modules/zod/v4/classic/index.js" in actual:
                    target = "node_modules/zod/v4/classic/index.js"
                need(target.startswith(f"node_modules/{spec.split('/')[0]}/") and target in actual,
                     f"包入口落到未登记目录: {spec} -> {target}")
                need(package_targets.setdefault(spec, target) == target, f"包入口解析不唯一: {spec}")

    imports = []
    for path, row in sorted(actual.items()):
        for edge in row["imports"]:
            href = edge["path"]
            original = edge.get("original", href)
            if allow_cjs and edge["kind"] == "require-call" and path in npm:
                target = relative_input(path, href, actual.keys() | npm.keys()) if href.startswith(("./", "../")) else local(href)
                need(target in npm and target.startswith("node_modules/"), f"CJS 依赖未纳入本次归档: {target}")
                input_identity(target)
                imports.append({"from": path, "specifier": original, "target": target, "kind": "bundled"})
                continue
            need(edge["kind"] == "import-statement", f"图含非静态导入: {path}")
            if edge.get("external"):
                if href in BUILTINS:
                    kind, target = "builtin", BUILTINS[href]
                    need(original in BUILTINS and BUILTINS[original] == target, "内置模块来源不符")
                else:
                    # Bun 1.3.11 将部分 tree-shaken 相对边标为 external；输出不得残留该边。
                    need(href.startswith(("./", "../")), f"图含未解析或外置包: {href}")
                    target = relative_input(path, href, actual.keys() | npm.keys())
                    input_identity(target)
                    kind = "tree-shaken-relative"
            else:
                kind = "bundled"
                if href.startswith(("./", "../")):
                    target = relative_input(path, href, actual.keys() | npm.keys())
                elif href in package_targets:
                    target = package_targets[href]
                else:
                    need(Path(href).is_absolute(), f"图含未解析的包入口: {href}")
                    target = local(href)
                if target not in actual:
                    need(target in npm and original.startswith(("./", "../")), f"图边未指向本次输入: {target}")
                    input_identity(target)
                    kind = "tree-shaken-relative"
                need(original.startswith(("./", "../")) or original in entry_imports,
                     f"未登记的包入口: {original}")
            imports.append({"from": path, "specifier": original, "target": target, "kind": kind})
    emitted = {local(name): val["bytesInOutput"] for name, val in product["inputs"].items()}
    need(emitted.keys() <= actual.keys() and all(isinstance(n, int) and n >= 0 for n in emitted.values()),
         "输出贡献图含未登记的输入")
    source = bundle.decode("utf-8")
    wrapper = "// @bun @bun-cjs\n(function(exports, require, module, __filename, __dirname) {"
    need(source.startswith(wrapper), "Bun CommonJS 工厂输出形状不符")
    calls = set()
    def checked_require(match):
        calls.add(match[1])
        return ""
    remainder = re.sub(r'\brequire\("(bun:sqlite|crypto)"\)', checked_require, source[len(wrapper):])
    need(not re.search(r"\b(?:require|__require)\b|\bimport\s*\(|\b(?:dlopen|eval|fetch|WebSocket)\s*\(|"
                       r"(?<![.\w$])(?:process|Bun)\s*(?:\.|\[)", remainder),
         "输出含未登记的动态加载、原生加载、网络或进程接口")
    need(calls == {e["target"] for e in imports if e["kind"] == "builtin"}, "输出内置模块调用与图不符")
    return {"format": "gg-android-opencode-worker-graph/1", "inputs": [
        {**input_identity(path, row["bytes"]), "bytesInOutput": emitted.get(path, 0)}
        for path, row in sorted(actual.items())
    ], "imports": sorted(imports, key=canonical), "outputBuiltins": sorted(calls)}


def enforce_adapter_policy(graph, evidence, bundle):
    adapter = re.compile(r"^(?:mssql|mysql|postgres|pg(?:-|$)|node-postgres|neon|libsql|"
                         r"better-sqlite|sql-js|sqlite-proxy|op-sqlite|expo-sqlite|d1(?:-|$)|turso|"
                         r"singlestore|gel(?:-|$)|aws-data-api|planetscale|tidb|cockroach|pglite|"
                         r"vercel-postgres|sqlite-cloud|durable-sqlite)")
    prefix = "node_modules/drizzle-orm/"
    def blocked(path):
        return path.startswith(prefix) and bool(adapter.match(path[len(prefix):].split("/")[0]))
    rows = [row for row in graph["inputs"] if blocked(row["logicalName"])]
    edges = [edge for edge in graph["imports"] if blocked(edge["target"]) and not blocked(edge["from"])]
    if rows or edges:
        detail = {"format": "gg-android-opencode-worker-rejection/1", "code": "FORBIDDEN_DATABASE_ADAPTER",
                  "bundle": identity("runtime.cjs", bundle), "inputCount": len(rows),
                  "bytesInOutput": sum(row["bytesInOutput"] for row in rows), "inputs": rows, "incomingEdges": edges}
        write(evidence / "rejected.json", canonical(detail))
        raise BuildError(f"实际图包含非 Bun SQLite 模块 ({len(rows)} 个，输出 {detail['bytesInOutput']} 字节)，见 private/rejected.json")


def verify_dev2_inputs(policy, *, acquisition_raw, source, lock, manifest, manifest_raw,
                       patches, packages, bun_raw, entry, glue, bootstrap, migrations_raw):
    # 在 Bun 启动前核对完整来源；任一输入不符都不得回退到其它策略。
    expected = policy["inputs"]
    need(expected["upstreamCommit"] == COMMIT, "dev-2 上游提交不符")
    actual = {
        "sourceAcquisition": identity("acquisition.json", acquisition_raw),
        "sourceBunLock": identity("bun.lock", lock),
        "upstreamArchive": identity(expected["upstreamArchive"]["logicalName"], source),
        "archiveInputs": identity("archive-inputs.json", manifest_raw),
        "bun": {**identity("build-tool/bun", bun_raw), "version": VERSION},
        "entry": identity("private/entry.ts", entry),
        "buildScript": identity("private/build.ts", glue),
        "bootstrap": identity("assets/opencode/bootstrap.cjs", bootstrap),
    }
    for key, value in actual.items():
        need(value == expected[key], f"dev-2 构建输入不符: {key}")
    need(expected["bun"]["version"] == VERSION
         and manifest["materialization"]["androidBunVersion"] == expected["androidBun"]
         and GRAPH == expected["options"] and sha(migrations_raw) == expected["migrationsHash"],
         "dev-2 工具、选项或迁移身份不符")
    patch_rows = [{key: value for key, value in row.items() if key != "files"} for row in patches]
    need(patch_rows == expected["patches"], "dev-2 补丁序列不符")
    npm_rows = [{"package": name, "version": package["version"], "sha256": package["archive"]["sha256"]}
                for name, package in packages.items()]
    need(npm_rows == expected["npm"], "dev-2 双归档身份不符")


def build_in_slot(args, output, work):
    env = environment(work)
    bun = str(args.bun.resolve(strict=True))
    bun_raw = read_checked(Path(bun), args.bun_sha256)
    need(run([bun, "--version"], work, env).strip() == VERSION.encode(), f"需要真实 Bun {VERSION}")
    acquisition_raw = (WORKER.parent / "acquisition.json").read_bytes()
    acquisition = parse(acquisition_raw)
    upstream = acquisition["upstream"]
    need(acquisition["schema"] == "gg-opencode-android-source-acquisition/1"
         and (upstream["commit"], upstream["version"], upstream["lock"]["path"], upstream["license"]["path"])
         == (COMMIT, "1.3.14", "bun.lock", "LICENSE"), "OpenCode 源登记不符")
    arch_name = "archive-inputs.json"
    arch_ref = acquisition["workerArchiveInputs"]
    if args.drizzle_profile != "turn-dev":
        need(arch_ref["path"] == "worker/archive-inputs.json", "双归档登记路径不符")
    manifest_raw = read_checked(WORKER / arch_name, arch_ref["sha256"] if args.drizzle_profile != "turn-dev" else sha((WORKER / arch_name).read_bytes()))
    manifest = parse(manifest_raw)
    need(manifest["format"] == "gg-android-opencode-worker-archive-inputs/1" and manifest["workspaceSource"] == {
        "upstreamVersion": upstream["version"], "upstreamCommit": COMMIT,
        "upstreamLockSha256": registered_hash(upstream["lock"]["sha256"]),
    }, "双归档上游锁绑定不符")
    boot_ref = acquisition["workerBootstrap"]
    need(boot_ref["path"] == "worker/bootstrap.cjs", "bootstrap 登记路径不符")
    bootstrap = read_checked(WORKER / "bootstrap.cjs", boot_ref["sha256"], boot_ref["bytes"])
    need(b'if (id === "bun:sqlite" || id === "crypto") return require(id);' in bootstrap,
         "bootstrap 允许表与构建器不符")
    source = read_checked(args.source, upstream["archiveSha256"])
    project_archive(source, f"opencode-{COMMIT}", work,
                    lambda name: name in ("bun.lock", "LICENSE") or name.startswith(SOURCE_PREFIXES))
    lock = read_checked(work / "bun.lock", upstream["lock"]["sha256"])
    license_raw = read_checked(work / "LICENSE", upstream["license"]["sha256"])
    git = str(Path(args.git).resolve(strict=True))
    git_raw = Path(git).read_bytes()
    patches = apply_patches(acquisition, work, git, env)
    packages, npm = archive_inputs(manifest, lock, work, args.archives)
    licenses = license_evidence(license_raw, packages)
    migration_rows, migrations_raw = migrations(work)
    entry = ('import { imageRuntime } from "./' + WORKER_ENTRY.removesuffix(".ts")
             + '"\n'
             + 'export const runtime = imageRuntime(' + canonical(migration_rows).decode() + ')\n').encode()
    write(work / "entry.ts", entry)
    imports = {item for row in manifest["archives"] for item in row["entryImports"]}
    glue = build_glue().encode("utf-8")
    write(work / "build.ts", glue)
    write(work / "bunfig.toml", b'[install]\nauto = "disable"\n')
    selected_policy = None
    if args.drizzle_profile == "dev-2":
        # 只有受控入口显式选档后才读取固定策略，默认 strict 不改变旧行为。
        selected_policy = load_policy()
        verify_dev2_inputs(selected_policy[1], acquisition_raw=acquisition_raw, source=source, lock=lock,
                           manifest=manifest, manifest_raw=manifest_raw, patches=patches, packages=packages,
                           bun_raw=bun_raw, entry=entry, glue=glue, bootstrap=bootstrap, migrations_raw=migrations_raw)
    result = subprocess_result([bun, "run", "--no-install", "--no-env-file", "--config=bunfig.toml", "build.ts"],
                               work, env)
    evidence = output / "private"
    write(evidence / "build.stdout", result.stdout)
    write(evidence / "build.stderr", result.stderr)
    need(result.returncode == 0, f"Bun 构建退出 {result.returncode}，见 private/build.stderr")
    bundle = (work / "bundle/runtime.cjs").read_bytes()
    raw_meta = (work / "metafile.json").read_bytes()
    for name, raw in (("metafile.json", raw_meta), ("entry.ts", entry), ("build.ts", glue)):
        write(evidence / name, raw)
    graph = verify_graph(work, parse(raw_meta), bundle, npm, imports, args.drizzle_profile == "turn-dev")
    graph_raw = canonical(graph)
    write(evidence / "graph.json", graph_raw)
    write(evidence / "migration-evidence.json", migrations_raw)
    observed = {p.relative_to(work).as_posix() for p in (work / "node_modules").rglob("*") if p.is_file()}
    need(observed == npm.keys(), "实际物化文件集合与双归档不符")
    for name, row in npm.items():
        read_checked(work / name, row["sha256"], row["bytes"])
    read_checked(Path(bun), args.bun_sha256, len(bun_raw))
    bundle_item = identity(ASSETS + "runtime.cjs", bundle)
    info = {"channel": "development", "bun": {**identity("build-tool/bun", bun_raw), "version": VERSION},
            "options": GRAPH, "exitCode": result.returncode, "bundle": bundle_item,
            "rawMetafile": identity("private/metafile.json", raw_meta), "graph": identity("private/graph.json", graph_raw)}
    if selected_policy is not None or args.drizzle_profile == "turn-dev":
        info["drizzleProfile"] = selected_policy[1]["profileId"] if selected_policy is not None else "turn-dev"
        if selected_policy is not None:
            info["drizzlePolicy"] = policy_identity("contracts/opencode/android-opencode-drizzle-graph.2/graph-policy.json", selected_policy[0])
    pkg_rows = []
    for name, package_evidence in packages.items():
        mount = f"node_modules/{name}/"
        pkg_rows.append({"package": name, **package_evidence, "graphInputs": [
            row for row in graph["inputs"] if row["logicalName"].startswith(mount)
        ]})
    packages_receipt = canonical({"format": "gg-android-opencode-worker-dependencies-receipt/1", **info,
                                  "archiveInputs": identity("archive-inputs.json", manifest_raw),
                                  "sourceBunLock": identity("bun.lock", lock), "archives": pkg_rows,
                                  "developmentLicenseManifest": licenses})
    bundle_document = {"format": "gg-android-opencode-worker-bundle-receipt/1", **info,
                       "builder": identity("build_bundle.py", Path(__file__).read_bytes()),
                       "sourceAcquisition": identity("acquisition.json", acquisition_raw),
                       "upstreamArchive": identity(f"opencode-{COMMIT}.tar.gz", source),
                       "sourceBunLock": identity("bun.lock", lock),
                       "upstreamLicense": identity("LICENSE", license_raw),
                       "git": {**identity("build-tool/git", git_raw),
                               "version": run([git, "--version"], work, env).decode().strip()},
                       "python": {**identity("build-tool/python", Path(sys.executable).read_bytes()),
                                  "version": sys.version.split()[0]},
                       "patches": patches, "entry": identity("private/entry.ts", entry),
                       "buildScript": identity("private/build.ts", glue),
                       "offlinePackagesReceipt": identity(ASSETS + "packages-receipt.json", packages_receipt),
                       "bootstrap": identity(ASSETS + "bootstrap.cjs", bootstrap),
                       "migrationManifest": identity(ASSETS + "migrations.json", migrations_raw),
                       "migrationsHash": sha(migrations_raw)}
    if args.drizzle_profile == "turn-dev":
        bundle_document["workerClosureAccepted"] = False
    if selected_policy is not None or args.drizzle_profile == "turn-dev":
        # 最终打包器从组件回执重读完整图，不依赖构建临时目录或通过标记。
        bundle_document["drizzleGraph"] = graph
    bundle_receipt = canonical(bundle_document)
    try:
        if selected_policy is None and args.drizzle_profile != "turn-dev":
            enforce_adapter_policy(graph, evidence, bundle)
        elif selected_policy is not None:
            policy_raw, policy = selected_policy
            verify_receipts(policy, policy_raw, parse(bundle_receipt), parse(packages_receipt), bundle,
                            graph_raw, bundle_receipt, packages_receipt)
    except (BuildError, PolicyError):
        # 失败证据保留实际构建和归档的原始身份，显式标为拒绝，不进入 staging 文件集合。
        code = "DRIZZLE_PROFILE_MISMATCH" if selected_policy is not None else "FORBIDDEN_DATABASE_ADAPTER"
        for name, raw in (("bundle", bundle_receipt), ("packages", packages_receipt)):
            record = {"status": "rejected", "code": code, "evidence": parse(raw)}
            write(evidence / f"{name}-rejected.receipt.json", canonical(record))
        raise
    manifest_hash = write_stage_inputs(output, bundle, bundle_receipt, packages_receipt, migrations_raw)
    result = {"workerManifestSha256": manifest_hash, "migrationsHash": sha(migrations_raw),
              "channel": "development", "workerClosureAccepted": False}
    if args.drizzle_profile != "strict":
        result["drizzleProfile"] = args.drizzle_profile
    print(canonical(result).decode())


def write_stage_inputs(output, bundle, bundle_receipt, packages_receipt, migrations_raw):
    objects = {"runtime.cjs": bundle, "bundle-receipt.json": bundle_receipt,
               "packages-receipt.json": packages_receipt, "migrations.json": migrations_raw}
    for name, raw in objects.items():
        need(0 < len(raw) <= MAX_MEMBER, f"staging 输入超限: {name}")
    for name, raw in objects.items():
        write(output / name, raw)
    # 清单最后发布。后续 staging 以其独立摘要校验四个输入，不从此处派生安装身份。
    files = [identity(ASSETS + name, objects[name]) for name in sorted(objects)]
    worker_manifest = canonical({"format": "gg-android-opencode-stage-worker-inputs/1", "files": files})
    temporary = output / "worker-inputs.pending"
    write(temporary, worker_manifest)
    temporary.rename(output / "worker-inputs.json")
    return sha(worker_manifest)


def build(args):
    output = args.output.resolve()
    output.mkdir()
    (output / "private").mkdir()
    with tempfile.TemporaryDirectory(prefix="gg-opencode-worker-", dir=args.scratch_root) as scratch:
        work = Path(scratch).resolve()
        # 默认解析器可逐级检索父目录。工作槽所有祖先都须无可继承的项目/解析器配置。
        for parent in work.parents:
            for basename in ("node_modules", "package.json", "tsconfig.json", "jsconfig.json", "bunfig.toml"):
                path = parent / basename
                need(not path.exists() and not path.is_symlink(), f"构建槽继承外部解析输入: {path}")
        build_in_slot(args, output, work)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True, help="固定 OpenCode 源 tar.gz")
    parser.add_argument("--archives", type=Path, required=True, help="两份 npm 原归档所在目录")
    parser.add_argument("--bun", type=Path, required=True, help="本机 Bun 1.3.11 原生程序")
    parser.add_argument("--bun-sha256", required=True, help="从可信工具登记取原字节 SHA-256")
    parser.add_argument("--git", default=shutil.which("git"), help="本机 Git 程序")
    parser.add_argument("--scratch-root", type=Path, help="无祖先依赖或解析配置的私有临时目录，默认系统临时目录")
    parser.add_argument("--output", type=Path, required=True, help="必须不存在的私有候选目录")
    parser.add_argument("--drizzle-profile", choices=("strict", "dev-2", "turn-dev"), default="strict",
                        help="严格拒绝或显式选用已冻结的 dev-2 精确图；失败不回退")
    args = parser.parse_args()
    try:
        need(args.git is not None, "缺少 Git")
        build(args)
    except (BuildError, OSError, ValueError, KeyError, TypeError, IndexError, tarfile.TarError,
            subprocess.SubprocessError) as error:
        print(f"OpenCode worker 构建失败: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
