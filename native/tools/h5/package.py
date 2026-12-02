"""组装固定 Graph1/2a 的本机 H5 开发包。"""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import sys
import tempfile


PROFILE = "gg-wasm32-scalar-js-eh-2a"
PROFILE_HASH = "sha256:4278b4dffdeeef7f3065478b080386563d0da5392fa09d55f9f9da1f40a14f16"
RUNTIME_BUILD = "gg-game-abi1.1-4278b4dffdeeef7f"
PAIR_HASH = "sha256:cc429578f1c568bdfcf32b90d8a6e588a70be922780488cbceab3ec04b603471"
INVENTORY_HASH = "sha256:7ca6153a9c2ab812ba42f63e40963bfea6ea53336e6082855c552ac4f76f3d0c"
RULESET = "sha256:3fa6272466d4624013a8f24cb57f9ebd815a5ecddd379bd8a624e1c6282f81f5"
ROUTE_REGISTRATION = "sha256:bada6b6234e71e44da2fc83db78ba76fd8c4d3b5997d5bd97610014db6d01a0d"
CATALOG = "sha256:1ddae6e7ee72d35c22dacfcffbd4313e2be1fc529a74b2f32e9ccc672f8cdf59"
PUBLIC_E = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec"
REGISTRIES = {
    "sha256:3e3149a321ea5ffcc145a9a090f4bdce55bb7f3e299ecf3cf7b942905a0541b4",
    PUBLIC_E,
}
WINDOWS_ROLES = {"CORE": "ggcore.dll", "ARTIFACT": "ggartifact.dll", "SQLITE": "gg_sqlite3.dll"}
MIB = 1024 * 1024
BUDGET = 256 * MIB
FILE_MANIFEST = "file-manifest.json"
HASH = re.compile(r"sha256:[0-9a-f]{64}")
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}")
MIME = {
    ".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
    ".wasm": "application/wasm", ".json": "application/json",
    ".bin": "application/octet-stream", ".txt": "text/plain; charset=utf-8",
}
DEVICE_NAMES = {"con", "prn", "aux", "nul"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def encode(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode("utf-8")


def strict_json(raw):
    def fields(pairs):
        result = {}
        for name, value in pairs:
            require(name not in result, f"Duplicate JSON key: {name}")
            result[name] = value
        return result

    def invalid_constant(value):
        raise ValueError(f"Invalid JSON constant: {value}")

    return json.loads(raw.decode("utf-8"), object_pairs_hook=fields, parse_constant=invalid_constant)


def read_file(path, limit):
    initial = path.lstat()
    require(stat.S_ISREG(initial.st_mode)
            and not getattr(initial, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
            and initial.st_size <= limit, f"Invalid input file: {path}")
    # 定长读取并比较实际句柄，防止校验的原件与写入包的字节不是同一份。
    def identity(info):
        return info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns

    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    with os.fdopen(os.open(path, flags), "rb") as stream:
        require(identity(initial) == identity(os.fstat(stream.fileno())), f"Input replaced: {path}")
        raw = stream.read(limit + 1)
        require(identity(initial) == identity(os.fstat(stream.fileno())) and len(raw) == initial.st_size,
                f"Input changed during assembly: {path}")
    return raw


def directory(path):
    path = path.absolute()
    require(".." not in path.parts, f"Parent traversal in directory: {path}")
    ancestors = (*reversed(path.parents), path)
    # Windows 启动器已从宿主校验作业槽的父目录。受限 worker 只检查它有权访问的槽内路径。
    slot = os.environ.get("GG_H5_PRIVATE_WORKER_SLOT")
    if slot is not None:
        scope = Path(slot)
        require(os.name == "nt" and scope.is_absolute() and ".." not in scope.parts
                and scope in ancestors, f"Directory is outside the private H5 worker slot: {path}")
        ancestors = ancestors[ancestors.index(scope):]
    for parent in ancestors:
        metadata = parent.lstat()
        require(stat.S_ISDIR(metadata.st_mode)
                and not getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT,
                f"Redirected or non-directory input: {parent}")
    return path


def check_path(path):
    require(0 < len(path) <= 512, f"Invalid H5 path: {path}")
    for segment in path.split("/"):
        base = segment.partition(".")[0].lower()
        require(0 < len(segment) <= 255 and re.fullmatch(r"[A-Za-z0-9_.-]+", segment)
                and not segment.startswith(".") and not segment.endswith(".")
                and base not in DEVICE_NAMES and not re.fullmatch(r"(?:com|lpt)[0-9]", base),
                f"Invalid H5 path: {path}")


def descriptor(path, raw):
    return {"path": path, "bytes": len(raw), "sha256": digest(raw)}


def logical_descriptor(name, raw):
    return {"logicalName": name, "bytes": len(raw), "sha256": digest(raw)}


def read_under(root, relative, limit):
    # 固定的本机 libc++ 文件名只用于私有安装目录。
    if relative != "libc++.dll":
        check_path(relative)
    path = root / relative
    return read_file(directory(path.parent) / path.name, limit)


def read_explicit(path, limit):
    return read_file(directory(path.parent) / path.name, limit)


def component_record(name, raw):
    return {"relativeFile": name, "bytes": str(len(raw)), "sha256": digest(raw)}


def read_record(root, record, limit):
    name = record["relativeFile"]
    raw = read_under(root, name, limit)
    require(record == component_record(name, raw), f"Installation record mismatch: {name}")
    return raw


def windows_x64(raw):
    header = int.from_bytes(raw[60:64], "little")
    return (len(raw) >= 64 and raw.startswith(b"MZ") and header >= 64
            and raw[header:header + 6] == b"PE\0\0\x64\x86" and raw[header + 24:header + 26] == b"\x0b\x02")


def read_installed_component(root):
    # 复用既有私有组件安装清单。文件记录和实际字节在同一读取路径内核对。
    selected = strict_json(read_under(root, "active-component.json", MIB))
    relative = selected["relativeRoot"]
    require(selected["schema"] == "gg-native-component-selection-1"
            and re.fullmatch(r"components/[0-9a-f]{64}-[0-9a-f]{16}", relative)
            and selected["installation"]["relativeFile"] == "component-installation.json",
            "Invalid active private component")
    component = directory(root / relative)
    installation = read_record(component, selected["installation"], MIB)
    declared = strict_json(installation)
    require(declared["schema"] == "gg-local-component-installation-1"
            and len(declared["files"]) <= 64, "Invalid private component installation inventory")
    parts, records, total = {}, {}, 0
    for record in declared["files"]:
        name = record["relativeFile"]
        require(name.lower() not in parts, f"Duplicate component file: {name}")
        data = read_record(component, record, min(32 * MIB, 64 * MIB - total))
        total += len(data)
        parts[name.lower()] = data
        records[name] = record
    return parts, records, installation


def development_binding(component_root, registry_preimage, compile_proof, files, sources, ref, compiler):
    parts, records, installation = read_installed_component(directory(component_root))
    metadata = strict_json(parts["compiler-component.json"])
    bundle = strict_json(parts["native-runtime-bundle.json"])
    inputs_name = "compiler-build-inputs.json"
    inputs = strict_json(parts[inputs_name])
    receipt_name = "compiler-build-verified.json"
    receipt = strict_json(parts[receipt_name])
    require(inputs["schema"] == "gg-compiler-build-inputs-1" and inputs["configuration"]["platform"] == "windows-x64"
            and inputs["catalogHash"] == CATALOG, "Unsupported compiler inputs for this component")
    inputs_hash = digest(encode(inputs))
    require(compiler == "gg-compiler-1-" + inputs_hash[7:]
            and receipt["schema"] == "gg-compiler-build-verified-1" and receipt["kind"] == "build_consistency"
            and receipt["compilerBuildInputsHash"] == inputs_hash and receipt["compilerBuild"] == compiler
            and metadata["metadataVersion"] == "gg-compiler-component-1"
            and metadata["platform"] == "windows-x64" and metadata["artifactAbi"] == "1.0"
            and metadata["artifactJsonProtocols"] == ["1.0"] and metadata["compilerBuild"] == compiler
            and metadata["compilerBuildInputsHash"] == inputs_hash and metadata["compilerBuildInputs"] == records[inputs_name]
            and metadata["nativeBundle"] == records["native-runtime-bundle.json"]
            and bundle["manifestVersion"] == "gg-native-runtime-bundle-2" and bundle["platform"] == "windows-x64"
            and metadata["nativeBuildId"] == bundle["buildId"], "Compiler identity or installation mismatch")
    expected = [records[name] for name in WINDOWS_ROLES.values()]
    require(len(receipt["files"]) == len(expected) and all(item in receipt["files"] for item in expected)
            and len(bundle["libraries"]) == len(expected), "Incomplete native build proof")
    for role, name in WINDOWS_ROLES.items():
        library = {**records[name], "id": role, "dependencies": [] if role == "SQLITE" else ["SQLITE"]}
        require(library in bundle["libraries"] and windows_x64(parts[name]), f"Native library mismatch: {name}")
    artifact_name = WINDOWS_ROLES["ARTIFACT"]
    require(metadata["artifactLibrary"] == records[artifact_name] and compiler.encode() in parts[artifact_name],
            "Artifact module is from a different compiler")
    runtime, = metadata["runtimeProfiles"]
    require((runtime["runtimeProfileId"], runtime["runtimeProfileHash"], runtime["runtimeBuild"], runtime["variant"],
             runtime["runtimeAbi"], runtime["runtimePortProtocol"], runtime["bundleFormat"], runtime["irVersion"], runtime["irRevision"])
            == (PROFILE, PROFILE_HASH, RUNTIME_BUILD, "development", "1.1", "1.1", "gg-runtime-bundle-1", 1, 2),
            "Installed runtime is not the frozen development pair")
    for key, name in {"runtimeInventory": "runtime-inventory.json", "runtimePairReceipt": "game-runtime.pair.json",
                      "runtimeJs": "game-runtime.js", "runtimeWasm": "game-runtime.wasm"}.items():
        record = runtime[key]
        require(record == records[record["relativeFile"]] and parts[record["relativeFile"]] == files[f"runtime/{name}"],
                f"Installed runtime file differs: {name}")

    preimage = read_explicit(registry_preimage, MIB)
    proof = read_explicit(compile_proof, MIB)
    compiled = strict_json(proof)
    manifest = strict_json(files["data/runtime-bundle.json"])
    require(digest(preimage) == PUBLIC_E and manifest["schemaCatalogHash"] == PUBLIC_E
            and all(PUBLIC_E[7:].encode() in parts[WINDOWS_ROLES[role]] for role in ("CORE", "ARTIFACT")),
            "Public E reader proof does not match installed Core and Artifact")
    require(compiled["artifactDllSha256"] == records[artifact_name]["sha256"]
            and compiled["manifestHash"] == ref["manifestHash"], "H5 ABI build proof does not match the package")
    # 新实证可附完整块摘要清单。旧单图工具只留下一个摘要，包的块集合始终以已读取的 manifest 为准。
    actual_hashes = {block["hash"] for block in manifest["blocks"]}
    if "irHashes" in compiled:
        proof_hashes = compiled["irHashes"]
        require(isinstance(proof_hashes, list) and len(proof_hashes) == len(actual_hashes)
                and set(proof_hashes) == actual_hashes, "H5 ABI proof has a different block set")
    if "irHash" in compiled:
        require(compiled["irHash"] in actual_hashes, "H5 ABI proof references an absent block")

    def package_file(name):
        return logical_descriptor(name, files[name])

    binding = {
        "schema": "gg-h5-build-binding/1", "routeRegistrationHash": ROUTE_REGISTRATION, "targetRulesetHash": RULESET,
        "acceptedSnapshotRegistries": [PUBLIC_E], "compilerBuild": compiler,
        "compilerBuildInputs": logical_descriptor(inputs_name, parts[inputs_name]),
        "compilerModule": logical_descriptor(artifact_name, parts[artifact_name]),
        "packagerBuildHash": digest(files["provenance/packager-build-inputs.json"]),
        "packagerBuildInputs": package_file("provenance/packager-build-inputs.json"),
        "packagerModule": logical_descriptor("tools/h5/package.py", sources["tools/h5/package.py"]),
        "browserHost": package_file("game.js"), "siteTemplate": package_file("index.html"),
        "licenseSet": package_file("licenses/notice-index.json"), "runtimePairDescriptorHash": PAIR_HASH,
        "channel": "development", "hostPlatform": "windows-x64",
    }
    evidence = {"schema": "gg-h5-development-binding-evidence/1", "nativeBuildId": bundle["buildId"],
                "nativeBundle": metadata["nativeBundle"], "nativeLibraries": expected,
                "compilerVerified": records[receipt_name], "installationSha256": digest(installation),
                "registryPreimageSha256": digest(preimage), "compileProofSha256": digest(proof),
                "artifactManifestHash": ref["manifestHash"], "scope": "development_only"}
    files["provenance/h5-build-binding.json"] = encode(binding)
    files["provenance/h5-binding-evidence.json"] = encode(evidence)


def fixed_partitions(prepare_reply, execute_reply, files, ref, compiler, packager_hash):
    prepare_raw = read_explicit(prepare_reply, MIB)
    execute_raw = read_explicit(execute_reply, MIB)
    prepare, execute = strict_json(prepare_raw), strict_json(execute_raw)
    require(all(reply["ok"] is True and reply["protocolVersion"] == "1.0"
                and reply["data"]["diagnostics"] == [] for reply in (prepare, execute))
            and execute["data"]["artifact"] == ref, "H5 ABI replies do not describe this compiled artifact")
    prepared = prepare["data"]
    snapshot, source, options = prepared["snapshot"], prepared["sourceClosure"], prepared["options"]
    bundle = strict_json(files["data/runtime-bundle.json"])
    require(snapshot == source["snapshot"] and HASH.fullmatch(snapshot["manifestHash"])
            and snapshot["schemaCatalogHash"] == bundle["schemaCatalogHash"]
            and source["format"] == "gg-h5-fixed-source/1" and source["entrySceneId"] == bundle["entrySceneId"]
            and prepared["sourceClosureHash"] == digest(encode(source)) and prepared["compilerBuild"] == compiler,
            "H5 fixed source closure does not describe this build")
    config_id = source["exportConfigDocumentId"]
    require(UUID.fullmatch(config_id) and options == {
        "exportConfigDocumentId": config_id, "buildType": "debug", "includeSourceMaps": False,
        "signingCredentialRef": None, "targetProfileId": "h5-v1", "targetRulesetHash": RULESET,
    }, "Resolved H5 prepare options are outside the frozen route")
    configs = [doc for doc in source["documents"] if doc["documentId"] == config_id]
    require(len(configs) == 1 and configs[0]["kind"] == "project.export" and configs[0]["schemaVersion"] == 2
            and configs[0]["roles"] == ["export_config"] and UUID.fullmatch(configs[0]["versionId"])
            and HASH.fullmatch(configs[0]["contentHash"]), "Missing fixed export config identity")
    lowering = {key: bundle[key] for key in ("entrySceneId", "compilerBuild", "catalogHash",
                                             "runtimeProfileId", "runtimeProfileHash")}
    # 与 H5 prepare 相同的计划规范预像把固定快照、已解析选项和本次 lowering 锁在一起。
    plan = {"planVersion": 1, "route": "gg-h5-graph1-source-2a.dev.1", "planId": prepared["planId"],
            "snapshot": snapshot, "options": options, "lowering": lowering, "diagnostics": [],
            "sourceClosureHash": prepared["sourceClosureHash"]}
    require(UUID.fullmatch(plan["planId"]) and digest(encode(plan)) == prepared["planHash"],
            "H5 prepare plan digest mismatch")
    return {"snapshot.schemaCatalogHash": snapshot["schemaCatalogHash"], "manifestHash": snapshot["manifestHash"],
            "exportConfigVersion": configs[0]["versionId"], "sourceClosureHash": prepared["sourceClosureHash"],
            "compilerBuild": compiler, "packagerBuildHash": packager_hash, "runtimePairHash": PAIR_HASH,
            "targetRulesetHash": RULESET, "resolvedOptionsHash": digest(encode(options)),
            "resolvedOptions": options, "artifactManifestHash": ref["manifestHash"], "planHash": prepared["planHash"],
            "prepareReplySha256": digest(prepare_raw), "executeReplySha256": digest(execute_raw)}


def read_runtime(root):
    pair = read_file(root / "game-runtime.pair.json", 65536)
    inventory = read_file(directory(root / "generated") / "runtime-inventory.json", MIB)
    require(digest(pair) == PAIR_HASH and digest(inventory) == INVENTORY_HASH,
            "Runtime pair or inventory differs from the approved 2a development input")
    pair_object = strict_json(pair)
    require((pair_object["schema"], pair_object["abi"], pair_object["profileId"], pair_object["profileHash"],
             pair_object["runtimeBuild"], pair_object["variant"])
            == ("gg-game-runtime-pair-1", "1.1", PROFILE, PROFILE_HASH, RUNTIME_BUILD, "development"),
            "Unsupported runtime pair")
    files = {"runtime/game-runtime.pair.json": pair, "runtime/runtime-inventory.json": inventory}
    require([item["name"] for item in pair_object["files"]] == ["game-runtime.js", "game-runtime.wasm"],
            "Unexpected runtime pair members")
    for item in pair_object["files"]:
        raw = read_file(root / item["name"], item["bytes"])
        require(len(raw) == item["bytes"] and digest(raw) == "sha256:" + item["sha256"],
                f"Runtime pair member digest mismatch: {item['name']}")
        files[f"runtime/{item['name']}"] = raw
    return files


def read_artifact(root):
    require(UUID.fullmatch(root.name), "Compiler output must use its original artifact UUID directory")
    manifest = read_file(root / "manifest.json", 8 * MIB)
    marker = read_file(root / "ready.json", 65536)
    manifest_hash = digest(manifest)
    require(strict_json(marker) == {"format": "gg-artifact-ready-1", "manifestHash": manifest_hash},
            "Compiler output is incomplete or not bound to its ready marker")
    bundle = strict_json(manifest)
    required_fields = {
        "bundleFormat", "capabilitySet", "unitsVersion", "compilerBuild", "catalogHash", "schemaCatalogHash",
        "runtimeProfileId", "runtimeProfileHash", "fixedStepHz", "entrySceneId", "scene", "inputMaps",
        "graphs", "assets", "blocks",
    }
    require(set(bundle) == required_fields and bundle["bundleFormat"] == "gg-runtime-bundle-1"
            and bundle["capabilitySet"] == "scene2-graph1-first-path-1"
            and bundle["unitsVersion"] == "gg-plane-down-radian-runtime-1"
            and bundle["catalogHash"] == CATALOG and bundle["schemaCatalogHash"] in REGISTRIES
            and bundle["runtimeProfileId"] == PROFILE and bundle["runtimeProfileHash"] == PROFILE_HASH
            and re.fullmatch(r"gg-compiler-1-[0-9a-f]{64}", bundle["compilerBuild"])
            and bundle["assets"] == [], "Bundle is outside the approved development route")
    require(type(bundle["fixedStepHz"]) is int and 1 <= bundle["fixedStepHz"] <= 240
            and UUID.fullmatch(bundle["entrySceneId"]) and bundle["scene"]["documentId"] == bundle["entrySceneId"],
            "Invalid compiled scene identity or clock")
    require(isinstance(bundle["blocks"], list) and len(bundle["blocks"]) <= 20000
            and isinstance(bundle["graphs"], list) and len(bundle["graphs"]) <= 2048,
            "Unbounded graph inventory")
    blocks = {}
    for entry in bundle["blocks"]:
        sha = entry["hash"]
        length = entry["bytes"]
        require(set(entry) == {"hash", "bytes", "mediaType", "purpose"} and HASH.fullmatch(sha)
                and sha not in blocks and re.fullmatch(r"[1-9][0-9]{0,6}", length) and int(length) <= MIB
                and entry["purpose"] == "graph_ir" and entry["mediaType"] == "application/vnd.gamegen.ir+json",
                "Invalid compiled IR block descriptor")
        blocks[sha] = int(length)
    require(sum(blocks.values()) <= 64 * MIB, "IR block budget exceeded")
    graph_by_hash = {}
    graph_ids = set()
    for graph in bundle["graphs"]:
        graph_id, sha = graph["documentId"], graph["graphIRHash"]
        require(set(graph) == {"documentId", "sourceVersion", "graphIRHash", "irExecutionHash"}
                and UUID.fullmatch(graph_id) and UUID.fullmatch(graph["sourceVersion"])
                and HASH.fullmatch(graph["irExecutionHash"]) and graph_id not in graph_ids
                and sha not in graph_by_hash and sha in blocks, "Invalid graph to IR binding")
        graph_ids.add(graph_id)
        graph_by_hash[sha] = graph
    require(set(graph_by_hash) == set(blocks), "Bundle has an unreferenced IR block")
    blocks_path = directory(root / "blocks")
    require({entry.name for entry in blocks_path.iterdir()} == {sha[7:] for sha in blocks}, "Unexpected IR block files")
    files = {"data/runtime-bundle.json": manifest, "data/compile-ready.json": marker}
    for sha, length in sorted(blocks.items()):
        raw = read_file(blocks_path / sha[7:], length)
        require(len(raw) == length and digest(raw) == sha, f"IR block digest mismatch: {sha}")
        ir, graph = strict_json(raw), graph_by_hash[sha]
        require(type(ir["irVersion"]) is int and ir["irVersion"] == 1
                and type(ir["irRevision"]) is int and ir["irRevision"] == 2
                and ir["compilerBuild"] == bundle["compilerBuild"] and ir["catalogHash"] == CATALOG
                and ir["runtimeProfile"] == PROFILE and ir["documentId"] == graph["documentId"]
                and ir["sourceVersion"] == graph["sourceVersion"], f"IR identity mismatch: {sha}")
        files[f"data/blocks/{sha[7:]}.bin"] = raw
    ref = {"artifactId": root.name, "kind": "runtime_bundle", "manifestHash": manifest_hash,
           "contentHash": manifest_hash, "bytes": str(len(manifest) + sum(blocks.values()))}
    return files, ref, bundle["compilerBuild"]


def read_notices(root):
    notices = {}
    total = 0

    def fail_walk(error):
        raise error

    for current, folders, names in os.walk(root, onerror=fail_walk):
        current = directory(Path(current))
        for folder in folders:
            directory(current / folder)
        for name in sorted(names):
            path = current / name
            raw = read_file(path, MIB)
            require(raw.decode("utf-8").strip(), f"Empty notice: {path}")
            relative = path.relative_to(root).as_posix()
            if not relative.endswith(".txt"):
                relative += ".txt"
            destination = f"licenses/{relative}"
            check_path(destination)
            require(destination not in notices, f"Duplicate notice path: {destination}")
            notices[destination] = raw
            total += len(raw)
            require(total <= 8 * MIB, "Notices exceed the text budget")
    require(notices, "A real notice directory with text files is required")
    return notices


def rename_exclusive(source, target):
    # POSIX rename 可能覆盖并发创建的空目录。这里用平台原子操作同时检查目标不存在。
    if os.name == "nt":
        os.rename(source, target)
        return
    import ctypes

    libc = ctypes.CDLL(None, use_errno=True)
    old, new = os.fsencode(source), os.fsencode(target)
    if sys.platform == "linux":
        rename = libc.renameat2
        rename.argtypes = (ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint)
        status = rename(-100, old, -100, new, 1)  # AT_FDCWD / RENAME_NOREPLACE
    elif sys.platform == "darwin":
        rename = libc.renamex_np
        rename.argtypes = (ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint)
        status = rename(old, new, 4)  # RENAME_EXCL
    else:
        raise ValueError(f"No exclusive directory publication for {sys.platform}")
    if status != 0:
        error = ctypes.get_errno()
        raise OSError(error, os.strerror(error), target)


@contextmanager
def private_staging(parent):
    if "GG_H5_PRIVATE_WORKER_SLOT" not in os.environ:
        with tempfile.TemporaryDirectory(prefix=".gamegen-h5-", dir=parent) as temporary:
            yield Path(temporary)
        return
    # Python 的 0700 目录会改写 Windows ACL。受限作业须继承宿主已设置的私有出槽 ACL。
    temporary = parent / (".gamegen-h5-" + os.urandom(16).hex())
    temporary.mkdir(exist_ok=False)
    try:
        yield directory(temporary)
    finally:
        directory(temporary)
        shutil.rmtree(temporary)


def assemble(files, output, rules):
    # 清单形状、排序、MIME 和自排除规则与原生 H5 staging 的开发通道一致。
    spellings = {FILE_MANIFEST: (FILE_MANIFEST, False)}
    rows = []
    for path, raw in sorted(files.items()):
        check_path(path)
        parts = path.split("/")
        for depth in range(1, len(parts) + 1):
            name = "/".join(parts[:depth])
            folder = depth < len(parts)
            old = spellings.setdefault(name.lower(), (name, folder))
            require(old == (name, folder) and (folder or name.lower() != FILE_MANIFEST),
                    f"H5 output path conflict: {path}")
        suffix = Path(path).suffix.lower()
        require(suffix in rules["allowedFileTypes"], f"File type is outside the target ruleset: {path}")
        rows.append({**descriptor(path, raw), "mime": MIME[suffix]})
    manifest = encode({"format": "gg-h5-file-manifest/1", "targetProfileId": rules["id"],
                       "targetLayout": rules["targetLayout"], "targetRulesetHash": RULESET, "files": rows})
    total = sum(row["bytes"] for row in rows) + len(manifest)
    require(total <= min(BUDGET, rules["totalMaxBytes"]), "H5 package exceeds the development budget")
    parent = directory(output.parent)
    require(output.name not in {"", ".", ".."} and not os.path.lexists(output),
            f"Choose a new output directory: {output}")
    # 工作目录位于目标同一文件系统。公开目录在所有文件完成回读后才出现。
    with private_staging(parent) as temporary:
        staging = temporary / "package"
        staging.mkdir()
        for row in rows:
            target = staging / row["path"]
            target.parent.mkdir(parents=True, exist_ok=True)
            with target.open("xb") as stream:
                stream.write(files[row["path"]])
            actual = read_file(target, row["bytes"])
            require(descriptor(row["path"], actual) == {key: row[key] for key in ("path", "bytes", "sha256")},
                    f"Readback mismatch: {row['path']}")
        with (staging / FILE_MANIFEST).open("xb") as stream:
            stream.write(manifest)
        require(read_file(staging / FILE_MANIFEST, len(manifest)) == manifest, "File manifest readback mismatch")
        rename_exclusive(staging, output)
    return {"output": str(output), "manifestSha256": digest(manifest), "bytes": total,
            "scope": "development_only", "release_permitted": False}


def build_inputs(sources):
    # 使用稳定相对路径记录真实输入。路径不同的正常调用仍产生同一开发打包器身份。
    python = Path(sys.executable).resolve()
    executable = read_file(python, 64 * MIB)
    return encode({
        "format": "gg-h5-development-packager-inputs/1", "routeRegistrationHash": ROUTE_REGISTRATION,
        "sourceFiles": [descriptor(path, raw) for path, raw in sorted(sources.items())],
        "tools": [{"name": "python", "implementation": sys.implementation.name,
                   "version": sys.version, **descriptor(python.name, executable)}],
        "actions": [{"tool": "python", "argv": [
            "tools/h5/package.py", "--tool-root", "${toolRoot}", "--runtime", "${runtime}",
            "--artifact", "${artifact}", "--licenses", "${licenses}", "--ruleset", "${ruleset}",
            "--route-registration", "${routeRegistration}", "--output", "${output}",
        ]}, {"tool": "python", "argv": [
            "tools/h5/package.py", "--tool-root", "${toolRoot}", "--runtime", "${runtime}",
            "--artifact", "${artifact}", "--licenses", "${licenses}", "--ruleset", "${ruleset}",
            "--route-registration", "${routeRegistration}", "--output", "${output}",
            "--component-root", "${componentRoot}", "--registry-preimage", "${registryPreimage}",
            "--compile-proof", "${compileProof}", "--prepare-reply", "${prepareReply}",
            "--execute-reply", "${executeReply}",
        ]}],
    })


def package(tools, runtime, artifact, licenses, ruleset, route_registration, output,
            component_root=None, registry_preimage=None, compile_proof=None, prepare_reply=None, execute_reply=None):
    tools = directory(tools)
    require(Path(__file__).resolve() == (tools / "tools/h5/package.py").resolve(), "Explicit tool root does not own this packager")
    ruleset = read_file(directory(ruleset.parent) / ruleset.name, MIB)
    rules = strict_json(ruleset)
    require(rules.pop("sha256") == RULESET and digest(encode(rules)) == RULESET,
            "Target ruleset does not match its frozen canonical identity")
    route_registration = read_file(directory(route_registration.parent) / route_registration.name, MIB)
    require(digest(route_registration) == ROUTE_REGISTRATION, "Route registration differs from the frozen input")
    files = read_runtime(directory(runtime))
    artifact_files, ref, compiler_build = read_artifact(directory(artifact))
    notices = read_notices(directory(licenses))
    notices["licenses/notice-index.json"] = encode({"schema": "gg-h5-notice-index/1",
                                                  "files": [descriptor(path, raw) for path, raw in sorted(notices.items())]})
    template_root = directory(tools / "tools/h5")
    sources = {"tools/h5/package.py": read_file(template_root / "package.py", MIB),
               "tools/h5/index.template.html": read_file(template_root / "index.template.html", MIB),
               "artifact/h5/browser-host.template": read_file(directory(tools / "artifact/h5") / "browser-host.template", MIB)}
    files["provenance/target-ruleset.json"] = ruleset
    files["provenance/route-registration.json"] = route_registration
    identity = build_inputs({**sources, **files, **notices})
    files["provenance/packager-build-inputs.json"] = identity
    files.update(artifact_files)
    files.update(notices)
    files["index.html"] = sources["tools/h5/index.template.html"]
    files["game.js"] = sources["artifact/h5/browser-host.template"]
    common_js = files["runtime/game-runtime.js"]
    # 文件拼接在本机构建时完成，浏览器执行静态脚本。
    files["runtime/browser-runtime.js"] = (
        b"(function (root) {\n'use strict';\nconst module = {exports: {}};\n" + common_js
        + b"\nObject.defineProperty(root, 'GameGenCreateRuntime', {value: module.exports});\n})(globalThis);\n"
    )
    wasm = "runtime/game-runtime.wasm"
    manifest = "data/runtime-bundle.json"
    files["game-config.json"] = encode({
        "schema": "gg-h5-development-config/1", "targetProfileId": "h5-v1", "artifact": ref,
        "runtime": {"profileId": PROFILE, "profileHash": PROFILE_HASH, "runtimeBuild": RUNTIME_BUILD},
        "wasm": descriptor(wasm, files[wasm]), "manifest": descriptor(manifest, files[manifest]),
        "blocks": [descriptor(path, data) for path, data in sorted(artifact_files.items())
                   if path.startswith("data/blocks/")],
    })
    require(len({item is None for item in (component_root, registry_preimage, compile_proof)}) == 1,
            "Component root, registry preimage and H5 compile proof must be supplied together")
    require((prepare_reply is None) == (execute_reply is None), "H5 prepare and execute replies must be supplied together")
    if component_root is not None:
        development_binding(component_root, registry_preimage, compile_proof, files, sources, ref, compiler_build)
    partitions = None
    if prepare_reply is not None:
        partitions = fixed_partitions(prepare_reply, execute_reply, files, ref, compiler_build, digest(identity))
    files["development-receipt.json"] = encode({
        "schema": "gg-h5-development-receipt/1", "scope": "development_only",
        "targetRulesetHash": RULESET, "runtimePairHash": PAIR_HASH, "compilerBuild": compiler_build,
        "packagerBuildHash": digest(identity), "packagerBuildInputs": "provenance/packager-build-inputs.json",
        "artifactManifestHash": ref["manifestHash"], "sourceLicenseVerified": False,
        "componentInstallationBinding": ("development_verified" if component_root is not None else "not_provided"),
        "partitions": partitions,
        "browserVerification": "not_run",
        "runtimeVerification": "not_run", "release_permitted": False,
    })
    return assemble(files, output.absolute(), rules)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool-root", type=Path, required=True, help="含受控工具和静态模板的 native 目录")
    parser.add_argument("--runtime", type=Path, required=True, help="固定 2a 开发构建目录")
    parser.add_argument("--artifact", type=Path, required=True, help="ggh5 生成的具体 artifact UUID 目录")
    parser.add_argument("--licenses", type=Path, required=True, help="实际许可证和通知原文目录")
    parser.add_argument("--ruleset", type=Path, required=True, help="真实冻结 TargetRuleset JSON")
    parser.add_argument("--route-registration", type=Path, required=True, help="真实冻结路由注册 JSON")
    parser.add_argument("--component-root", type=Path, help="可选的私有 Windows x64 组件安装根目录")
    parser.add_argument("--registry-preimage", type=Path, help="可选的实际公开 E reader 构建预像")
    parser.add_argument("--compile-proof", type=Path, help="可选的本次 H5 ABI 编译实证 JSON")
    parser.add_argument("--prepare-reply", type=Path, help="可选的原始 H5 ABI prepare 成功回复")
    parser.add_argument("--execute-reply", type=Path, help="可选的同一次 H5 ABI execute 成功回复")
    parser.add_argument("--output", type=Path, required=True, help="已存在父目录下的新开发包目录")
    args = parser.parse_args()
    try:
        result = package(args.tool_root, args.runtime, args.artifact, args.licenses,
                         args.ruleset, args.route_registration, args.output,
                         args.component_root, args.registry_preimage, args.compile_proof,
                         args.prepare_reply, args.execute_reply)
        print(encode(result).decode("utf-8"))
    except (OSError, ValueError, TypeError, KeyError, AttributeError) as error:
        parser.exit(1, f"H5 development package: {error}\n")


if __name__ == "__main__":
    main()
