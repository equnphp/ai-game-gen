"""组装 Windows x64 原生编辑器，并将受控作业给出的 H5 安装指纹编入宿主。"""
import argparse
import hashlib
import json
import os
import re
import stat
import subprocess
import tempfile
from pathlib import Path

from package_desktop import package, read_regular
from desktop_machine import assert_desktop_machine


def copy_component(source, destination, pin, webaudio=False):
    projection_name = "h5-native-export-installation.json"
    if webaudio and (source.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT
                     or (source / projection_name).lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT):
        raise ValueError("组件投影或根目录含重解析点")
    raw = read_regular(source / projection_name, (2 if webaudio else 4) << 20)
    if hashlib.sha256(raw).hexdigest() != pin:
        raise ValueError("组件投影与所选受控构建的摘要不符")
    manifest = json.loads(raw)
    if webaudio:
        # /5 使用闭合、规范的安装投影，避免重复键或未知字段影响受控 pin。
        fixed = {
            "schema": "gg-h5-native-export-installation/5", "channel": "development",
            "hostPlatform": "windows-x64", "launchPolicy": "windows-native-lpac-zero-v1",
            "action": "native-webaudio-bound-prepare-execute-v1", "entry": "bin/gg-h5-packager.exe",
            "cookerEntry": "tools/wav-cooker.exe", "compileProfileRegistry": "provenance/webaudio-compile-profile.json",
            "buildBinding": "provenance/h5-build-binding.json", "packagerBuildInputs": "provenance/packager-build-inputs.json",
            "nativeSelectionRoot": "native-selection", "toolRoot": "tool", "runtime": "runtime", "licenses": "licenses",
            "ruleset": "provenance/target-ruleset.json", "routeRegistration": "provenance/route-registration.json",
            "registryPreimage": "provenance/public-registry.preimage.json",
        }
        required = set(fixed) | {"nativeSelectionSha256", "nativeInstallationSha256", "files"}
        if (not isinstance(manifest, dict) or set(manifest) != required
                or any(manifest[k] != v for k, v in fixed.items())
                or any(not isinstance(manifest[k], str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", manifest[k])
                       for k in ("nativeSelectionSha256", "nativeInstallationSha256"))
                or json.dumps(manifest, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8") != raw):
            raise ValueError("WebAudio 安装投影不符合 /5 合同")
        if not isinstance(manifest["files"], list) or not 1 <= len(manifest["files"]) <= 1200:
            raise ValueError("WebAudio 组件文件数不符合合同")
    elif (manifest["schema"], manifest["launchPolicy"], manifest["entry"]) != (
        "gg-h5-native-export-installation/3", "windows-native-lpac-zero-v1", "bin/gg-h5-packager.exe"
    ):
        raise ValueError("所选组件不是 Windows x64 原生 H5 开发打包器")
    destination.mkdir()
    seen = {projection_name.casefold()}
    previous = ""
    total = 0
    for item in manifest["files"]:
        if webaudio:
            if (not isinstance(item, dict) or set(item) != {"path", "bytes", "sha256"}
                    or not isinstance(item["path"], str) or len(item["path"]) > 768
                    or not re.fullmatch(r"[A-Za-z0-9_+-][A-Za-z0-9_+.-]*(?:/[A-Za-z0-9_+-][A-Za-z0-9_+.-]*)*", item["path"])
                    or type(item["bytes"]) is not int or not 0 <= item["bytes"] <= 64 << 20
                    or not isinstance(item["sha256"], str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", item["sha256"])
                    or item["path"] <= previous):
                raise ValueError("WebAudio 组件文件清单不符合合同")
            previous = item["path"]
            total += item["bytes"]
            if total > 192 << 20:
                raise ValueError("WebAudio 组件文件总量超过上限")
        parts = item["path"].split("/")
        if any(not p or p in (".", "..") or any(not c.isascii() or not (c.isalnum() or c in "_.+-") for c in p) for p in parts):
            raise ValueError("非法组件相对路径")
        if webaudio and any(p.endswith(".") or p.split(".")[0].upper() in
                            {"CON", "PRN", "AUX", "NUL", *(f"COM{i}" for i in range(1, 10)),
                             *(f"LPT{i}" for i in range(1, 10))} for p in parts):
            raise ValueError("WebAudio 组件包含 Windows 路径别名")
        if item["path"].casefold() in seen:
            raise ValueError("重复组件路径")
        seen.add(item["path"].casefold())
        file = source
        for part in parts:
            file /= part
            if file.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError("组件含重解析点")
        data = read_regular(file, (64 if webaudio else 256) << 20)
        if item["bytes"] != len(data) or item["sha256"] != "sha256:" + hashlib.sha256(data).hexdigest():
            raise ValueError(f"组件文件与清单不符：{item['path']}")
        if webaudio and item["path"] in (manifest["entry"], manifest["cookerEntry"]):
            assert_desktop_machine(data, "windows-x86_64", item["path"], executable=True)
        target = destination.joinpath(*parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as out:
            out.write(data)
    if webaudio:
        # 固定入口和私有控制文件必须真实列入投影，不能只存在于目录中。
        required_files = {manifest[key] for key in ("entry", "cookerEntry", "compileProfileRegistry",
                          "buildBinding", "packagerBuildInputs", "ruleset", "routeRegistration", "registryPreimage")}
        required_files.add("native-selection/active-component.json")
        # 材料表的安装路径与两份 notice 必须存在；notice index 由 worker 生成。
        required_files.update({
            "runtime/game-runtime.js",
            "tool/artifact/h5/webaudio-host.template/h5-webaudio-bootstrap.js",
            "tool/game/webaudio-host/webaudio-host.core.js",
            "tool/artifact/h5/webaudio-host.template/index.template.html",
            "tool/artifact/h5/webaudio-host.template/game-config.schema.json",
            "runtime/game-runtime.wasm",
            "runtime/game-runtime.pair.json",
            "runtime/generated/runtime-inventory.json",
            "provenance/player-javascript-policy.json",
            "licenses/gamegen-player.txt",
            "licenses/webaudio-runtime-glue.txt",
        })
        file_paths = {item["path"] for item in manifest["files"]}
        if not required_files <= file_paths:
            raise ValueError("WebAudio 组件缺少必需文件")
        active_raw = read_regular(destination / "native-selection/active-component.json", 64 << 20)
        if "sha256:" + hashlib.sha256(active_raw).hexdigest() != manifest["nativeSelectionSha256"]:
            raise ValueError("WebAudio 原生组件选择摘要不符")
        active = json.loads(active_raw)
        if not isinstance(active, dict):
            raise ValueError("WebAudio 原生组件选择无效")
        selected = active.get("relativeRoot")
        if (active.get("schema") != "gg-native-component-selection-1" or not isinstance(selected, str)
                or not re.fullmatch(r"components/[0-9a-f]{64}-[0-9a-f]{16}", selected)):
            raise ValueError("WebAudio 原生组件选择无效")
        installation_path = f"native-selection/{selected}/component-installation.json"
        if installation_path not in file_paths:
            raise ValueError("WebAudio 原生安装清单缺失")
        installation = read_regular(destination / installation_path, 64 << 20)
        digest = "sha256:" + hashlib.sha256(installation).hexdigest()
        if (digest != manifest["nativeInstallationSha256"] or active.get("installation") !=
                {"relativeFile": "component-installation.json", "bytes": str(len(installation)), "sha256": digest}):
            raise ValueError("WebAudio 原生安装清单摘要或长度不符")
    (destination / projection_name).write_bytes(raw)
    return len(raw)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("native", "windows-runtime", "out"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--component", type=Path)
    p.add_argument("--projection-sha256")
    p.add_argument("--webaudio-component", type=Path)
    p.add_argument("--webaudio-projection-sha256")
    p.add_argument("--cargo", default="cargo")
    args = p.parse_args()
    if (args.component is None) != (args.projection_sha256 is None):
        p.error("--component 与 --projection-sha256 必须同时提供")
    if (args.webaudio_component is None) != (args.webaudio_projection_sha256 is None):
        p.error("--webaudio-component 与 --webaudio-projection-sha256 必须同时提供")
    if args.component is None and args.webaudio_component is None:
        p.error("必须至少选择一组 H5 组件参数")
    if args.webaudio_projection_sha256 is not None and not re.fullmatch(r"[0-9a-f]{64}", args.webaudio_projection_sha256):
        p.error("WebAudio 投影摘要必须是 64 位小写十六进制")
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if os.name != "nt" or (out / "windows-x86_64").exists():
        p.exit(1, "需要 Windows 构建机与空闲目标位置。\n")
    with tempfile.TemporaryDirectory(dir=out, prefix=".assemble-") as work:
        work = Path(work)
        component = None
        if args.component is not None:
            component = work / "h5-export-component"
            size = copy_component(args.component.resolve(strict=True), component, args.projection_sha256)
        webaudio = None
        if args.webaudio_component is not None:
            webaudio = work / "h5-webaudio-export-component"
            webaudio_size = copy_component(args.webaudio_component.absolute(), webaudio,
                                           args.webaudio_projection_sha256, webaudio=True)
        env = os.environ.copy()
        # 未选中的路线不得从外部环境意外编入安装 pin。
        env.pop("GG_EDITOR_H5_PROJECTION_SHA256", None)
        env.pop("GG_EDITOR_H5_PROJECTION_BYTES", None)
        env.pop("GG_EDITOR_H5_WEBAUDIO_PROJECTION_SHA256", None)
        env.pop("GG_EDITOR_H5_WEBAUDIO_PROJECTION_BYTES", None)
        if component is not None:
            env.update(GG_EDITOR_H5_PROJECTION_SHA256=args.projection_sha256, GG_EDITOR_H5_PROJECTION_BYTES=str(size))
        if webaudio is not None:
            env.update(GG_EDITOR_H5_WEBAUDIO_PROJECTION_SHA256=args.webaudio_projection_sha256,
                       GG_EDITOR_H5_WEBAUDIO_PROJECTION_BYTES=str(webaudio_size))
        command = [args.cargo, "build", "--locked", "--offline", "--release", "--target", "x86_64-pc-windows-msvc",
                   "--bin", "gamegen-editor-native", "--message-format=json-render-diagnostics"]
        result = subprocess.run(command, cwd=Path(__file__).resolve().parents[1], env=env, check=True, stdout=subprocess.PIPE)
        # 采用本次 Cargo 的真实输出路径，允许独立的 target 缓存。
        messages = [json.loads(line) for line in result.stdout.splitlines()]
        programs = [m["executable"] for m in messages if m.get("reason") == "compiler-artifact"
                    and m["target"]["name"] == "gamegen-editor-native" and m.get("executable")]
        if len(programs) != 1:
            raise ValueError("无法唯一定位本次编辑器可执行件")
        staged = package("windows-x86_64", Path(programs[0]), args.native, args.windows_runtime, work / "package")
        if component is not None:
            component.rename(staged / component.name)
        if webaudio is not None:
            webaudio.rename(staged / webaudio.name)
        # 同卷整体改名，构建失败时外部目录不会留下半个编辑器。
        staged.rename(out / staged.name)
        print(out / staged.name / "GameGen.exe")


if __name__ == "__main__":
    main()
