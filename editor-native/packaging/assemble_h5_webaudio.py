"""使用同次受控构建及真实材料组装 Windows x64 WebAudio /5 私有安装。"""

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT / "native" / "tools" / "h5"))
import package as h5
import build_native_installation as native_build

PROFILE = "gg-wasm32-graph1-webaudio-pcm-dev-1"
ROUTE = "sha256:6d77859a94e1a37096e17dd868fc8468dce5583ff21c205db64c8ebe5ea316e8"
RULESET = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074"
POLICY = "sha256:51c6b009b9303bfc34a15ba0096baad020332626f43089515fc2221f282bd834"
NATIVE_H5 = ROOT / "native/artifact/h5"
ENTRY = "bin/gg-h5-packager.exe"
COOKER = "tools/wav-cooker.exe"
REGISTRY = "provenance/webaudio-compile-profile.json"
ACTION = [ENTRY, "--pack-h5-webaudio-v1", "--installation", "${installation}",
          "--artifact", "${artifact}", "--compile-proof", "${compileProof}",
          "--prepare-reply", "${prepareReply}", "--execute-reply", "${executeReply}",
          "--output", "${output}"]
# 固定的安装路径和构建收据逻辑路径；notice index 由实际文本派生。
PLAYER_MATERIALS = (
    ("runtime/game-runtime.js", "runtime/game-runtime.js"),
    ("tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js", "artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js"),
    ("tool/game/webaudio-host/webaudio-host.core.js", "game/webaudio-host/webaudio-host.core.js"),
    ("tool/artifact/h5/webaudio-host.template/index.template.html", "artifact/h5/webaudio-host.template/index.template.html"),
    ("tool/artifact/h5/webaudio-host.template/game-config.schema.json", "artifact/h5/webaudio-host.template/game-config.schema.json"),
    ("runtime/game-runtime.wasm", "runtime/game-runtime.wasm"),
    ("runtime/game-runtime.pair.json", "runtime/game-runtime.pair.json"),
    ("runtime/generated/runtime-inventory.json", "runtime/runtime-inventory.json"),
    ("provenance/player-javascript-policy.json", "provenance/player-javascript-policy.json"),
)


def check_native(root, runtime):
    """冻结已选原生代次并核对编译器及 WebAudio 运行档的真实字节。"""
    active_raw = h5.read_under(root, "active-component.json", h5.MIB)
    active = h5.strict_json(active_raw)
    parts, records, installation = h5.read_installed_component(root)
    h5.require(h5.read_under(root, "active-component.json", h5.MIB) == active_raw,
               "原生选择在读取期间变化")
    inputs = h5.strict_json(parts["compiler-build-inputs.json"])
    meta = h5.strict_json(parts["compiler-component.json"])
    receipt = h5.strict_json(parts["compiler-build-verified.json"])
    bundle = h5.strict_json(parts["native-runtime-bundle.json"])
    inputs_hash = h5.digest(h5.encode(inputs))
    compiler = "gg-compiler-1-" + inputs_hash[7:]
    h5.require(inputs["schema"] == "gg-compiler-build-inputs-1"
               and inputs["configuration"]["platform"] == "windows-x64"
               and inputs["catalogHash"] == h5.CATALOG
               and receipt["schema"] == "gg-compiler-build-verified-1"
               and receipt["kind"] == "build_consistency"
               and receipt["compilerBuild"] == compiler and receipt["compilerBuildInputsHash"] == inputs_hash
               and meta["metadataVersion"] == "gg-compiler-component-1"
               and meta["platform"] == "windows-x64" and meta["artifactAbi"] == "1.0"
               and meta["artifactJsonProtocols"] == ["1.0"]
               and meta["compilerBuild"] == compiler and meta["compilerBuildInputsHash"] == inputs_hash
               and meta["compilerBuildInputs"] == records["compiler-build-inputs.json"]
               and meta["nativeBundle"] == records["native-runtime-bundle.json"]
               and meta["artifactLibrary"] == records["ggartifact.dll"]
               and bundle["manifestVersion"] == "gg-native-runtime-bundle-2"
               and bundle["platform"] == "windows-x64" and meta["nativeBuildId"] == bundle["buildId"]
               and compiler.encode() in parts["ggartifact.dll"], "原生编译器收据或 DLL 身份不符")
    libraries = [records[name] for name in ("ggcore.dll", "ggartifact.dll", "gg_sqlite3.dll")]
    roles = [{**record, "id": role, "dependencies": [] if role == "SQLITE" else ["SQLITE"]}
             for role, record in zip(("CORE", "ARTIFACT", "SQLITE"), libraries)]
    h5.require(receipt["files"] == libraries and bundle["libraries"] == roles
               and all(h5.windows_x64(parts[name]) for name in ("ggcore.dll", "ggartifact.dll", "gg_sqlite3.dll")),
               "原生库清单、收据或架构不一致")
    profiles = [p for p in meta["runtimeProfiles"] if p["runtimeProfileId"] == PROFILE]
    h5.require(len(profiles) == 1, "原生组件缺少唯一 WebAudio runtimeProfiles 行")
    profile = profiles[0]
    inventory = h5.strict_json(runtime["runtime/generated/runtime-inventory.json"])
    h5.require((profile["runtimeProfileHash"], profile["runtimeBuild"], profile["variant"],
                profile["runtimeAbi"], profile["runtimePortProtocol"], profile["bundleFormat"],
                profile["irVersion"], profile["irRevision"]) ==
               (inventory["profileHash"], inventory["runtimeBuild"], "development", "1.1", "1.1",
                "gg-runtime-bundle-1.2", 1, 2), "原生 WebAudio 运行档身份不一致")
    for field, path in (("runtimeInventory", "runtime/generated/runtime-inventory.json"),
                        ("runtimePairReceipt", "runtime/game-runtime.pair.json"),
                        ("runtimeJs", "runtime/game-runtime.js"), ("runtimeWasm", "runtime/game-runtime.wasm")):
        record = profile[field]
        name = record["relativeFile"]
        h5.require(record == records[name] and parts[name.lower()] == runtime[path],
                   f"原生运行档与实际材料不一致: {field}")
    prefix = "native-selection/" + active["relativeRoot"] + "/"
    files = {"native-selection/active-component.json": active_raw,
             prefix + "component-installation.json": installation}
    files.update({prefix + name: parts[name.lower()] for name in records})
    return files, {"nativeSelectionSha256": h5.digest(active_raw),
                   "nativeInstallationSha256": h5.digest(installation)}, compiler, parts


def materials(args):
    """只读取明确指定的真实材料，按机器映射核对库存、脚本和 cooker。"""
    runtime_root = h5.directory(args.runtime)
    runtime = {"runtime/game-runtime.js": h5.read_under(runtime_root, "game-runtime.js", 64 * h5.MIB),
               "runtime/game-runtime.wasm": h5.read_under(runtime_root, "game-runtime.wasm", 64 * h5.MIB),
               "runtime/game-runtime.pair.json": h5.read_under(runtime_root, "game-runtime.pair.json", h5.MIB),
               "runtime/generated/runtime-inventory.json": h5.read_under(runtime_root, "generated/runtime-inventory.json", h5.MIB)}
    pair = h5.strict_json(runtime["runtime/game-runtime.pair.json"])
    inventory = h5.strict_json(runtime["runtime/generated/runtime-inventory.json"])
    profile_hash = h5.digest(h5.encode(inventory["identity"]))
    build = "gg-game-abi1.1-" + profile_hash[7:23]
    h5.require(inventory["profileId"] == PROFILE and inventory["profileHash"] == profile_hash
               and inventory["runtimeBuild"] == build and inventory["identity"]["variant"] == "development"
               and inventory["identity"]["profile"]["profileId"] == PROFILE
               and pair["schema"] == "gg-game-runtime-pair-1" and pair["abi"] == "1.1"
               and pair["profileId"] == PROFILE and pair["profileHash"] == profile_hash
               and pair["runtimeBuild"] == build and pair["variant"] == "development",
               "WebAudio runtime inventory/pair 身份不符")
    expected_pair = [{"name": name, "bytes": len(runtime["runtime/" + name]),
                      "sha256": h5.digest(runtime["runtime/" + name])[7:]}
                     for name in ("game-runtime.js", "game-runtime.wasm")]
    h5.require(pair["files"] == expected_pair and runtime["runtime/game-runtime.wasm"].startswith(b"\0asm\x01\0\0\0")
               and profile_hash[7:].encode() in runtime["runtime/game-runtime.wasm"]
               and b"var GameGenRuntimeFactory" in runtime["runtime/game-runtime.js"], "WebAudio JS/WASM 实物不符")
    cooker = h5.read_explicit(args.cooker, 64 * h5.MIB)
    h5.require(h5.windows_x64(cooker) and inventory["identity"]["audioDevelopmentInputs"]["wavCooker"] ==
               {"bytes": len(cooker), "sha256": h5.digest(cooker)[7:]}, "WAV cooker 与运行档不是同代")
    installed = dict(runtime)
    sources = {}
    for path, source in PLAYER_MATERIALS:
        if path not in installed:
            if path.startswith("tool/"):
                installed[path] = h5.read_under(h5.directory(ROOT / "native"), path[5:], 64 * h5.MIB)
            elif path == "provenance/player-javascript-policy.json":
                installed[path] = h5.read_explicit(NATIVE_H5 / "webaudio-javascript-policy.json", h5.MIB)
            else:
                raise ValueError(f"未知玩家材料映射: {path}")
        sources[source] = installed[path]
    rules = h5.read_explicit(NATIVE_H5 / "webaudio-ruleset.preimage.json", h5.MIB)
    route = h5.read_explicit(args.route_registration, h5.MIB)
    public = h5.read_explicit(args.registry_preimage, h5.MIB)
    h5.require(h5.digest(rules) == RULESET and h5.digest(route) == ROUTE
               and h5.digest(public) == h5.PUBLIC_E
               and h5.digest(installed["provenance/player-javascript-policy.json"]) == POLICY,
               "规则、路由、JS 策略或 E 注册预像不符")
    installed.update({"provenance/target-ruleset.json": rules, "provenance/route-registration.json": route,
                      "provenance/public-registry.preimage.json": public, COOKER: cooker})
    host = inventory["identity"]["audioDevelopmentInputs"]["hostInputs"]
    host_paths = {"game/webaudio-host/webaudio-host.core.js": "tool/game/webaudio-host/webaudio-host.core.js",
                  "artifact/h5/webaudio-host.template/index.template.html": "tool/artifact/h5/webaudio-host.template/index.template.html",
                  "artifact/h5/webaudio-host.template/game-config.schema.json": "tool/artifact/h5/webaudio-host.template/game-config.schema.json",
                  "artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js": "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
                  "artifact/h5/webaudio-ruleset.preimage.json": "provenance/target-ruleset.json",
                  "artifact/h5/webaudio-javascript-policy.json": "provenance/player-javascript-policy.json"}
    for logical, path in host_paths.items():
        data = installed[path]
        h5.require(host[logical] == {"bytes": len(data), "sha256": h5.digest(data)[7:]},
                   f"runtime inventory 材料不符: {logical}")
    identity_profile = inventory["identity"]["profile"]["visibleWebAudioDevelopment"]
    h5.require(identity_profile["targetRulesetHash"] == RULESET and identity_profile["playerJavascriptPolicyHash"] == POLICY,
               "runtime inventory 规则或策略不符")
    notice_root = h5.directory(args.licenses)
    # 两份必需的授权文本必须以合同文件名实际存在，不能靠补扩展名生成。
    for name in ("gamegen-player.txt", "webaudio-runtime-glue.txt"):
        h5.require(h5.read_under(notice_root, name, h5.MIB).decode("utf-8").strip(), f"空的 notice: {name}")
    notices = h5.read_notices(notice_root)
    h5.require({"licenses/gamegen-player.txt", "licenses/webaudio-runtime-glue.txt"} <= notices.keys(),
               "缺少两份已批准 notice 文本")
    h5.require(all(name.endswith(".txt") for name in notices), "notice 必须是 .txt 文件")
    index = h5.encode({"schema": "gg-h5-notice-index/1", "files":
                       [h5.descriptor(name, data) for name, data in sorted(notices.items())]})
    installed.update(notices)
    sources.update(notices)
    sources.update({"licenses/notice-index.json": index, "provenance/target-ruleset.json": rules,
                    "provenance/route-registration.json": route})
    return installed, sources, index, inventory, pair, cooker


def assemble(args):
    """同次受控构建记录源码、工具与 EXE，之后生成绑定和闭合投影。"""
    h5.require(os.name == "nt", "受控构建仅支持 Windows x64")
    files, sources, index, inventory, pair, cooker = materials(args)
    native, native_fields, compiler, parts = check_native(h5.directory(args.native_selection), files)
    row = h5.strict_json(files["provenance/route-registration.json"])["routeRowSchema"].copy()
    row.update(compilerBuild=compiler, compilerModuleHash=h5.digest(parts["ggartifact.dll"]),
               cookerBuild=h5.digest(cooker), runtimeProfileHash=inventory["profileHash"],
               runtimePairDescriptorHash=h5.digest(files["runtime/game-runtime.pair.json"]), routeRegistrationHash=ROUTE)
    registry = h5.encode({"format": "gg-h5-webaudio-compile-profile-registry/1", "rows": [row]})
    files[REGISTRY] = registry
    sources[REGISTRY] = registry
    action_raw = h5.read_explicit(args.action_lock, h5.MIB)
    lock = h5.strict_json(action_raw)
    action = {"tool": "gg-h5-packager", "argv": ACTION}
    h5.require(lock["format"] == "gg-h5-native-packager-action-lock/1" and lock["action"] == action
               and lock["entry"] == ENTRY and lock["hostPlatform"] == "windows-x64"
               and lock["channel"] == "development" and lock["targetProfileId"] == "h5-v1"
               and lock["runtimeProfileId"] == PROFILE
               and lock["launchPolicy"] == "windows-native-lpac-zero-v1" and lock["tokenCapabilities"] == [],
               "缺少匹配 WebAudio 动作的受控 action lock")
    sources["build/native-packager-action.json"] = action_raw
    target = args.output.absolute()
    parent = h5.directory(target.parent)
    output_root = h5.directory(ROOT / "editor-native" / "out")
    h5.require(parent == output_root or output_root in parent.parents, "输出必须位于 editor-native/out")
    h5.require(not os.path.lexists(target), "输出目录已存在")
    # 复用受控构建：先记录真实输入，再在同一作业内构建并读取 EXE。
    native_build.h5.ROUTE_REGISTRATION = ROUTE
    with tempfile.TemporaryDirectory(prefix=".webaudio-build-", dir=parent) as temporary:
        scratch = Path(temporary)
        receipt, exe, config, system = native_build.build(args, sources, action, scratch)
        binding = h5.encode({"schema": "gg-h5-build-binding/3", "routeRegistrationHash": ROUTE,
            "targetRulesetHash": RULESET, "acceptedSnapshotRegistries": [h5.PUBLIC_E], "compilerBuild": compiler,
            "compilerBuildInputs": h5.logical_descriptor("compiler-build-inputs.json", parts["compiler-build-inputs.json"]),
            "compilerModule": h5.logical_descriptor("ggartifact.dll", parts["ggartifact.dll"]),
            "packagerBuildHash": h5.digest(receipt),
            "packagerBuildInputs": h5.logical_descriptor("provenance/packager-build-inputs.json", receipt),
            "packagerModule": h5.logical_descriptor(ENTRY, exe),
            "browserHost": h5.logical_descriptor("runtime/h5-webaudio-bootstrap.js", files["tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js"]),
            "siteTemplate": h5.logical_descriptor("index.html", files["tool/artifact/h5/webaudio-host.template/index.template.html"]),
            "licenseSet": h5.logical_descriptor("licenses/notice-index.json", index),
            "runtimePairDescriptorHash": h5.digest(files["runtime/game-runtime.pair.json"]),
            "channel": "development", "hostPlatform": "windows-x64",
            "cookerModule": h5.logical_descriptor(COOKER, cooker),
            "compileProfileRegistry": h5.logical_descriptor(REGISTRY, registry), "playerJavascriptPolicyHash": POLICY})
        files.update(native)
        files.update({ENTRY: exe, "provenance/h5-build-binding.json": binding,
                      "provenance/packager-build-inputs.json": receipt})
        rows = [h5.descriptor(name, data) for name, data in sorted(files.items())]
        h5.require(len(rows) <= 1200 and sum(row["bytes"] for row in rows) <= 192 * h5.MIB
                   and all(row["bytes"] <= 64 * h5.MIB for row in rows)
                   and len({row["path"].casefold() for row in rows}) == len(rows), "安装清单超过限制或存在别名")
        projection = h5.encode({"schema": "gg-h5-native-export-installation/5", "channel": "development",
            "hostPlatform": "windows-x64", "launchPolicy": "windows-native-lpac-zero-v1",
            "action": "native-webaudio-bound-prepare-execute-v1", "files": rows, **native_fields,
            "buildBinding": "provenance/h5-build-binding.json", "packagerBuildInputs": "provenance/packager-build-inputs.json",
            "nativeSelectionRoot": "native-selection", "toolRoot": "tool", "runtime": "runtime", "licenses": "licenses",
            "ruleset": "provenance/target-ruleset.json", "routeRegistration": "provenance/route-registration.json",
            "registryPreimage": "provenance/public-registry.preimage.json", "entry": ENTRY,
            "cookerEntry": COOKER, "compileProfileRegistry": REGISTRY})
        h5.require(len(projection) <= 2 * h5.MIB, "安装投影超过限制")
        staged = scratch / "component"
        staged.mkdir()
        for row in rows:
            # 原生组件沿用 libc++.dll 的既定私有安装例外。
            name = row["path"]
            h5.check_path(name.removesuffix("libc++.dll") + "libcpp.dll" if name.endswith("/libc++.dll") else name)
            path = staged / row["path"]
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as output:
                output.write(files[row["path"]])
            h5.require(h5.descriptor(row["path"], h5.read_file(path, row["bytes"])) == row, "安装文件回读不符")
        (staged / "h5-native-export-installation.json").write_bytes(projection)
        h5.require(h5.read_file(staged / "h5-native-export-installation.json", len(projection)) == projection,
                   "安装投影回读不符")
        h5.rename_exclusive(staged, target)
    return {"output": str(target), "projection": h5.descriptor("h5-native-export-installation.json", projection),
            "bindingSha256": h5.digest(binding), "fileCount": len(rows)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("native-selection", "runtime", "licenses", "cooker", "registry-preimage", "route-registration", "action-lock",
                 "cargo", "rustc", "linker", "cargo-home", "crate-cache", "output"):
        parser.add_argument("--" + flag, type=Path, required=True)
    parser.add_argument("--lib-dir", type=Path, action="append", required=True)
    try:
        print(h5.encode(assemble(parser.parse_args())).decode("utf-8"))
    except (OSError, ValueError, TypeError, KeyError, AttributeError, StopIteration, subprocess.SubprocessError) as error:
        parser.exit(1, f"WebAudio 安装装配失败: {error}\n")


if __name__ == "__main__":
    main()
