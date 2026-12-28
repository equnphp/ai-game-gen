"""核验并暂存 ARM64 宿主输入，使用同一清单读回 APK。"""

import argparse
import hashlib
import importlib.util
import json
from pathlib import Path
import posixpath
import re
import shutil
import stat
import struct
import tempfile
from zipfile import ZipFile


LIBRARIES = {
    "CORE": "libggcore.so",
    "ARTIFACT": "libggartifact.so",
    "SQLITE": "libgg_sqlite3.so",
}
RUST_NAME = "libgamegen_editor_native.so"
LIBCXX_NAME = "libc++_shared.so"
# 与 Android Rust 宿主一致，只接受 NDK r27d 的 ARM64 C++ 运行库。
LIBCXX_SHA256 = "sha256:d523468d62d9b603cb3354294d70d4b2feabf2c3f1e43b0c96c9aabf32813708"
BUNDLE_NAME = "native-runtime-bundle.json"
NDK_ABI = "arm64-v8a"
APK_ABI_PATH = f"lib/{NDK_ABI}"
ELF_HEADER_BYTES = 64
PAGE_BYTES = 16_384
ASSEMBLER_NAME = "libgg_android_player_assembler.so"
OPENCODE_ASSET_PREFIX = "assets/opencode/"
OPENCODE_BASE_INSTALLATION = "assets/opencode/installation.json"
OPENCODE_TURN_PREFIX = "assets/gamegen-turn-"
OPENCODE_TURN_INSTALLATION = OPENCODE_TURN_PREFIX + "installation.json"
OPENCODE_BUN_PATH = f"{APK_ABI_PATH}/libgg_opencode_bun.so"
OPENCODE_POLICY_PATH = (
    Path(__file__).resolve().parents[2] / "native/contracts/opencode"
    / "android-opencode-service-materials.1/asset-policy.json"
)
OPENCODE_POLICY_SHA256 = "sha256:5f8836ac09c7019fd365681bd8fb5c34dd122ffde89c6831242f0ed0161f7a54"


def check_assembler_exports(path):
    # 从实际 ELF 的动态符号表核导出，不执行未受信的产物。
    data = path.read_bytes()
    if len(data) < 64:
        raise ValueError("组装器 ELF 头过短")
    shoff = struct.unpack_from("<Q", data, 40)[0]
    shsize, shnum = struct.unpack_from("<HH", data, 58)
    section = struct.Struct("<IIQQQQIIQQ")
    if shsize != section.size or shnum == 0 or shoff + shsize * shnum > len(data):
        raise ValueError("组装器 ELF section 表无效")
    sections = [section.unpack_from(data, shoff + i * shsize) for i in range(shnum)]
    dyn = [s for s in sections if s[1] == 11]
    if len(dyn) != 1:
        raise ValueError("组装器动态符号表不唯一")
    entry = dyn[0]
    offset, size, link, entsize = entry[4], entry[5], entry[6], entry[9]
    if link >= len(sections) or entsize != 24 or size % entsize or offset + size > len(data):
        raise ValueError("组装器动态符号表无效")
    strings = sections[link]
    begin, length = strings[4], strings[5]
    if strings[1] != 3 or begin + length > len(data):
        raise ValueError("组装器动态字符串表无效")
    # 动态加载器使用 PT_DYNAMIC，而非 section 名称；两套地址必须指向同一字节。
    phoff = struct.unpack_from("<Q", data, 32)[0]
    phsize, phnum = struct.unpack_from("<HH", data, 54)
    program = struct.Struct("<IIQQQQQQ")
    if phsize != program.size or phnum == 0 or phoff + phsize * phnum > len(data):
        raise ValueError("组装器程序头无效")
    programs = [program.unpack_from(data, phoff + i * phsize) for i in range(phnum)]
    def mapped(address, count):
        hits = [p[2] + address - p[3] for p in programs if p[0] == 1 and
                address >= p[3] and address + count <= p[3] + p[5] and
                p[2] + p[5] <= len(data)]
        if len(hits) != 1:
            raise ValueError("组装器动态地址不唯一或越界")
        return hits[0]
    dynamic = [p for p in programs if p[0] == 2]
    if len(dynamic) != 1 or dynamic[0][2] + dynamic[0][5] > len(data) or dynamic[0][5] % 16:
        raise ValueError("组装器动态段无效")
    tags = {}
    terminated = False
    for pos in range(dynamic[0][2], dynamic[0][2] + dynamic[0][5], 16):
        tag, value = struct.unpack_from("<qQ", data, pos)
        if tag == 0:
            terminated = True
            break
        if tag in (4, 5, 6, 10, 11, 0x6ffffef5):
            if tag in tags:
                raise ValueError("组装器动态标记重复")
            tags[tag] = value
    if (not terminated or tags.get(6) != entry[3] or tags.get(5) != strings[3] or
            tags.get(10) != length or tags.get(11) != entsize or
            mapped(entry[3], size) != offset or mapped(strings[3], length) != begin):
        raise ValueError("组装器加载用符号表与 section 不一致")
    count = size // entsize
    if 4 in tags:
        pos = mapped(tags[4], 8)
        buckets, chains = struct.unpack_from("<II", data, pos)
        if chains != count or buckets == 0:
            raise ValueError("组装器动态哈希表不一致")
        mapped(tags[4], 8 + 4 * (buckets + chains))
    if 0x6ffffef5 in tags:
        address = tags[0x6ffffef5]
        pos = mapped(address, 16)
        buckets, first, bloom, _ = struct.unpack_from("<IIII", data, pos)
        if not buckets or not bloom or first > count:
            raise ValueError("组装器 GNU 哈希表无效")
        bucket_at = address + 16 + bloom * 8
        bucket_offset = mapped(bucket_at, 4 * buckets)
        visited = set()
        for i in range(buckets):
            index = struct.unpack_from("<I", data, bucket_offset + i * 4)[0]
            if index and (index < first or index >= count):
                raise ValueError("组装器 GNU 哈希符号越界")
            while index:
                if index >= count:
                    raise ValueError("组装器 GNU 哈希链越界")
                if index in visited:
                    raise ValueError("组装器 GNU 哈希链重复")
                visited.add(index)
                chain_at = bucket_at + 4 * buckets + 4 * (index - first)
                chain = struct.unpack_from("<I", data, mapped(chain_at, 4))[0]
                if chain & 1:
                    break
                index += 1
    if 4 not in tags and 0x6ffffef5 not in tags:
        raise ValueError("组装器缺少动态哈希表")
    names = []
    for pos in range(offset, offset + size, entsize):
        name, info, other, index, _, _ = struct.unpack_from("<IBBHQQ", data, pos)
        if index == 0 or info >> 4 not in (1, 2) or other & 3 not in (0, 3):
            continue
        if name >= length:
            raise ValueError("组装器符号名称越界")
        end = data.find(b"\0", begin + name, begin + length)
        if end < 0:
            raise ValueError("组装器符号名称未终止")
        names.append(data[begin + name:end])
    if names != [b"gg_android_player_private_assemble_v1"]:
        raise ValueError("组装器导出符号与私有 ABI 不符")


def _unique_json(raw):
    def unique(pairs):
        result = {}
        for key, value in pairs:
            if key in result:
                raise ValueError("安装索引包含重复字段")
            result[key] = value
        return result
    return json.loads(raw, object_pairs_hook=unique)


def check_generation_schema(installation, schema_path=None):
    # 同代打包不信任目录自报；独立复用受固定摘要保护的 Schema 检查。
    repo = Path(__file__).resolve().parents[2]
    generator_path = repo / "native/tools/apk-export/build_generation.py"
    schema_path = schema_path or repo / "native/contracts/apk/android-apk-editor-export.1/apk-offline-installation.android-main-touch.schema.json"
    spec = importlib.util.spec_from_file_location("gamegen_apk_generation_check", generator_path)
    if spec is None or spec.loader is None:
        raise ValueError("APK 安装 Schema 检查器缺失")
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    raw = schema_path.read_bytes()
    if "sha256:" + hashlib.sha256(raw).hexdigest() != verifier.INSTALLATION_SCHEMA_SHA256:
        raise ValueError("APK 安装 Schema 摘要不符")
    schema = verifier.strict(raw)
    if not verifier.schema_valid(schema, installation, schema):
        raise ValueError("APK 安装清单不符合冻结 Schema")
    return verifier


def collect_apk_export(source, assembler, staged_native, destination, schema_path=None):
    # 安装代次、native 与 DEX 只以对应清单行的实际字节为准。
    root = source / "assets" / "apk-export"
    current_raw = (root / "current.json").read_bytes()
    current = _unique_json(current_raw)
    if not isinstance(current, dict):
        raise ValueError("APK 导出代次索引无效")
    generation = current.get("generation")
    if (set(current) != {"schema", "generation", "installation"} or
            current["schema"] != "gg-android-bundled-apk-export-index/1" or
            not isinstance(generation, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}", generation) or ".." in generation):
        raise ValueError("APK 导出代次索引无效")
    ref = current["installation"]
    rel = f"apk-export/generations/{generation}/installation.json"
    if not isinstance(ref, dict) or set(ref) != {"assetPath", "bytes", "sha256"} or ref["assetPath"] != rel:
        raise ValueError("APK 安装索引引用无效")
    installation_raw = (source / "assets" / rel).read_bytes()
    if len(installation_raw) != ref["bytes"] or "sha256:" + hashlib.sha256(installation_raw).hexdigest() != ref["sha256"]:
        raise ValueError("APK 安装清单摘要不符")
    installation = _unique_json(installation_raw)
    if not isinstance(installation, dict) or installation.get("schema") != "gg-apk-offline-installation/1" or installation.get("generation") != generation or installation.get("hostPlatform") != "android-arm64":
        raise ValueError("APK 安装代次或平台不符")
    verifier = check_generation_schema(installation, schema_path)
    files = installation.get("files")
    if not isinstance(files, list) or not 28 <= len(files) <= 1024:
        raise ValueError("APK 安装文件清单无效")
    expected, dex, seen, prefixes = {}, {}, set(), {}
    asset_root = root / "generations" / generation / "files"
    rows = {}
    previous = None
    for row in files:
        if not isinstance(row, dict) or set(row) != {"path", "storage", "bytes", "sha256", "provider", "license"}:
            raise ValueError("APK 安装文件行无效")
        path, storage = row["path"], row["storage"]
        if not isinstance(path, str) or not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9_.-]*(?:/[A-Za-z0-9_-][A-Za-z0-9_.-]*)*", path) or ".." in path:
            raise ValueError("APK 安装材料路径无效")
        key = path.lower()
        if previous is not None and previous.encode("ascii") >= path.encode("ascii"):
            raise ValueError("APK 安装文件未按路径升序排列")
        previous = path
        if key in seen or any(key.startswith(other + "/") or other.startswith(key + "/") for other in seen):
            raise ValueError("APK 安装材料路径冲突")
        parts = path.split("/")
        for i, part in enumerate(parts):
            stem = part.split(".", 1)[0].lower()
            if len(part) > 255 or part.endswith(".") or stem in {"con", "prn", "aux", "nul"} or re.fullmatch(r"(?:com|lpt)[0-9]", stem):
                raise ValueError("APK 安装材料路径无效")
            prefix = "/".join(parts[:i + 1])
            folded, is_dir = prefix.lower(), i + 1 < len(parts)
            if folded in prefixes and (not is_dir or prefixes[folded] != (prefix, True)):
                raise ValueError("APK 安装材料目录别名")
            prefixes[folded] = (prefix, is_dir)
        seen.add(key)
        info = {"bytes": row["bytes"], "sha256": row["sha256"]}
        if not isinstance(info["bytes"], int) or isinstance(info["bytes"], bool) or info["bytes"] <= 0 or not isinstance(info["sha256"], str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", info["sha256"]):
            raise ValueError("APK 安装材料摘要或长度无效")
        if not isinstance(row["provider"], str) or not re.fullmatch(r"[a-z][a-z0-9_.-]{0,127}", row["provider"]) or not isinstance(row["license"], dict) or set(row["license"]) != {"id", "noticePath"} or not isinstance(row["license"]["id"], str) or not row["license"]["id"] or not isinstance(row["license"]["noticePath"], str):
            raise ValueError("APK 安装材料来源或许可无效")
        rows[path] = row
        if storage == "apk_asset":
            item = asset_root.joinpath(*path.split("/"))
            if item.is_symlink() or any(parent.is_symlink() for parent in item.parents if parent != asset_root.parent):
                raise ValueError("APK 安装材料不能使用符号链接")
            with item.open("rb") as stream:
                if digest(stream) != info:
                    raise ValueError(f"APK 安装材料摘要不符：{path}")
            target = destination / "assets" / "apk-export" / "generations" / generation / "files" / path
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(item, target)
            with target.open("rb") as stream:
                if digest(stream) != info:
                    raise ValueError(f"APK 安装材料复制后摘要不符：{path}")
            expected[f"assets/apk-export/generations/{generation}/files/{path}"] = info
        elif storage == "native_library":
            if not path.startswith(APK_ABI_PATH + "/") or "/" in path[len(APK_ABI_PATH)+1:]:
                raise ValueError("APK 原生库路径无效")
            name = path.rsplit("/", 1)[-1]
            candidate = assembler if name == ASSEMBLER_NAME else staged_native / name
            with candidate.open("rb") as stream:
                if digest(stream) != info:
                    raise ValueError(f"APK 原生安装材料摘要不符：{path}")
        elif storage == "editor_dex":
            if not re.fullmatch(r"editor-code/classes(?:[2-9]|[1-9][0-9]+)?\.dex", path):
                raise ValueError("编辑器 DEX 名称无效")
            dex[path.removeprefix("editor-code/")] = info
        else:
            raise ValueError("APK 安装材料存储类型无效")
    assembler_row = rows.get(f"{APK_ABI_PATH}/{ASSEMBLER_NAME}")
    if not assembler_row or assembler_row["storage"] != "native_library" or not dex:
        raise ValueError("APK 安装缺少组装器或编辑器 DEX")
    roles = installation.get("roles")
    role_names = {"sourceReader", "gameCompiler", "assembler", "cooker", "signerAdapter", "verifier", "playerDex", "manifestModel", "resourceModel", "defaultIcons", "bootstrap", "touchHost", "runtimeJS", "runtimeWasm", "runtimePair", "targetRuleset", "licenses"}
    if not isinstance(roles, dict) or set(roles) != role_names:
        raise ValueError("APK 安装角色闭包不完整")
    if not isinstance(roles["assembler"], dict) or roles["assembler"].get("modulePath") != f"{APK_ABI_PATH}/{ASSEMBLER_NAME}" or roles["assembler"].get("abi") != "gg_android_player_private/1":
        raise ValueError("APK 组装器角色与私有 ABI 不符")
    references = {"provenance/apk-assembler.build-inputs.json"}
    for entry in roles.values():
        if not isinstance(entry, dict):
            raise ValueError("APK 安装角色无效")
        for key, value in entry.items():
            if key in {"path", "modulePath", "bindingPath", "buildInputsPath", "producerPath", "entryPath", "scriptPath", "configTemplatePath"}:
                if not isinstance(value, str) or value not in rows:
                    raise ValueError("APK 安装角色文件缺失")
                references.add(value)
            elif key in {"files", "dexFiles", "playerFiles", "installationFiles"}:
                if not isinstance(value, list) or any(not isinstance(item, str) or item not in rows for item in value) or value != sorted(set(value)):
                    raise ValueError("APK 安装角色文件集合无效")
                references.update(value)
    if references != set(rows):
        raise ValueError("APK 安装文件与角色闭包不一致")
    notices = set(roles["licenses"].get("playerFiles", [])) | set(roles["licenses"].get("installationFiles", []))
    if not notices or any(row["license"]["noticePath"] not in notices for row in rows.values()):
        raise ValueError("APK 安装许可引用无效")
    bundle = _unique_json((destination / "assets" / BUNDLE_NAME).read_bytes())
    if roles["sourceReader"]["build"] != bundle.get("buildId"):
        raise ValueError("APK 安装 Core 构建身份不一致")
    compiler_build = roles["gameCompiler"]["build"]
    if compiler_build.encode("ascii") not in (staged_native / LIBRARIES["ARTIFACT"]).read_bytes():
        raise ValueError("APK 安装编译器构建身份不一致")
    assembler_input = (asset_root / "provenance/apk-assembler.build-inputs.json").read_bytes()
    assembler_meta = _unique_json(assembler_input)
    assembler_build = "gg-apk-asm-1-" + hashlib.sha256(assembler_input).hexdigest()
    header_rows = [item for item in assembler_meta.get("sourceFiles", []) if isinstance(item, dict) and
                   item.get("path") in {"native/artifact/android_player/package_c.h", "artifact/android_player/package_c.h", "src/native/artifact/android_player/package_c.h"}]
    if (verifier.canonical(assembler_meta) != assembler_input or assembler_meta.get("schema") != "gg-apk-assembler-build-inputs/1" or
            assembler_meta.get("hostPlatform") != "android-arm64" or assembler_build != roles["assembler"]["build"] or
            assembler_meta.get("contractSha256") != roles["assembler"]["contractSha256"] or
            len(header_rows) != 1 or header_rows[0].get("sha256") != roles["assembler"]["headerSha256"] or
            assembler_build.encode("ascii") not in assembler.read_bytes()):
        raise ValueError("APK 安装组装器构建证据不一致")
    cooker_path = "provenance/apk-png-cooker.binding.json"
    cooker_inputs_path = "provenance/apk-png-cooker.build-inputs.json"
    cooker_raw = (asset_root / cooker_path).read_bytes()
    cooker_inputs = (asset_root / cooker_inputs_path).read_bytes()
    cooker = _unique_json(cooker_raw)
    cook_input_value = _unique_json(cooker_inputs)
    schema_directory = schema_path.parent if schema_path else Path(__file__).resolve().parents[2] / "native/contracts/apk/android-apk-editor-export.1"
    cooker_schema_raw = (schema_directory / "cooker-binding.schema.json").read_bytes()
    if "sha256:" + hashlib.sha256(cooker_schema_raw).hexdigest() != verifier.COOKER_SCHEMA_SHA256:
        raise ValueError("APK 加工器 Schema 摘要不符")
    cooker_schema = verifier.strict(cooker_schema_raw)
    if (not verifier.schema_valid(cooker_schema["$defs"]["androidBinding"], cooker, cooker_schema) or
            not verifier.schema_valid(cooker_schema["$defs"]["buildInputs"], cook_input_value, cooker_schema) or
            verifier.canonical(cooker) != cooker_raw or verifier.canonical(cook_input_value) != cooker_inputs):
        raise ValueError("APK 加工器绑定或构建预像无效")
    cook_hash = "sha256:" + hashlib.sha256(cooker_inputs).hexdigest()
    identity = cooker["identity"]
    producer = rows["lib/arm64-v8a/libgamegen_editor_native.so"]
    if (cooker["generation"] != generation or cooker["buildInputs"]["sha256"] != cook_hash or
            cooker["buildInputs"]["bytes"] != len(cooker_inputs) or identity["buildInputsSha256"] != cook_hash or
            identity["producer"]["bytes"] != producer["bytes"] or identity["producer"]["sha256"] != producer["sha256"] or
            cooker["cookerBuild"] != "sha256:" + hashlib.sha256(verifier.canonical(identity)).hexdigest() or
            cooker["cookerBuild"] != roles["cooker"]["cookerBuild"]):
        raise ValueError("APK 加工器同代身份不一致")
    for name in ("signerAdapter", "verifier"):
        role = roles[name]
        dex_rows = [{"path": path, "bytes": rows[path]["bytes"], "sha256": rows[path]["sha256"]} for path in role["dexFiles"]]
        identity = {"abi": role["abi"], "entry": role["entry"], "dexFiles": dex_rows}
        if role["build"] != "sha256:" + hashlib.sha256(verifier.canonical(identity)).hexdigest():
            raise ValueError("APK 签名或验签角色身份不一致")
    # pair 与触控绑定采用各自的已核原字节，不只相信角色字段。
    pair_path = "provenance/apk-game-runtime.pair.json"
    touch_path = "provenance/apk-touch-host.binding.json"
    rule_path = "provenance/ruleset.json"
    pair_raw = (asset_root / pair_path).read_bytes()
    touch_raw = (asset_root / touch_path).read_bytes()
    pair = _unique_json(pair_raw)
    touch = _unique_json(touch_raw)
    if (not isinstance(pair, dict) or not isinstance(touch, dict) or
            installation["runtimePairHash"] != rows[pair_path]["sha256"] or
            installation["targetRulesetHash"] != rows[rule_path]["sha256"] or
            pair.get("profileId") != installation["runtimeProfileId"] or
            pair.get("profileHash") != installation["runtimeProfileHash"] or
            pair.get("runtimeBuild") != installation["runtimeBuild"] or
            touch.get("generation") != generation or touch.get("runtimePairHash") != installation["runtimePairHash"] or
            touch.get("runtimeProfileHash") != installation["runtimeProfileHash"] or
            touch.get("runtimeBuild") != installation["runtimeBuild"] or
            touch.get("targetRulesetHash") != installation["targetRulesetHash"] or
            touch.get("schema") != "gg-apk-main-touch-host-binding/1" or
            touch.get("runtimeProfileId") != installation["runtimeProfileId"] or
            touch.get("bridgeId") != "gg-game-touch/1" or touch.get("bridgeVersion") != 1 or
            touch.get("scriptOrder") != ["runtime/game-runtime.js", "host/apk-touch-core.js", "host/apk-touch-host.js", "host/apk-player-bootstrap.js"]):
        raise ValueError("APK 运行时与触控材料代次不符")
    pair_binding = touch.get("runtimePair")
    if not isinstance(pair_binding, dict) or pair_binding.get("path") != pair_path or pair_binding.get("bytes") != rows[pair_path]["bytes"] or pair_binding.get("sha256") != rows[pair_path]["sha256"]:
        raise ValueError("APK 触控运行时配对绑定不符")
    for name, path in [("game-runtime.js", "assets/game/runtime/game-runtime.js"),
                       ("game-runtime.wasm", "assets/game/runtime/game-runtime.wasm")]:
        pair_files = pair.get("files")
        if not isinstance(pair_files, list):
            raise ValueError("APK 运行时配对无效")
        matches = [item for item in pair_files if isinstance(item, dict) and item.get("name") == name]
        if len(matches) != 1 or matches[0].get("bytes") != rows[path]["bytes"] or "sha256:" + str(matches[0].get("sha256", "")) != rows[path]["sha256"]:
            raise ValueError("APK 运行时配对成员不符")
    for key, path in [("touchCore", "assets/game/host/apk-touch-core.js"),
                      ("touchHost", "assets/game/host/apk-touch-host.js"),
                      ("bootstrapEntry", "assets/game/index.html"),
                      ("bootstrapScript", "assets/game/host/apk-player-bootstrap.js")]:
        item = touch.get(key)
        if not isinstance(item, dict) or item.get("path") != path or item.get("bytes") != rows[path]["bytes"] or item.get("sha256") != rows[path]["sha256"]:
            raise ValueError("APK 触控材料绑定不符")
        if item.get("mime") != ("text/html" if path.endswith(".html") else "text/javascript"):
            raise ValueError("APK 触控材料 MIME 不符")
    for relpath, data in [("apk-export/current.json", current_raw), (rel, installation_raw)]:
        target = destination / "assets" / relpath
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        expected["assets/" + relpath] = {"bytes": len(data), "sha256": "sha256:" + hashlib.sha256(data).hexdigest()}
    return expected, dex


def digest(stream):
    hasher = hashlib.sha256()
    size = 0
    for block in iter(lambda: stream.read(1024 * 1024), b""):
        size += len(block)
        hasher.update(block)
    return {"bytes": size, "sha256": "sha256:" + hasher.hexdigest()}


def check_libcxx_digest(info):
    if info["sha256"] != LIBCXX_SHA256:
        raise ValueError(f"NDK r27d ARM64 {LIBCXX_NAME} SHA-256 不符，实际为 {info['sha256']}")


def check_aarch64(path):
    with path.open("rb") as stream:
        head = stream.read(ELF_HEADER_BYTES)
        if len(head) != ELF_HEADER_BYTES or head[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<HH", head, 16) != (3, 183):
            raise ValueError(f"要求 AArch64 ELF64 动态库：{path}")
        table_at = struct.unpack_from("<Q", head, 32)[0]
        entry_size, count = struct.unpack_from("<HH", head, 54)
        program = struct.Struct("<IIQQQQQQ")
        if entry_size != program.size or table_at + entry_size * count > path.stat().st_size:
            raise ValueError(f"动态库程序头无效：{path}")
        stream.seek(table_at)
        loads = []
        for _ in range(count):
            kind, _, offset, address, _, _, _, alignment = program.unpack(stream.read(entry_size))
            if kind == 1:
                if alignment < PAGE_BYTES or alignment & (alignment - 1) or (offset - address) % PAGE_BYTES:
                    raise ValueError(f"动态库 LOAD 段不兼容 16 KB 页：{path}")
                loads.append(alignment)
        if not loads:
            raise ValueError(f"动态库缺少 LOAD 段：{path}")
        return min(loads)


def stage(args):
    # 清单按原字节装入 Assets，三份原生动态库摘要绑定到实际打包字节。
    manifest_data = (args.native / BUNDLE_NAME).read_bytes()
    manifest = json.loads(manifest_data)
    if manifest["manifestVersion"] != "gg-native-runtime-bundle-2" or manifest["platform"] != "android-arm64-v8a":
        raise ValueError("原生清单版本或平台不符")
    entries = manifest["libraries"]
    indexed = {entry["id"]: entry for entry in entries}
    if len(indexed) != len(entries) or set(indexed) != set(LIBRARIES):
        raise ValueError("原生清单必须恰含 Core、Artifact 和 SQLite 各一份")
    if manifest["coreProtocolManifest"]["coreLibrarySha256"] != indexed["CORE"]["sha256"]:
        raise ValueError("Core 协议清单和 Core 库摘要不一致")
    if args.rust.name != RUST_NAME or args.libcxx.name != LIBCXX_NAME:
        raise ValueError("Rust 入口或 C++ 运行库名称不符")
    sources = {name: (args.native / name, indexed[key]) for key, name in LIBRARIES.items()}
    sources[RUST_NAME] = (args.rust, None)
    sources[LIBCXX_NAME] = (args.libcxx, None)
    if bool(args.apk_export_generation) != bool(args.apk_assembler):
        raise ValueError("APK 导出代次与组装器必须同时提供")
    if args.apk_export_schema and (not args.apk_export_generation or not args.apk_export_schema.is_absolute()):
        raise ValueError("APK 安装 Schema 仅可与代次一起使用，且须为绝对路径")
    if args.apk_assembler:
        if not args.apk_assembler.is_absolute() or not args.apk_export_generation.is_absolute() or args.apk_assembler.name != ASSEMBLER_NAME:
            raise ValueError("APK 代次和组装器须使用绝对路径且组装器名称固定")
        sources[ASSEMBLER_NAME] = (args.apk_assembler, None)
    opencode_component = getattr(args, "opencode_component", None)
    opencode_sha = getattr(args, "opencode_installation_sha256", None)
    if bool(opencode_component) != bool(opencode_sha):
        raise ValueError("OpenCode 开发组件和独立安装行 SHA-256 须同时提供")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    if args.output.exists():
        raise FileExistsError(args.output)
    with tempfile.TemporaryDirectory(dir=args.output.parent) as temp:
        staging = Path(temp) / "stage"
        lib = staging / "jniLibs" / NDK_ABI
        assets = staging / "assets"
        lib.mkdir(parents=True)
        assets.mkdir()
        files = {}
        alignments = {}
        for name, (source, entry) in sources.items():
            if entry is not None and entry["relativeFile"] != name:
                raise ValueError(f"原生清单库名不符：{name}")
            copy = lib / name
            shutil.copyfile(source, copy)
            apk_name = f"{APK_ABI_PATH}/{name}"
            alignments[apk_name] = check_aarch64(copy)
            if name == ASSEMBLER_NAME:
                check_assembler_exports(copy)
            with copy.open("rb") as stream:
                info = digest(stream)
            if name == LIBCXX_NAME:
                check_libcxx_digest(info)
            if entry is not None and (info["sha256"] != entry["sha256"] or str(info["bytes"]) != entry["bytes"]):
                raise ValueError(f"原生组件与清单不符：{name}")
            files[apk_name] = info
        asset = assets / BUNDLE_NAME
        asset.write_bytes(manifest_data)
        with asset.open("rb") as stream:
            files[f"assets/{BUNDLE_NAME}"] = digest(stream)
        receipt = {"nativeBuildId": manifest["buildId"], "abi": NDK_ABI,
                   "minimumElfLoadAlignmentBytes": alignments, "files": files}
        if args.apk_export_generation:
            generated, dex = collect_apk_export(args.apk_export_generation, lib / ASSEMBLER_NAME, lib, staging, args.apk_export_schema)
            files.update(generated)
            receipt["editorDex"] = dex
        if opencode_component:
            from opencode_package_inputs import collect_component_with_profile, turn_installation

            policy = load_opencode_asset_policy()
            paths, component_files, profile = collect_component_with_profile(
                opencode_component, opencode_sha, policy, _unique_json, digest
            )
            for name, source in paths.items():
                dest = lib / source.name if name == OPENCODE_BUN_PATH else staging / name
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(source, dest)
                with dest.open("rb") as stream:
                    if digest(stream) != component_files[name]:
                        raise ValueError(f"OpenCode 暂存写入与验收原字节不符：{name}")
                if name == OPENCODE_BUN_PATH:
                    alignments[name] = check_aarch64(dest)
            files.update(component_files)
            receipt["opencodeInstallationSha256"] = opencode_sha
            receipt.update(profile)
            if profile["opencodeDrizzleProfile"] == "turn-dev":
                # 扩展由打包器生成，基础组件的固定文件集合和安装原件保持不变。
                extension = turn_installation(component_files[OPENCODE_BASE_INSTALLATION]["sha256"])
                target = staging / OPENCODE_TURN_INSTALLATION
                with target.open("xb") as output:
                    output.write(extension)
                if target.read_bytes() != extension:
                    raise ValueError("turn-dev 安装扩展暂存字节不符")
                files[OPENCODE_TURN_INSTALLATION] = {
                    "bytes": len(extension), "sha256": "sha256:" + hashlib.sha256(extension).hexdigest()
                }
        cli = getattr(args, "opencode_cli", None)
        if cli is not None:
            for name in CLI_FILES:
                src = cli / ("package/bin/opencode" if name == "libgg_oc.so" else name)
                if not src.is_file() or src.is_symlink():
                    raise ValueError("Android OpenCode 文件缺失")
                dest = lib / name
                shutil.copyfile(src, dest)
                with dest.open("rb") as stream:
                    files[f"{APK_ABI_PATH}/{name}"] = digest(stream)
            verify_cli_set(files)
        (staging / "staged-inputs.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        staging.rename(args.output)


def load_opencode_asset_policy():
    raw = OPENCODE_POLICY_PATH.read_bytes()
    if "sha256:" + hashlib.sha256(raw).hexdigest() != OPENCODE_POLICY_SHA256:
        raise ValueError("OpenCode 开发资产策略摘要不符")
    return _unique_json(raw)


def check_opencode_apk_assets(apk, expected):
    # 历史无组件构建要求整组缺席。按原成员名拒绝归一化前后的别名与特殊文件。
    turn_dev = expected.get("opencodeDrizzleProfile") == "turn-dev"
    if turn_dev and expected.get("opencodeWorkerClosureAccepted") is not False:
        raise ValueError("turn-dev APK 没有保持闭包未接收")
    if turn_dev != (OPENCODE_TURN_INSTALLATION in expected):
        raise ValueError("OpenCode 档位和暂存安装扩展不一致")
    if turn_dev and OPENCODE_BUN_PATH not in expected:
        raise ValueError("turn-dev 安装扩展缺少基础组件")
    expected_files = {name for name in expected if name.startswith(OPENCODE_ASSET_PREFIX)}
    if expected_files or OPENCODE_BUN_PATH in expected:
        policy = load_opencode_asset_policy()
        if expected_files != {entry["logicalName"] for entry in policy["files"]}:
            raise ValueError("OpenCode 暂存资产不符合开发资产固定集合")
        for entry in [policy["requiredNative"], *policy["pinnedFiles"]]:
            if turn_dev and entry["logicalName"] in ("assets/opencode/bootstrap.cjs", "assets/opencode/native-load.json"):
                continue
            if expected.get(entry["logicalName"]) != {"bytes": entry["bytes"], "sha256": entry["sha256"]}:
                raise ValueError(f"OpenCode 暂存摘要与固定材料不符：{entry['logicalName']}")
    if turn_dev:
        from opencode_package_inputs import turn_installation

        # 从基础安装的独立字节身份重建，不能仅凭 APK 或暂存文件自报的扩展摘要放行。
        base = expected[OPENCODE_BASE_INSTALLATION]
        if not isinstance(base, dict) or not isinstance(base.get("sha256"), str):
            raise ValueError("turn-dev 暂存基础安装行缺少原字节摘要")
        extension = turn_installation(base["sha256"])
        if expected[OPENCODE_TURN_INSTALLATION] != {
            "bytes": len(extension), "sha256": "sha256:" + hashlib.sha256(extension).hexdigest()
        }:
            raise ValueError("turn-dev 暂存安装扩展与冻结合同或基础安装行不一致")
    expected_dirs = {
        f"{parent.as_posix()}/"
        for name in expected_files for parent in Path(name).parents
        if parent.as_posix().startswith(OPENCODE_ASSET_PREFIX.rstrip("/"))
    }
    seen = set()
    found = set()
    for member in apk.infolist():
        name = member.orig_filename
        # ZipInfo.filename 会在 NUL 处截断，先按可见前缀归类，再用完整原名拒绝别名。
        lower = name.partition("\0")[0].replace("\\", "/").casefold()
        normalized = posixpath.normpath("/" + lower.lstrip("/")).lstrip("/")
        kind = stat.S_IFMT(member.external_attr >> 16) if member.create_system == 3 else 0
        # 独立命名空间只允许模型档的一份普通文件，包括旧档在内都拒绝别名、子项和附加材料。
        if lower.startswith(OPENCODE_TURN_PREFIX) or normalized.startswith(OPENCODE_TURN_PREFIX):
            if (not turn_dev or name != OPENCODE_TURN_INSTALLATION or member.filename != name
                    or name in seen or kind not in (0, stat.S_IFREG) or member.is_dir()):
                raise ValueError("APK 含未登记、重复或路径无效的 OpenCode 安装扩展")
            if member.file_size != len(extension) or apk.read(member) != extension:
                raise ValueError("APK turn-dev 安装扩展原字节不符")
            seen.add(name)
            continue
        if normalized == OPENCODE_BUN_PATH:
            if (name != OPENCODE_BUN_PATH or name in seen or name not in expected
                    or kind not in (0, stat.S_IFREG)):
                raise ValueError("APK OpenCode 原生运行物路径或类型无效")
            seen.add(name)
            continue
        root = OPENCODE_ASSET_PREFIX.rstrip("/")
        if not (lower == root or lower.startswith(OPENCODE_ASSET_PREFIX)
                or normalized == root or normalized.startswith(OPENCODE_ASSET_PREFIX)):
            continue
        if (member.filename != name or name in seen
                or kind not in (0, stat.S_IFDIR if member.is_dir() else stat.S_IFREG)):
            raise ValueError("APK OpenCode 成员重复、含无效路径或为特殊文件")
        seen.add(name)
        if member.is_dir():
            if name not in expected_dirs or member.file_size != 0:
                raise ValueError("APK OpenCode 目录不在允许集合中")
        elif name not in expected_files:
            raise ValueError(f"APK 含未登记的 OpenCode 资产：{name}")
        else:
            found.add(name)
    if turn_dev and OPENCODE_TURN_INSTALLATION not in seen:
        raise ValueError("APK 缺少 turn-dev 安装扩展")
    if found != expected_files:
        raise ValueError("APK 缺少登记的 OpenCode 资产")
    if OPENCODE_BUN_PATH in expected and OPENCODE_BUN_PATH not in seen:
        raise ValueError("APK 缺少登记的 OpenCode 原生运行物")


# 固定原版 OpenCode 1.17.13 和同架构运行库，不改 ELF，也不复制配置或用户凭据。
# 来源 npm opencode-linux-arm64-musl、Alpine 3.22 main aarch64。
CLI_FILES = {
    "libgg_oc.so": "342e62078d200df2f055ac2fd21f792ef320d26c1cc725b02c4966003ca3ad25",
    "libgg_musl.so": "42fb025bc758b76e60e7b3b0fcdcfab93b6ba1694b363244c2e8e6f51847e28c",
    "libgg_libgcc.so": "2d945d6ce360769b41fbffc652c2440014bbd69416f13fe206fbac19d32c9431",
    "libgg_libstdcpp.so": "85f2cd6db79578ab58be4d12b7df7482ebc003a37496c7544956d9157f8a2b3f",
}


def verify_cli_set(files):
    expected = {f"{APK_ABI_PATH}/{name}": "sha256:" + sha for name, sha in CLI_FILES.items()}
    if any(name in files for name in expected):
        if OPENCODE_BUN_PATH not in files or any(files.get(name, {}).get("sha256") != sha for name, sha in expected.items()):
            raise ValueError("Android OpenCode 缺件或与官方运行文件不符")


def read_apk(args):
    # 读回五份库和清单，防止 AGP 默认 strip 或依赖引入额外 ABI。
    receipt = _unique_json((args.stage / "staged-inputs.json").read_bytes())
    expected = receipt["files"]
    verify_cli_set(expected)
    check_libcxx_digest(expected[f"{APK_ABI_PATH}/{LIBCXX_NAME}"])
    with ZipFile(args.apk) as apk:
        check_opencode_apk_assets(apk, {**expected,
            "opencodeDrizzleProfile": receipt.get("opencodeDrizzleProfile"),
            "opencodeWorkerClosureAccepted": receipt.get("opencodeWorkerClosureAccepted")})
        names = apk.namelist()
        libraries = [name for name in names if name.startswith("lib/") and name.endswith(".so")]
        expected_libs = {path for path in expected if path.startswith("lib/")}
        if len(libraries) != len(expected_libs) or set(libraries) != expected_libs:
            raise ValueError(f"APK 公布的原生库不符：{libraries}")
        for name, info in expected.items():
            if names.count(name) != 1:
                raise ValueError(f"APK 条目缺失或重复：{name}")
            with apk.open(name) as stream:
                if digest(stream) != info:
                    raise ValueError(f"APK 条目与验证输入不符：{name}")
        if OPENCODE_BUN_PATH in expected:
            from opencode_package_inputs import collect_component_with_profile

            opencode_sha = receipt.get("opencodeInstallationSha256")
            if not opencode_sha:
                raise ValueError("OpenCode APK 缺独立安装行 SHA-256")
            with tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                for name in expected:
                    if name == OPENCODE_BUN_PATH or name.startswith(OPENCODE_ASSET_PREFIX):
                        target = root / name
                        target.parent.mkdir(parents=True, exist_ok=True)
                        with apk.open(name) as source, target.open("xb") as output:
                            shutil.copyfileobj(source, output)
                _, _, profile = collect_component_with_profile(
                    root, opencode_sha, load_opencode_asset_policy(), _unique_json, digest
                )
                # 重验 APK 内的实际回执，禁止通过同时改档位和文件清单来移除或注入扩展。
                if any(receipt.get(key) != value for key, value in profile.items()):
                    raise ValueError("APK OpenCode 组件回执与暂存档位不符")
                check_aarch64(root / OPENCODE_BUN_PATH)
        if "editorDex" in receipt:
            expected_assets = {name for name in expected if name.startswith("assets/apk-export/")}
            observed_assets = [name for name in names if name.startswith("assets/apk-export/") and not name.endswith("/")]
            if len(observed_assets) != len(expected_assets) or set(observed_assets) != expected_assets:
                raise ValueError("APK 安装代次资产闭包不符")
            dex_names = [name for name in names if re.fullmatch(r"classes(?:[2-9]|[1-9][0-9]+)?\.dex", name)]
            if len(dex_names) != len(receipt["editorDex"]) or set(dex_names) != set(receipt["editorDex"]):
                raise ValueError("APK 编辑器 DEX 闭包不符")
            for name, info in receipt["editorDex"].items():
                with apk.open(name) as stream:
                    if digest(stream) != info:
                        raise ValueError(f"APK 编辑器 DEX 不符：{name}")
            # 从 APK 原件重读组装器，再检查真实 ELF 与导出。
            with tempfile.TemporaryDirectory() as temporary:
                extracted = Path(temporary) / ASSEMBLER_NAME
                with apk.open(f"{APK_ABI_PATH}/{ASSEMBLER_NAME}") as source, extracted.open("xb") as output:
                    shutil.copyfileobj(source, output)
                check_aarch64(extracted)
                check_assembler_exports(extracted)
    with args.apk.open("rb") as stream:
        receipt["apk"] = {"path": str(args.apk.resolve()), **digest(stream)}
    print(json.dumps(receipt, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    stage_parser = commands.add_parser("stage")
    for key in ("native", "rust", "libcxx", "output"):
        stage_parser.add_argument(f"--{key}", required=True, type=Path)
    stage_parser.add_argument("--apk-export-generation", type=Path)
    stage_parser.add_argument("--apk-assembler", type=Path)
    stage_parser.add_argument("--apk-export-schema", type=Path)
    stage_parser.add_argument("--opencode-cli", type=Path)
    stage_parser.add_argument("--opencode-component", type=Path)
    stage_parser.add_argument("--opencode-installation-sha256")
    stage_parser.set_defaults(run=stage)
    verify_parser = commands.add_parser("verify")
    for key in ("apk", "stage"):
        verify_parser.add_argument(f"--{key}", required=True, type=Path)
    verify_parser.set_defaults(run=read_apk)
    args = parser.parse_args()
    try:
        args.run(args)
    except (OSError, ValueError, KeyError) as error:
        parser.exit(1, str(error) + "\n")


if __name__ == "__main__":
    main()
