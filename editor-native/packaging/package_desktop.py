"""组装同架构的 GameGen egui 开发便携包。"""

import argparse
import hashlib
import json
import os
import shutil
import tempfile
from pathlib import Path

from desktop_machine import assert_desktop_machine


PLATFORMS = {
    "windows-x86_64": "windows-x64",
    "windows-arm64": "windows-arm64",
    "linux-x86_64": "linux-x64",
    "linux-arm64": "linux-arm64",
}
WINDOWS_LIBRARIES = {"CORE": "ggcore.dll", "ARTIFACT": "ggartifact.dll", "SQLITE": "gg_sqlite3.dll"}
LINUX_LIBRARIES = {"CORE": "libggcore.so", "ARTIFACT": "libggartifact.so", "SQLITE": "libgg_sqlite3.so"}
WINDOWS_RUNTIMES = ("libc++.dll", "libunwind.dll")
MANIFEST_LIMIT = 64 * 1024
LIBRARY_LIMIT = 128 * 1024 * 1024
EXECUTABLE_LIMIT = 256 * 1024 * 1024


def read_regular(file: Path, limit: int) -> bytes:
    """拒绝重定向的输入和超过已接收上限的文件。"""
    if file.is_symlink() or not file.is_file() or file.stat().st_size > limit:
        raise ValueError(f"无效文件或文件超出大小限制：{file}")
    with file.open("rb") as source:
        data = source.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"文件超过大小限制：{file}")
    return data


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def read_native_bundle(target: str, build: Path, runtime_dir: Path | None):
    """接收原生构建生成的清单和相同内容的二进制文件。"""
    libraries = WINDOWS_LIBRARIES if target.startswith("windows-") else LINUX_LIBRARIES
    if (libraries is WINDOWS_LIBRARIES) != (runtime_dir is not None):
        raise ValueError("Windows 组装须提供同目标的 LLVM-MinGW 运行库目录，Linux 组装使用系统运行库")
    bundle_bytes = read_regular(build / "native-runtime-bundle.json", MANIFEST_LIMIT)
    bundle = json.loads(bundle_bytes)
    if (
        bundle["manifestVersion"] != "gg-native-runtime-bundle-2"
        or bundle["platform"] != PLATFORMS[target]
        or not bundle["buildId"]
        or bundle["sqlite"]["version"] != "3.54.1"
    ):
        raise ValueError(f"原生清单与打包目标不匹配：{target}")
    entries = bundle["libraries"]
    by_id = {item["id"]: item for item in entries}
    if len(entries) != len(libraries) or set(by_id) != set(libraries):
        raise ValueError("原生清单应提供且仅提供 CORE、ARTIFACT、SQLITE 三库")
    files = {}
    for identity, name in libraries.items():
        item = by_id[identity]
        dependencies = [] if identity == "SQLITE" else ["SQLITE"]
        if item["relativeFile"] != name or item["dependencies"] != dependencies:
            raise ValueError(f"组件路径或依赖与合同不一致：{identity}")
        data = read_regular(build / name, LIBRARY_LIMIT)
        assert_desktop_machine(data, target, name)
        if item["sha256"] != f"sha256:{digest(data)}" or item["bytes"] != str(len(data)):
            raise ValueError(f"原生库与构建清单的 SHA-256 或长度不一致：{name}")
        files[name] = data
    if runtime_dir is not None:
        for name in WINDOWS_RUNTIMES:
            data = read_regular(runtime_dir / name, LIBRARY_LIMIT)
            assert_desktop_machine(data, target, name)
            files[name] = data
    core = {
        "abi": "1.0",
        "target": target,
        "buildId": bundle["buildId"],
        "entryLibrary": libraries["CORE"],
        "artifactLibrary": libraries["ARTIFACT"],
        "sqliteRuntime": {
            "name": libraries["SQLITE"],
            "version": bundle["sqlite"]["version"],
            "sha256": digest(files[libraries["SQLITE"]]),
            "compileOptions": ["THREADSAFE=1", "OMIT_LOAD_EXTENSION", "DQS=0"],
            "consumers": [libraries["CORE"], libraries["ARTIFACT"]],
        },
        "files": [{"name": name, "sha256": digest(data)} for name, data in files.items()],
    }
    return files, bundle_bytes, core


def package(target: str, executable: Path, build: Path, runtime_dir: Path | None, output: Path) -> Path:
    """使用独占临时目录组装完整包，避免覆盖既有架构制品。"""
    executable_bytes = read_regular(executable, EXECUTABLE_LIMIT)
    assert_desktop_machine(executable_bytes, target, str(executable), executable=True)
    files, bundle, core = read_native_bundle(target, build, runtime_dir)
    output.mkdir(parents=True, exist_ok=True)
    output = output.resolve(strict=True)
    final = output / target
    if final.exists() or final.is_symlink():
        raise ValueError(f"目标包已存在，请使用独立的输出目录：{final}")
    staging = Path(tempfile.mkdtemp(prefix=f".{target}-", dir=output))
    try:
        resources = staging / "native" / target
        resources.mkdir(parents=True)
        for name, data in files.items():
            (resources / name).write_bytes(data)
        (resources / "native-runtime-bundle.json").write_bytes(bundle)
        (resources / "core-artifact.json").write_text(json.dumps(core, indent=2) + "\n", encoding="utf-8")
        program = staging / ("GameGen.exe" if target.startswith("windows-") else "GameGen")
        program.write_bytes(executable_bytes)
        if not target.startswith("windows-"):
            program.chmod(0o755)
        if final.exists() or final.is_symlink():
            raise ValueError(f"并行作业已生成目标包：{final}")
        os.rename(staging, final)
        return final
    finally:
        # 只清理本次创建且未发布的独占临时目录。
        if staging.exists():
            shutil.rmtree(staging)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", choices=PLATFORMS, required=True)
    parser.add_argument("--editor", type=Path, required=True, help="gamegen-editor-native 可执行文件")
    parser.add_argument("--native", type=Path, required=True, help="原生三库和 native-runtime-bundle.json 所在目录")
    parser.add_argument("--windows-runtime", type=Path, help="同目标的 LLVM-MinGW 运行库目录")
    parser.add_argument("--out", type=Path, required=True, help="由打包器创建平台子目录的输出根")
    args = parser.parse_args()
    try:
        destination = package(args.target, args.editor, args.native, args.windows_runtime, args.out)
    except (OSError, KeyError, TypeError, ValueError) as error:
        parser.exit(1, f"便携包组装失败：{error}\n")
    print(destination)


if __name__ == "__main__":
    main()
