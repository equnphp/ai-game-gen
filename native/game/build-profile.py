"""从锁定的 Emscripten 工具与源码闭包生成游戏运行时构建身份。"""

import argparse
import hashlib
import json
from pathlib import Path
import re


VERSION = "6.0.13"
COMMIT = "e13ee988ce3d87a738dd8f3661d02223308c412a"
MAX_SAFE_INTEGER = 9007199254740991
TOOLS = ("emcc", "clang", "wasm_opt")


def digest(data):
    return hashlib.sha256(data).hexdigest()


def key_order(key):
    # 沿用原 JSON.stringify 的属性顺序：数组索引键优先，其余按 UTF-16 排序。
    if re.fullmatch(r"0|[1-9][0-9]{0,9}", key) and int(key) < 4294967295:
        return (0, int(key))
    return (1, key.encode("utf-16-be"))


def canonical(value):
    if isinstance(value, dict):
        return {key: canonical(value[key]) for key in sorted(value, key=key_order)}
    if isinstance(value, list):
        return [canonical(item) for item in value]
    if type(value) in (int, float):
        # 已绑定的构建清单使用安全整数；整数值在旧 JavaScript 序列化中没有小数后缀。
        if not (abs(value) <= MAX_SAFE_INTEGER and int(value) == value):
            raise ValueError("Unexpected number in a runtime build identity")
        return int(value)
    return value


def locked_profile(profile_path, lock_path, reports_path):
    lock = json.loads(lock_path.read_bytes().decode("utf-8"))
    archives = lock["archives"]
    if lock["version"] != VERSION or lock["commit"] != COMMIT or not archives:
        raise ValueError("Toolchain acquisition missing")
    archive_hashes = {}
    for archive in archives:
        length = archive["bytes"]
        checksum = archive["sha256"]
        if (type(length) not in (int, float) or not 0 < length <= MAX_SAFE_INTEGER
                or int(length) != length or not re.fullmatch(r"[0-9a-f]{64}", checksum)):
            raise ValueError("Toolchain acquisition missing")
        archive_hashes[archive["file"]] = {"bytes": int(length), "sha256": checksum}

    reports = {}
    for tool in TOOLS:
        raw = (reports_path / f"{tool}-report.txt").read_bytes().decode("utf-8").replace("\r\n", "\n")
        if any(token not in raw for token in re.split(r"\s+", lock["tools"][tool])):
            raise ValueError(f"Tool report mismatch: {tool}")
        # 已取得的工具报告进入身份，机器相关的安装路径不进入。
        reports[tool] = re.sub(r"^InstalledDir:.*\n?", "", raw, flags=re.MULTILINE).strip()

    profile = json.loads(profile_path.read_bytes().decode("utf-8"))
    profile["emscripten"].update(
        archiveHashes=archive_hashes, archiveHashState="recorded_actual_acquisition", toolReports=reports
    )
    profile.pop("execution_status", None)
    profile.pop("compatibility_verified", None)
    return profile


def input_hashes(root):
    files = {
        "game/CMakeLists.txt", "game/abi.cpp", "game/identity.cpp", "game/identity.hpp",
        "game/game_runtime_v1_1.h", "game/host-library.js", "game/factory-wrapper.cjs",
        "game/build-profile.py", "game/wrap-runtime.py", "game/game-exports-1.1.json",
        "cmake/Dependencies.cmake", "cmake/RuntimeLibraries.cmake", "cmake/runtime-contracts.hpp.in",
        "cmake/game-build.hpp.in", "cmake/gg_mbedtls_config.h", "core/schema/value.cpp",
        "core/schema/value.hpp", "core/schema/validator.cpp", "third_party/json/nlohmann/json.hpp",
    }
    for name in ("math2d", "input", "catalog", "ir", "vm", "world", "camera", "runner", "resource", "port",
                 "touch", "sprite_binding", "sprite_frame"):
        files.update((f"engine/{name}.cpp", f"engine/{name}.hpp"))
    for name in (
        "node-runtime-projection.json", "ir1.3.schema.json", "runtime-bundle-1.1.schema.json", "runtime-bundle-1.2.schema.json",
        "node-catalog.json", "ir1_2.schema.json", "runtime_bundle.schema.json", "runtime_resources.schema.json",
        "runtime_port_1_0.schema.json", "runtime_port_1_1.schema.json",
    ):
        files.add(f"engine/{name}")
    for name in (
        "sha256.c", "platform_util.c", "aes.c", "ctr_drbg.c", "common.h", "alignment.h",
        "constant_time_internal.h", "ctr.h",
    ):
        files.add(f"third_party/mbedtls/library/{name}")
    for namespace in ("mbedtls", "psa"):
        directory = f"third_party/mbedtls/include/{namespace}"
        for entry in (root / directory).iterdir():
            if entry.name.endswith(".h"):
                files.add(f"{directory}/{entry.name}")
    return {name: digest((root / name).read_bytes()) for name in sorted(files)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native_root", type=Path)
    parser.add_argument("profile", type=Path)
    parser.add_argument("lock", type=Path)
    parser.add_argument("variant", choices=("development", "release"))
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    profile = locked_profile(args.profile, args.lock, args.output.parent)
    identity = canonical({
        "schema": "gg-runtime-build-inputs-1",
        "profile": profile,
        "variant": args.variant,
        "inputs": input_hashes(args.native_root),
    })
    profile_hash = digest(json.dumps(identity, ensure_ascii=False, separators=(",", ":")).encode("utf-8"))
    inventory = {
        "profileId": profile["profileId"],
        "profileHash": f"sha256:{profile_hash}",
        "runtimeBuild": f"gg-game-abi1.1-{profile_hash[:16]}",
        "identity": identity,
        "compatibility_verified": False,
        "execution_status": "not_run",
    }
    args.output.write_bytes((json.dumps(inventory, ensure_ascii=False, indent=2) + "\n").encode("utf-8"))


if __name__ == "__main__":
    main()
