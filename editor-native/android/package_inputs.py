"""核验并暂存 ARM64 宿主输入，使用同一清单读回 APK。"""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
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
        (staging / "staged-inputs.json").write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        staging.rename(args.output)


def read_apk(args):
    # 读回五份库和清单，防止 AGP 默认 strip 或依赖引入额外 ABI。
    receipt = json.loads((args.stage / "staged-inputs.json").read_text(encoding="utf-8"))
    expected = receipt["files"]
    check_libcxx_digest(expected[f"{APK_ABI_PATH}/{LIBCXX_NAME}"])
    with ZipFile(args.apk) as apk:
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
    with args.apk.open("rb") as stream:
        receipt["apk"] = {"path": str(args.apk.resolve()), **digest(stream)}
    print(json.dumps(receipt, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    stage_parser = commands.add_parser("stage")
    for key in ("native", "rust", "libcxx", "output"):
        stage_parser.add_argument(f"--{key}", required=True, type=Path)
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
