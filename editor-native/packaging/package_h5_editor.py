"""组装 Windows x64 原生编辑器，并将受控作业给出的 H5 安装指纹编入宿主。"""
import argparse
import hashlib
import json
import os
import stat
import subprocess
import tempfile
from pathlib import Path

from package_desktop import package, read_regular


def copy_component(source, destination, pin):
    projection_name = "h5-native-export-installation.json"
    raw = read_regular(source / projection_name, 4 << 20)
    if hashlib.sha256(raw).hexdigest() != pin:
        raise ValueError("组件投影与所选受控构建的摘要不符")
    manifest = json.loads(raw)
    if (manifest["schema"], manifest["launchPolicy"], manifest["entry"]) != (
        "gg-h5-native-export-installation/3", "windows-native-lpac-zero-v1", "bin/gg-h5-packager.exe"
    ):
        raise ValueError("所选组件不是 Windows x64 原生 H5 开发打包器")
    destination.mkdir()
    seen = {projection_name.casefold()}
    for item in manifest["files"]:
        parts = item["path"].split("/")
        if any(not p or p in (".", "..") or any(not c.isascii() or not (c.isalnum() or c in "_.+-") for c in p) for p in parts):
            raise ValueError("非法组件相对路径")
        if item["path"].casefold() in seen:
            raise ValueError("重复组件路径")
        seen.add(item["path"].casefold())
        file = source
        for part in parts:
            file /= part
            if file.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT:
                raise ValueError("组件含重解析点")
        data = read_regular(file, 256 << 20)
        if item["bytes"] != len(data) or item["sha256"] != "sha256:" + hashlib.sha256(data).hexdigest():
            raise ValueError(f"组件文件与清单不符：{item['path']}")
        target = destination.joinpath(*parts)
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as out:
            out.write(data)
    (destination / projection_name).write_bytes(raw)
    return len(raw)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    for name in ("component", "native", "windows-runtime", "out"):
        p.add_argument("--" + name, type=Path, required=True)
    p.add_argument("--projection-sha256", required=True)
    p.add_argument("--cargo", default="cargo")
    args = p.parse_args()
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    if os.name != "nt" or (out / "windows-x86_64").exists():
        p.exit(1, "需要 Windows 构建机与空闲目标位置。\n")
    with tempfile.TemporaryDirectory(dir=out, prefix=".assemble-") as work:
        work = Path(work)
        component = work / "h5-export-component"
        size = copy_component(args.component.resolve(strict=True), component, args.projection_sha256)
        env = os.environ.copy()
        env.update(GG_EDITOR_H5_PROJECTION_SHA256=args.projection_sha256, GG_EDITOR_H5_PROJECTION_BYTES=str(size))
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
        component.rename(staged / component.name)
        # 同卷整体改名，构建失败时外部目录不会留下半个编辑器。
        staged.rename(out / staged.name)
        print(out / staged.name / "GameGen.exe")


if __name__ == "__main__":
    main()
