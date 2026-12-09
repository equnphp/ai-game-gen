#!/usr/bin/env python3
"""采集 PNG cooker 的开发闭包；未观察到真实动作时拒绝生成身份。"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import shlex
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path

RECIPE = "gg-image-rgba8-1"
VARIANT = "png-rgba8-whole-noresize-1"
INPUT_NAME = "provenance/apk-png-cooker.build-inputs.json"
PRODUCER_NAME = "lib/arm64-v8a/libgamegen_editor_native.so"


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def file_row(path, logical=None):
    path = Path(path).resolve(strict=True)
    if not path.is_file():
        raise ValueError(f"不是普通文件: {path}")
    data = path.read_bytes()
    if not data:
        raise ValueError(f"文件为空: {path}")
    return {"path": logical or str(path), "bytes": len(data), "sha256": digest(data)}


def tree_rows(root, prefix=""):
    root = Path(root).resolve(strict=True)
    rows = []
    for path in sorted(root.rglob("*")):
        relative = path.relative_to(root)
        # 构建缓存与 Cargo 注册表的验签元数据不属于源文件。
        if any(p in {"target", ".git"} for p in relative.parts) or relative.name in {".cargo-checksum.json", ".cargo-ok"}:
            continue
        if path.is_symlink():
            raise ValueError(f"源文件含符号链接: {path}")
        if path.is_file():
            rows.append(file_row(path, (prefix + relative.as_posix())))
    if not rows:
        raise ValueError(f"源目录为空: {root}")
    return sorted(rows, key=lambda x: x["path"].encode("utf-8"))


def package_rows(metadata, lock, crate_root):
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    roots = [p for p in packages.values() if p["name"] == "gg-image-cooker" and Path(p["manifest_path"]).resolve() == Path(crate_root).resolve() / "Cargo.toml"]
    if len(roots) != 1:
        raise ValueError("metadata 中未找到唯一的 gg-image-cooker")
    locked = {(p["name"], p["version"], p.get("source")): p.get("checksum") for p in lock["package"]}
    pending, seen, result = [roots[0]["id"]], set(), []
    while pending:
        pid = pending.pop()
        if pid in seen:
            continue
        seen.add(pid)
        p, node = packages[pid], nodes[pid]
        pending.extend(dep["pkg"] for dep in node["deps"])
        source = p.get("source")
        if source is None:
            if pid != roots[0]["id"]:
                raise ValueError(f"未登记的本地依赖: {p['name']}")
            continue
        checksum = locked.get((p["name"], p["version"], source))
        if not isinstance(checksum, str) or not re.fullmatch(r"[0-9a-f]{64}", checksum):
            raise ValueError(f"Cargo.lock 缺少依赖包摘要: {p['name']}")
        directory = Path(p["manifest_path"]).resolve(strict=True).parent
        checksum_file = directory / ".cargo-checksum.json"
        if checksum_file.exists():
            recorded = json.loads(checksum_file.read_text(encoding="utf-8"))
            if recorded.get("package") != checksum:
                raise ValueError(f"注册表缓存与 Cargo.lock 不一致: {p['name']}")
        else:
            # 新版 Cargo 不再保留 .cargo-checksum.json：核对原包摘要及解包文件原字节。
            archive = directory.parent.parent.parent / "cache" / directory.parent.name / f"{p['name']}-{p['version']}.crate"
            if file_row(archive)["sha256"] != "sha256:" + checksum:
                raise ValueError(f"注册表原包与 Cargo.lock 不一致: {p['name']}")
            expected = {}
            with tarfile.open(archive, "r:gz") as tar:
                for member in tar:
                    if not member.isfile():
                        if not member.isdir():
                            raise ValueError(f"注册表原包包含非常规文件: {p['name']}")
                        continue
                    prefix = f"{p['name']}-{p['version']}/"
                    if not member.name.startswith(prefix):
                        raise ValueError(f"注册表原包路径无效: {p['name']}")
                    name = member.name[len(prefix):]
                    if not name or name in expected or ".." in name.split("/"):
                        raise ValueError(f"注册表原包路径重复或越界: {p['name']}")
                    expected[name] = digest(tar.extractfile(member).read())
            actual = {r["path"]: r["sha256"] for r in tree_rows(directory)}
            if actual != expected:
                raise ValueError(f"注册表解包文件与原包不一致: {p['name']}")
        rows = tree_rows(directory)
        # sourceFilesHash 记录本地已展开源码的实际内容，不声称闭合沙箱。
        normalized = [{"path": r["path"], "sha256": r["sha256"]} for r in rows]
        result.append({"name": p["name"], "version": p["version"], "source": source,
                       "checksum": "sha256:" + checksum, "features": sorted(node.get("features", [])),
                       "sourceFilesHash": digest(canonical(normalized))})
    if not result:
        raise ValueError("没有可验证的注册表依赖")
    return sorted(result, key=lambda p: (p["name"], p["version"], p["source"]))


def tokenize(line):
    line = line.strip()
    if "Running `" in line:
        line = line.split("Running `", 1)[1].rsplit("`", 1)[0]
    # Cargo 的 Windows 命令采用双引号；posix=False 保留盘符反斜杠。
    return [x[1:-1] if len(x) >= 2 and x[0] == x[-1] and x[0] in "\"'" else x
            for x in shlex.split(line, posix=False)]


def action_rows(log, link_log, rustc, linker, linker_sha256, producer, closure):
    rustc, linker, producer = map(lambda x: Path(x).resolve(strict=True), (rustc, linker, producer))
    compiled, linked = [], []
    for line in log.splitlines():
        try:
            argv = tokenize(line)
        except ValueError:
            continue
        for i, arg in enumerate(argv):
            try:
                tool = Path(arg).resolve(strict=True)
            except (OSError, ValueError):
                continue
            cmd = argv[i:]
            if tool == rustc and "--crate-name" in cmd and cmd[cmd.index("--crate-name") + 1:][:1] == ["gg_image_cooker"]:
                if "--target" not in cmd or cmd[cmd.index("--target") + 1:][:1] != ["aarch64-linux-android"]:
                    continue
                if "--out-dir" not in cmd:
                    raise ValueError("cooker rustc 缺少输出目录")
                out_dir = Path(cmd[cmd.index("--out-dir") + 1]).resolve(strict=True)
                extra = next((x.split("=", 1)[1] for x in cmd if x.startswith("extra-filename=")), "")
                output = out_dir / ("libgg_image_cooker" + extra + ".rlib")
                if not output.is_file():
                    raise ValueError(f"cooker 构建输出不存在: {output}")
                compiled.append({"output": str(output), "tool": str(tool), "argv": cmd, "inputClosureSha256": closure})
            break
    if not compiled:
        raise ValueError("日志未记录目标平台 gg_image_cooker 的真实 rustc 动作")
    # 链接日志来自构建期间记录的原始 argv，不用 rustc 选项推测 clang 动作。
    for number, line in enumerate(link_log.splitlines(), 1):
        try:
            cmd = json.loads(line)
        except json.JSONDecodeError as exc:
            raise ValueError(f"链接日志第 {number} 行不是合法 JSON") from exc
        if not isinstance(cmd, list) or not cmd or any(not isinstance(s, str) or not s or "\0" in s for s in cmd):
            raise ValueError(f"链接日志第 {number} 行不是非空字符串 argv 数组")
        tool_path = Path(cmd[0])
        if not tool_path.is_absolute() or tool_path.resolve(strict=True) != linker:
            raise ValueError(f"链接日志第 {number} 行工具与指定 linker 不一致")
        if file_row(tool_path)["sha256"] != linker_sha256:
            raise ValueError("链接工具在采集期间发生变化")
        # 其他构建动作无需作为 producer；仅匹配明确给出输出路径的调用。
        if "-o" not in cmd:
            continue
        if cmd.count("-o") != 1 or cmd.index("-o") + 1 >= len(cmd):
            raise ValueError(f"链接日志第 {number} 行含歧义的 -o")
        output_path = Path(cmd[cmd.index("-o") + 1])
        if not output_path.is_absolute():
            continue
        output = output_path.resolve()
        if output == producer:
            linked.append({"output": str(output), "tool": str(linker), "argv": cmd, "inputClosureSha256": closure})
    if len(linked) != 1:
        raise ValueError("链接日志中最终 producer 的 clang 动作必须恰有一条")
    for actions in (compiled, linked):
        actions.sort(key=lambda x: x["output"].encode("utf-8"))
        if len({a["output"] for a in actions}) != len(actions):
            raise ValueError("日志中存在重复输出动作，无法确认本次构建")
    return compiled, linked


def build(args):
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}", args.generation) or ".." in args.generation:
        raise ValueError("generation 格式不合法")
    manifest = file_row(args.manifest, "editor-native/Cargo.toml")
    lock_row = file_row(args.lock, "editor-native/Cargo.lock")
    lock = tomllib.loads(Path(args.lock).read_text(encoding="utf-8"))
    metadata = json.loads(Path(args.metadata).read_text(encoding="utf-8"))
    sources = tree_rows(args.crate_root, "native/artifact/image_cooker/")
    packages = package_rows(metadata, lock, args.crate_root)
    tools = []
    for role, name in (("cargo", args.cargo), ("linker", args.linker), ("rustc", args.rustc)):
        path = Path(name).resolve(strict=True)
        version = subprocess.run([str(path), "--version"], check=True, capture_output=True, text=True).stdout.strip().splitlines()[0]
        tools.append({"role": role, "version": version, "file": file_row(path)})
    rustc_action_tool = args.rustc
    if getattr(args, "rustc_proxy", None):
        # rustup 代理不等于实际编译器；两者都登记，并核代理当前选择的真实路径。
        # rustup 多调用可执行文件依赖 argv[0]，不能把 rustc 代理名解析成 rustup 再执行。
        proxy = Path(args.rustc_proxy).absolute()
        proxy.resolve(strict=True)
        rustup = proxy.with_name("rustup.exe" if proxy.suffix.lower() == ".exe" else "rustup")
        selected = subprocess.run([str(rustup), "which", "rustc"], check=True, capture_output=True, text=True).stdout.strip()
        if Path(selected).resolve(strict=True) != Path(args.rustc).resolve(strict=True):
            raise ValueError("rustup 代理当前选择的编译器与登记文件不一致")
        proxy_version = subprocess.run([str(proxy), "--version"], check=True, capture_output=True, text=True).stdout.strip().splitlines()[0]
        if proxy_version != next(row["version"] for row in tools if row["role"] == "rustc"):
            raise ValueError("rustup 代理与实际编译器版本不一致")
        tools.append({"role": "rustc-proxy", "version": proxy_version, "file": file_row(proxy, str(proxy))})
        rustc_action_tool = str(proxy)
    # 可复算的声明闭包，不能替代受控构建或封闭沙箱证明。
    closure_preimage = {"sourceFiles": [{"path": r["path"], "sha256": r["sha256"]} for r in sources],
                        "packages": [{"name": r["name"], "version": r["version"], "checksum": r["checksum"]} for r in packages],
                        "toolFiles": [{"path": r["file"]["path"], "sha256": r["file"]["sha256"]} for r in tools]}
    closure_preimage["sourceFiles"].sort(key=lambda row: (row["path"], row["sha256"]))
    closure_preimage["packages"].sort(key=lambda row: (row["name"], row["version"], row["checksum"]))
    closure_preimage["toolFiles"].sort(key=lambda row: (row["path"], row["sha256"]))
    closure = digest(canonical(closure_preimage))
    linker_hash = next(t["file"]["sha256"] for t in tools if t["role"] == "linker")
    rust_actions, link_actions = action_rows(Path(args.log).read_text(encoding="utf-8"),
                                              Path(args.link_log).read_text(encoding="utf-8"), rustc_action_tool,
                                              args.linker, linker_hash, args.producer, closure)
    inputs = {"schema": "gg-apk-png-cooker-build-inputs/1", "target": "aarch64-linux-android", "crate": "gg-image-cooker",
              "recipeId": RECIPE, "variant": VARIANT, "cargoManifest": manifest, "cargoLock": lock_row,
              "sourceFiles": sources, "toolFiles": tools, "packages": packages, "rustcActions": rust_actions, "linkActions": link_actions}
    inputs_bytes = canonical(inputs)
    identity = {"format": "gg-apk-png-cooker-identity/1", "hostPlatform": "android-arm64", "mode": "rust_static_in_editor",
                "recipeId": RECIPE, "variant": VARIANT, "buildInputsSha256": digest(inputs_bytes),
                "producer": file_row(args.producer, PRODUCER_NAME)}
    binding = {"schema": "gg-apk-png-cooker-binding/1", "generation": args.generation, "cookerBuild": digest(canonical(identity)),
               "buildInputs": {"path": INPUT_NAME, "bytes": len(inputs_bytes), "sha256": digest(inputs_bytes)}, "identity": identity}
    return inputs_bytes, canonical(binding)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("log", "link-log", "manifest", "lock", "metadata", "crate-root", "rustc", "cargo", "linker", "producer", "generation", "output-dir"):
        parser.add_argument("--" + name, required=True)
    parser.add_argument("--rustc-proxy")
    args = parser.parse_args()
    try:
        inputs, binding = build(args)
        out = Path(args.output_dir) / "provenance"
        out.mkdir(parents=True, exist_ok=True)
        # 所有输入先校验完才创建文件；不得覆盖既有身份。
        paths = [out / "apk-png-cooker.build-inputs.json", out / "apk-png-cooker.binding.json"]
        if any(p.exists() for p in paths):
            raise ValueError("输出文件已存在")
        created = []
        try:
            for path, data in zip(paths, (inputs, binding)):
                with path.open("xb") as stream:
                    created.append(path)
                    stream.write(data)
        except OSError:
            for path in created:
                path.unlink(missing_ok=True)
            raise
        print(f"生成 {paths[0]} 和 {paths[1]}")
        return 0
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        print(f"cooker identity: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
