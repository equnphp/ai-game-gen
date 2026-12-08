"""从锁定的 Emscripten 工具与源码闭包生成游戏运行时构建身份。"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re


VERSION = "6.0.13"
COMMIT = "e13ee988ce3d87a738dd8f3661d02223308c412a"
MAX_SAFE_INTEGER = 9007199254740991
TOOLS = ("emcc", "clang", "wasm_opt")
PNG_PROFILE = "gg-wasm32-graph1-sprite-png-dev-1"
WEBAUDIO_PROFILE = "gg-wasm32-graph1-webaudio-pcm-dev-1"
APK_TOUCH_PROFILE = "gg-wasm32-apk-main-touch-dev-1"
PNG_SOURCE_INPUTS = (
    "artifact/h5/sprite-host.template", "artifact/h5/quad80-png.template",
    "artifact/image_cooker/Cargo.toml", "artifact/image_cooker/Cargo.lock",
    "artifact/image_cooker/src/lib.rs", "artifact/image_cooker/src/main.rs",
    "artifact/image_cooker/src/output.rs", "game/wasm-toolchain-profile.png-dev.json",
)
PNG_SYSTEM_LIBRARIES = (
    "GL-getprocaddr", "al", "html5", "stubs-debug", "noexit", "c-debug", "emmalloc-debug",
    "clang_rt.builtins", "c++-debug", "c++abi-debug", "sockets",
)
# 以冻结 SDK 该档实际链接的归档名登记，保留链接顺序。
WEBAUDIO_SYSTEM_LIBRARIES = (
    "libGL-getprocaddr.a", "libal.a", "libhtml5.a", "libstubs-debug.a", "libnoexit.a",
    "libc-debug.a", "libemmalloc-debug.a", "libclang_rt.builtins.a",
    "libc++-debug.a", "libc++abi-debug.a", "libsockets.a",
)
# WebAudio 开发档自己的源码闭包：正式适配器、启动脚本、胶水库与冻结档，不再借用 PNG 模板。
WEBAUDIO_RULESET = "artifact/h5/webaudio-ruleset.preimage.json"
WEBAUDIO_JS_POLICY = "artifact/h5/webaudio-javascript-policy.json"
WEBAUDIO_HOST_INPUTS = (
    "game/host-library.js", "game/wrap-runtime.py", "game/webaudio-host/webaudio-host.core.js",
    "artifact/h5/webaudio-host.template/index.template.html",
    "artifact/h5/webaudio-host.template/game-config.schema.json",
    "artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
    WEBAUDIO_RULESET, WEBAUDIO_JS_POLICY,
)
# APK 主触点开发档以 PNG 开发档为编译基础：共用 Quad80 呈现器与 PNG cooker，另带触控页面材料；
# 页面启动脚本由 compose_bootstrap.py 从共用呈现器与启动逻辑拼成，三者一并进入预像。
APK_TOUCH_HOST_INPUTS = (
    "artifact/apk_touch_host.template/index.template.html",
    "artifact/apk_touch_host.template/apk-main-touch-game-config.template.json",
    "artifact/apk_touch_host.template/apk-player-bootstrap.body.js",
    "artifact/apk_touch_host.template/apk-player-bootstrap.js",
    "artifact/apk_touch_host.template/apk-touch-host.js",
    "artifact/apk_touch_host.template/compose_bootstrap.py",
    "artifact/h5/touch-host.template/touch-host.core.js",
    "artifact/h5/quad80-png.template",
    "game/apk-host-library.js",
    "game/wasm-toolchain-profile.apk-main-touch-dev.json",
)
# 触控预像 hostInputs 的角色名按架构 wasm-build-binding.json 固定，值取仓库内真实文件。
APK_TOUCH_HOST_ROLES = {
    "indexTemplate": "artifact/apk_touch_host.template/index.template.html",
    "configTemplate": "artifact/apk_touch_host.template/apk-main-touch-game-config.template.json",
    "bootstrap": "artifact/apk_touch_host.template/apk-player-bootstrap.js",
    "touchCore": "artifact/h5/touch-host.template/touch-host.core.js",
    "touchHost": "artifact/apk_touch_host.template/apk-touch-host.js",
    "exportList": "game/game-exports-1.1.json",
    "gameAbiHeader": "game/game_runtime_v1_1.h",
    "hostLibrary": "game/apk-host-library.js",
    "runtimeWrapper": "game/wrap-runtime.py",
}
# 规则预像与材料策略属于架构交接，不在 native/ 内；缺失即无法核对声明摘要，构建拒绝。
APK_TOUCH_CONTRACT_DIR = "architecture/full-local-v1/packages/android-apk-main-touch-host.1"
WEBAUDIO_SOURCE_INPUTS = (
    "game/wasm-toolchain-profile.webaudio-dev.json", "engine/animation-plan.schema.json",
    "engine/animation-track-registry.json", *WEBAUDIO_HOST_INPUTS,
)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def file_identity(path):
    with path.open("rb") as handle:
        count = path.stat().st_size
        return {"bytes": count, "sha256": hashlib.file_digest(handle, "sha256").hexdigest()}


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


def input_hashes(root, visible_png=False, audio_pcm=False, apk_touch=False):
    files = {
        "game/CMakeLists.txt", "game/abi.cpp", "game/identity.cpp", "game/identity.hpp",
        "game/game_runtime_v1_1.h", "game/host-library.js", "game/factory-wrapper.cjs",
        "game/build-profile.py", "game/wrap-runtime.py", "game/game-exports-1.1.json",
        "cmake/Dependencies.cmake", "cmake/RuntimeLibraries.cmake", "cmake/runtime-contracts.hpp.in",
        "cmake/game-build.hpp.in", "cmake/gg_mbedtls_config.h", "core/schema/value.cpp",
        "core/schema/value.hpp", "core/schema/validator.cpp", "third_party/json/nlohmann/json.hpp",
    }
    for name in ("math2d", "input", "catalog", "ir", "vm", "world", "camera", "runner", "resource", "port",
                 "touch", "sprite_binding", "sprite_frame", "sprite_host"):
        files.update((f"engine/{name}.cpp", f"engine/{name}.hpp"))
    # 整段 PCM 开发档的音频链路（loader/port/AUDIO_PLAY/音源）编入 WASM，一并进入预像。
    if audio_pcm:
        for name in ("audio_pcm", "audio_voices", "audio_wav"):
            files.update((f"engine/{name}.cpp", f"engine/{name}.hpp"))
    for name in (
        "node-runtime-projection.json", "ir1.3.schema.json", "runtime-bundle-1.1.schema.json", "runtime-bundle-1.2.schema.json",
        "node-catalog.json", "ir1_2.schema.json", "runtime_bundle.schema.json", "runtime_resources.schema.json",
        "runtime_port_1_0.schema.json", "runtime_port_1_1.schema.json", "sprite-host.schema.json",
        "audio-host.schema.json",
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
    if apk_touch:
        files.remove("game/factory-wrapper.cjs")
        files.update(APK_TOUCH_HOST_INPUTS)
        files.update(name for name in PNG_SOURCE_INPUTS if name.startswith("artifact/image_cooker/"))
    elif visible_png:
        files.update(PNG_SOURCE_INPUTS)
    if audio_pcm:
        files.remove("game/factory-wrapper.cjs")
        files.update(WEBAUDIO_SOURCE_INPUTS)
    return {name: digest((root / name).read_bytes()) for name in sorted(files)}


def png_build_inputs(args, profile, profile_define="GG_GAME_VISIBLE_PNG=1"):
    # 路径只定位本机真实输入，身份只写按角色登记的长度和摘要。
    roles = ("png_cooker", "archives", "emcc", "emcxx", "archiver", "ranlib", "cmake", "ninja", "python", "node")
    if args.variant != "development" or any(getattr(args, role) is None for role in roles):
        raise ValueError("PNG development inputs missing")
    archives = profile["emscripten"]["archiveHashes"]
    for filename, record in archives.items():
        if Path(filename).name != filename or file_identity(args.archives / filename) != record:
            raise ValueError(f"SDK archive identity mismatch: {filename}")
    emscripten = args.emcc.parent
    sdk_bin = emscripten.parent / "bin"
    sdk_root = emscripten.parent.parent
    suffix = args.emcc.suffix
    config = sdk_root / ".emscripten"
    selected_config = os.environ.get("EM_CONFIG")
    if (not selected_config or Path(selected_config).resolve() != config.resolve()
            or os.environ.get("EM_FROZEN_CACHE") != "1"
            or any(os.environ.get(var) for var in ("EM_CACHE", "EMCC_CFLAGS", "EM_COMPILER_WRAPPER", "EM_LLVM_ROOT"))):
        raise ValueError("PNG build requires the SDK configuration and unmodified frozen cache")
    files = {role: getattr(args, role) for role in roles if role not in {"archives", "png_cooker"}}
    files.update({
        "clang": sdk_bin / f"clang{suffix}", "wasmLd": sdk_bin / f"wasm-ld{suffix}",
        "wasmOpt": sdk_bin / f"wasm-opt{suffix}",
        "emscriptenDriver": emscripten / "emcc.py", "emscriptenLinker": emscripten / "tools/link.py",
        "emscriptenConfig": config,
        "llvmAr": sdk_bin / f"llvm-ar{suffix}", "llvmRanlib": sdk_bin / f"llvm-ranlib{suffix}",
        "llvmObjcopy": sdk_bin / f"llvm-objcopy{suffix}", "clangScanDeps": sdk_bin / f"clang-scan-deps{suffix}",
        "wasmFinalize": sdk_bin / f"wasm-emscripten-finalize{suffix}",
    })
    syslib = emscripten / "cache/sysroot/lib/wasm32-emscripten"
    libraries = [f"lib{name}.a" for name in PNG_SYSTEM_LIBRARIES]
    return {
        "cooker": file_identity(args.png_cooker),
        "tools": {role: file_identity(path) for role, path in files.items()},
        "systemLibraries": [{"name": name, **file_identity(syslib / name)} for name in libraries],
        "buildConfiguration": {"cMakeBuildType": "", "generator": "Ninja", "profileDefine": profile_define},
    }


def webaudio_build_inputs(args, profile):
    # 路径只定位本机真实输入，身份只写按角色登记的长度和摘要；预像不含自身或最终摘要。
    roles = ("wav_cooker", "archives", "emcc", "emcxx", "archiver", "ranlib", "cmake", "ninja", "python", "node")
    if args.variant != "development" or any(getattr(args, role) is None for role in roles):
        raise ValueError("WebAudio development inputs missing")
    archives = profile["emscripten"]["archiveHashes"]
    for filename, record in archives.items():
        if Path(filename).name != filename or file_identity(args.archives / filename) != record:
            raise ValueError(f"SDK archive identity mismatch: {filename}")
    emscripten = args.emcc.parent
    sdk_bin = emscripten.parent / "bin"
    sdk_root = emscripten.parent.parent
    suffix = args.emcc.suffix
    config = sdk_root / ".emscripten"
    selected_config = os.environ.get("EM_CONFIG")
    if (not selected_config or Path(selected_config).resolve() != config.resolve()
            or os.environ.get("EM_FROZEN_CACHE") != "1"
            or any(os.environ.get(var) for var in ("EM_CACHE", "EMCC_CFLAGS", "EM_COMPILER_WRAPPER", "EM_LLVM_ROOT"))):
        raise ValueError("WebAudio build requires the SDK configuration and unmodified frozen cache")
    files = {role: getattr(args, role) for role in roles if role not in {"archives", "wav_cooker"}}
    files.update({
        "clang": sdk_bin / f"clang{suffix}", "wasmLd": sdk_bin / f"wasm-ld{suffix}",
        "wasmOpt": sdk_bin / f"wasm-opt{suffix}",
        "emscriptenDriver": emscripten / "emcc.py", "emscriptenLinker": emscripten / "tools/link.py",
        "emscriptenConfig": config,
        "llvmAr": sdk_bin / f"llvm-ar{suffix}", "llvmRanlib": sdk_bin / f"llvm-ranlib{suffix}",
        "llvmObjcopy": sdk_bin / f"llvm-objcopy{suffix}", "clangScanDeps": sdk_bin / f"clang-scan-deps{suffix}",
        "wasmFinalize": sdk_bin / f"wasm-emscripten-finalize{suffix}",
    })
    syslib = emscripten / "cache/sysroot/lib/wasm32-emscripten"
    host_inputs = {name: file_identity(args.native_root / name) for name in WEBAUDIO_HOST_INPUTS}
    declared = profile["visibleWebAudioDevelopment"]
    for name, field in ((WEBAUDIO_RULESET, "targetRulesetHash"), (WEBAUDIO_JS_POLICY, "playerJavascriptPolicyHash")):
        if declared[field] != "sha256:" + host_inputs[name]["sha256"]:
            raise ValueError(f"WebAudio frozen input identity mismatch: {name}")
    return {
        "wavCooker": file_identity(args.wav_cooker),
        "toolFiles": {role: file_identity(path) for role, path in files.items()},
        # 系统库按 sysroot 的真实归档名登记（lib<name>.a），与 PNG 档同一口径。
        "systemLibraries": [{"name": name, **file_identity(syslib / name)} for name in WEBAUDIO_SYSTEM_LIBRARIES],
        "hostInputs": host_inputs,
        "buildConfiguration": {"generator": "Ninja", "cMakeBuildType": "",
            "profileDefine": "GG_GAME_WEBAUDIO_PCM=1", "toolchain": "pinned wasm32 single-threaded"},
    }


def touch_build_inputs(args, profile):
    # APK 主触点档的私有输入闭包：实际工具文件、按链接顺序登记的 sysroot 归档、页面材料、
    # 规则/材料策略原字节与有效编译链接配置；预像不含最终 JS/WASM、pair、运行配置或安装绑定。
    roles = ("png_cooker", "archives", "emcc", "emcxx", "archiver", "ranlib", "cmake", "ninja", "python", "node")
    if args.variant != "development" or any(getattr(args, role) is None for role in roles):
        raise ValueError("APK touch development inputs missing")
    archives = profile["emscripten"]["archiveHashes"]
    for filename, record in archives.items():
        if Path(filename).name != filename or file_identity(args.archives / filename) != record:
            raise ValueError(f"SDK archive identity mismatch: {filename}")
    emscripten = args.emcc.parent
    sdk_bin = emscripten.parent / "bin"
    sdk_root = emscripten.parent.parent
    suffix = args.emcc.suffix
    config = sdk_root / ".emscripten"
    selected_config = os.environ.get("EM_CONFIG")
    if (not selected_config or Path(selected_config).resolve() != config.resolve()
            or os.environ.get("EM_FROZEN_CACHE") != "1"
            or any(os.environ.get(var) for var in ("EM_CACHE", "EMCC_CFLAGS", "EM_COMPILER_WRAPPER", "EM_LLVM_ROOT"))):
        raise ValueError("APK touch build requires the SDK configuration and unmodified frozen cache")
    files = {role: getattr(args, role) for role in ("emcc", "emcxx", "archiver", "ranlib", "cmake", "ninja", "python", "node")}
    files.update({
        "clang": sdk_bin / f"clang{suffix}", "wasmLd": sdk_bin / f"wasm-ld{suffix}",
        "wasmOpt": sdk_bin / f"wasm-opt{suffix}",
        "emscriptenDriver": emscripten / "emcc.py", "emscriptenLinker": emscripten / "tools/link.py",
        "emscriptenConfig": config,
        "llvmAr": sdk_bin / f"llvm-ar{suffix}", "llvmRanlib": sdk_bin / f"llvm-ranlib{suffix}",
        "llvmObjcopy": sdk_bin / f"llvm-objcopy{suffix}", "clangScanDeps": sdk_bin / f"clang-scan-deps{suffix}",
        "wasmFinalize": sdk_bin / f"wasm-emscripten-finalize{suffix}",
    })
    syslib = emscripten / "cache/sysroot/lib/wasm32-emscripten"
    host_inputs = {name: file_identity(args.native_root / path) for name, path in APK_TOUCH_HOST_ROLES.items()}
    declared = profile["visibleApkMainTouchDevelopment"]
    repo = args.native_root.resolve().parent
    for name, field in (("apk-main-touch-ruleset.preimage.json", "targetRulesetHash"),
                        ("material-policy.json", "materialPolicyHash")):
        actual = file_identity(repo / APK_TOUCH_CONTRACT_DIR / name)
        if declared[field] != "sha256:" + actual["sha256"]:
            raise ValueError(f"APK touch contract identity mismatch: {name}")
    variant = profile["variants"][args.variant]
    return {
        "targetRulesetHash": declared["targetRulesetHash"],
        "materialPolicyHash": declared["materialPolicyHash"],
        "toolFiles": {role: file_identity(path) for role, path in files.items()},
        "systemLibraries": [{"name": name, **file_identity(syslib / name)} for name in WEBAUDIO_SYSTEM_LIBRARIES],
        "hostInputs": host_inputs,
        "buildConfiguration": {"generator": "Ninja", "cMakeBuildType": "",
            "profileDefine": "GG_GAME_APK_MAIN_TOUCH=1", "toolchain": "pinned wasm32 single-threaded",
            "wrapper": "factory-only",
            "compileFlags": profile["compileFlags"] + [f for f in variant if f.startswith(("-O", "-g"))],
            "linkFlags": profile["linkFlags"] + list(variant) + ["--js-library=game/apk-host-library.js"]},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native_root", type=Path)
    parser.add_argument("profile", type=Path)
    parser.add_argument("lock", type=Path)
    parser.add_argument("variant", choices=("development", "release"))
    parser.add_argument("output", type=Path)
    for role in ("png-cooker", "wav-cooker", "archives", "emcc", "emcxx", "archiver", "ranlib", "cmake", "ninja", "python", "node"):
        parser.add_argument(f"--{role}", type=Path)
    args = parser.parse_args()
    profile = locked_profile(args.profile, args.lock, args.output.parent)
    visible_png = profile["profileId"] == PNG_PROFILE
    audio_pcm = profile["profileId"] == WEBAUDIO_PROFILE
    apk_touch = profile["profileId"] == APK_TOUCH_PROFILE
    source_identity = {
        "schema": "gg-runtime-build-inputs-1",
        "profile": profile,
        "variant": args.variant,
        "inputs": input_hashes(args.native_root, visible_png, audio_pcm, apk_touch),
    }
    if apk_touch:
        source_identity["pngDevelopmentInputs"] = png_build_inputs(args, profile, "GG_GAME_APK_MAIN_TOUCH=1")
        source_identity["touchDevelopmentInputs"] = touch_build_inputs(args, profile)
    elif visible_png:
        source_identity["pngDevelopmentInputs"] = png_build_inputs(args, profile)
    if audio_pcm:
        source_identity["audioDevelopmentInputs"] = webaudio_build_inputs(args, profile)
    identity = canonical(source_identity)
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
