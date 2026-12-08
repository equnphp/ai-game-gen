"""登记已构建的 Windows x64 编译器组件及其 WASM 运行时。"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tempfile
import uuid


NATIVE = {"CORE": "ggcore.dll", "ARTIFACT": "ggartifact.dll", "SQLITE": "gg_sqlite3.dll"}
RUNTIMES = ("libc++.dll", "libunwind.dll")
PROFILE = "gg-wasm32-scalar-js-eh-2a"
WEBAUDIO_PROFILE = "gg-wasm32-graph1-webaudio-pcm-dev-1"
WEBAUDIO_RULESET = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(contents):
    return "sha256:" + hashlib.sha256(contents).hexdigest()


def serialize(value, pretty=False):
    options = {"indent": 2} if pretty else {"separators": (",", ":")}
    return (json.dumps(value, ensure_ascii=False, allow_nan=False, **options)
            + ("\n" if pretty else "")).encode("utf-8")


def canonical(value):
    """保留构建回执生成器的键序和整数编码。"""
    if isinstance(value, dict):
        def key_order(key):
            if re.fullmatch(r"0|[1-9][0-9]{0,9}", key) and int(key) < 4294967295:
                return (0, int(key))
            return (1, key.encode("utf-16-be"))

        return {key: canonical(value[key]) for key in sorted(value, key=key_order)}
    if isinstance(value, list):
        return [canonical(item) for item in value]
    if isinstance(value, (int, float)) and not isinstance(value, bool):
        require(abs(value) <= 9007199254740991 and int(value) == value,
                "Unexpected number in a compiler or runtime identity")
        return int(value)
    return value


def read_json(path):
    contents = path.read_bytes()
    return json.loads(contents), digest(contents)


def descriptor(path, relative):
    with path.open("rb") as stream:
        hasher = hashlib.sha256()
        length = 0
        while chunk := stream.read(1048576):
            hasher.update(chunk)
            length += len(chunk)
    return {"relativeFile": relative, "sha256": "sha256:" + hasher.hexdigest(), "bytes": str(length)}


def indexed(entries, key, expected, label):
    require(isinstance(entries, list) and len(entries) == len(expected), f"Invalid {label}")
    indexed_entries = {entry[key]: entry for entry in entries}
    require(indexed_entries.keys() == set(expected), f"Invalid {label}")
    return indexed_entries


def register_runtime(runtime_build, add):
    inventory_path = runtime_build / "generated/runtime-inventory.json"
    inventory, inventory_hash = read_json(inventory_path)
    profile_id, profile_hash = inventory["profileId"], inventory["profileHash"]
    identity = inventory["identity"]
    require(profile_hash == digest(serialize(canonical(identity))), "Runtime inventory identity mismatch")
    require(profile_id in (PROFILE, WEBAUDIO_PROFILE), "Runtime registration requires an implemented package handler")
    pair_path = runtime_build / "game-runtime.pair.json"
    pair, pair_hash = read_json(pair_path)
    variant = pair["variant"]
    require(pair["schema"] == "gg-game-runtime-pair-1" and pair["abi"] == "1.1"
            and all(pair[key] == inventory[key] for key in ("profileId", "profileHash", "runtimeBuild"))
            and variant == identity["variant"] and variant in ("development", "release"),
            "Runtime pair mismatch")
    bundle_format = "gg-runtime-bundle-1"
    if profile_id == WEBAUDIO_PROFILE:
        # 只登记实际构建的独立开发档。运行能力与出包授权由各自的接收路径判定。
        selected = identity["profile"]
        audio = selected["visibleWebAudioDevelopment"]
        require(variant == "development" and selected["profileId"] == profile_id
                and audio["targetRulesetHash"] == WEBAUDIO_RULESET
                and audio["bundleFormat"] == "gg-runtime-bundle-1.2"
                and "audioDevelopmentInputs" in identity,
                "Invalid WebAudio development runtime identity")
        bundle_format = audio["bundleFormat"]
    profile_dir = f"runtimes/{profile_id}/{profile_hash[7:]}/{variant}"
    runtime = {"runtimeProfileId": profile_id, "runtimeProfileHash": profile_hash,
               "runtimeBuild": inventory["runtimeBuild"], "variant": variant, "runtimeAbi": "1.1",
               "runtimePortProtocol": "1.1", "bundleFormat": bundle_format,
               "irVersion": 1, "irRevision": 2}
    runtime["runtimeInventory"] = add(inventory_path, f"{profile_dir}/runtime-inventory.json", inventory_hash)
    runtime["runtimePairReceipt"] = add(pair_path, f"{profile_dir}/game-runtime.pair.json", pair_hash)
    pair_files = indexed(pair["files"], "name", ("game-runtime.js", "game-runtime.wasm"), "runtime pair files")
    for key, name in (("runtimeJs", "game-runtime.js"), ("runtimeWasm", "game-runtime.wasm")):
        entry = pair_files[name]
        runtime[key] = add(runtime_build / name, f"{profile_dir}/{name}", "sha256:" + entry["sha256"])
        require(runtime[key]["bytes"] == str(entry["bytes"]), "Runtime bytes do not match pair")
    return runtime


def collect(build, runtime_build, webaudio_runtime=None):
    config, _ = read_json(build / "generated/compiler-configuration.json")
    bundle_path = build / "native-runtime-bundle.json"
    bundle, bundle_hash = read_json(bundle_path)
    require(bundle["platform"] == "windows-x64" and bundle["manifestVersion"] == "gg-native-runtime-bundle-2",
            "Unsupported package platform")
    libraries = indexed(bundle["libraries"], "id", NATIVE, "native bundle libraries")
    require(bundle["sqlite"]["version"] == "3.54.1" and bundle["buildId"], "Invalid native bundle identity")

    inputs_path = build / "compiler-build-inputs.json"
    inputs, inputs_file_hash = read_json(inputs_path)
    inputs_hash = digest(serialize(canonical(inputs)))
    compiler = "gg-compiler-1-" + inputs_hash[7:]
    require(inputs["schema"] == "gg-compiler-build-inputs-1" and
            inputs["configuration"]["platform"] == bundle["platform"], "Unsupported compiler build inputs")
    require(f'"{compiler}"' in (build / "generated/compiler-build.hpp").read_text(encoding="utf-8"),
            "Compiler header identity mismatch")
    receipt_path = build / "compiler-build-verified.json"
    receipt, receipt_hash = read_json(receipt_path)
    require(receipt["schema"] == "gg-compiler-build-verified-1" and receipt["kind"] == "build_consistency"
            and receipt["compilerBuildInputsHash"] == inputs_hash and receipt["compilerBuild"] == compiler,
            "Missing matching postbuild receipt")
    verified = indexed(receipt["files"], "relativeFile", NATIVE.values(), "postbuild receipt files")
    require(compiler.encode() in (build / NATIVE["ARTIFACT"]).read_bytes(),
            "Artifact does not embed this compiler identity")

    sources = {}

    def add(path, relative, expected_hash=None):
        require(relative not in sources, "Duplicate package file")
        record = descriptor(path, relative)
        require(expected_hash is None or record["sha256"] == expected_hash, "Input changed during assembly")
        sources[relative] = (path, record)
        return record

    native_bundle = add(bundle_path, "native-runtime-bundle.json", bundle_hash)
    add(receipt_path, "compiler-build-verified.json", receipt_hash)
    # 延续原清单顺序，同时要求恰好是 Core、Artifact 和唯一 SQLite 提供库。
    for library_id, library in libraries.items():
        relative = NATIVE[library_id]
        require(library["relativeFile"] == relative and
                library["dependencies"] == ([] if library_id == "SQLITE" else ["SQLITE"]),
                "Native library role or dependency mismatch")
        record = add(build / relative, relative, library["sha256"])
        require(record["bytes"] == library["bytes"] and record == verified[relative],
                "Postbuild receipt does not match actual files")
    for name in RUNTIMES:
        add(Path(config["toolchain"]) / "bin" / name, name)
    compiler_inputs = add(inputs_path, "compiler-build-inputs.json", inputs_file_hash)
    catalog_path = Path(config["source"]) / "engine/node-catalog.json"
    entries = [item for item in inputs["sourceFiles"] if item["logicalPath"] == "src/engine/node-catalog.json"]
    require(len(entries) == 1, "Missing catalog build input")
    catalog = add(catalog_path, "compiler-catalog.json", entries[0]["sha256"])
    runtimes = [register_runtime(runtime_build, add)]
    if webaudio_runtime is not None:
        require(runtimes[0]["runtimeProfileId"] == PROFILE, "The additional WebAudio profile requires a legacy primary pair")
        audio = register_runtime(webaudio_runtime, add)
        require(audio["runtimeProfileId"] == WEBAUDIO_PROFILE, "The additional pair must be WebAudio")
        runtimes.append(audio)
    if any(runtime["runtimeProfileId"] == WEBAUDIO_PROFILE for runtime in runtimes):
        # 固定构建动作必须确实把私有 WebAudio 编译分支链进已核验的 DLL。
        require(any(action["kind"] == "compile" and "src/artifact/abi.cpp" in action["inputPaths"]
                    and "-DGG_AUDIO_DEV=1" in action["arguments"] for action in inputs["actions"])
                and any(action["kind"] == "link" and NATIVE["ARTIFACT"] in action["arguments"]
                        and "generated/CMakeFiles/ggartifact.dir/artifact/h5/webaudio_compile.cpp.obj" in action["inputPaths"]
                        for action in inputs["actions"]),
                "WebAudio runtime requires an Artifact DLL with the native audio route linked")

    metadata = {"metadataVersion": "gg-compiler-component-1", "declarationKind": "build_declaration",
                "nativeBuildId": bundle["buildId"], "platform": bundle["platform"], "nativeBundle": native_bundle,
                "artifactAbi": "1.0", "artifactLibrary": sources[NATIVE["ARTIFACT"]][1],
                "artifactJsonProtocols": ["1.0"], "compilerBuild": compiler,
                "compilerBuildInputs": compiler_inputs, "compilerBuildInputsHash": inputs_hash,
                "catalog": {"catalogHash": inputs["catalogHash"], "hashPolicy": "gg-embedded-catalog-json-dump-1",
                            "file": catalog}, "runtimeProfiles": runtimes}
    wrapper = {"abi": "1.0", "target": "windows-x86_64", "buildId": bundle["buildId"],
               "entryLibrary": NATIVE["CORE"], "artifactLibrary": NATIVE["ARTIFACT"],
               "sqliteRuntime": {"name": NATIVE["SQLITE"], "version": "3.54.1",
                                 "sha256": libraries["SQLITE"]["sha256"][7:],
                                 "compileOptions": ["THREADSAFE=1", "OMIT_LOAD_EXTENSION", "DQS=0"],
                                 "consumers": [NATIVE["CORE"], NATIVE["ARTIFACT"]]},
               "files": [{"name": relative, "sha256": record["sha256"][7:]}
                         for relative, (_, record) in sources.items() if relative.endswith(".dll")]}
    return metadata, wrapper, sources


def check_ancestors(path):
    for directory in (path, *path.parents):
        try:
            details = directory.lstat()
        except FileNotFoundError:
            continue
        require(stat.S_ISDIR(details.st_mode) and not
                getattr(details, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT,
                "Redirected package directory")


def write_exclusive(path, contents):
    with path.open("xb") as stream:
        stream.write(contents)


def package(build, runtime_build, destination, webaudio_runtime=None):
    metadata, wrapper, sources = collect(build, runtime_build, webaudio_runtime)
    metadata_bytes = serialize(metadata, pretty=True)
    name = metadata["compilerBuildInputsHash"][7:] + "-" + digest(metadata_bytes)[7:23]
    destination = Path(os.path.abspath(destination))
    components = destination / "components"
    check_ancestors(components)
    components.mkdir(parents=True, exist_ok=True)
    check_ancestors(components)
    final = components / name
    partial = Path(tempfile.mkdtemp(prefix=".partial-", dir=components))
    try:
        installed = []
        for relative, (source, record) in sources.items():
            target = partial / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            with source.open("rb") as input_stream, target.open("xb") as output_stream:
                shutil.copyfileobj(input_stream, output_stream)
            require(descriptor(target, relative) == record and descriptor(source, relative) == record,
                    "Input changed while packaging")
            installed.append(record)
        for relative, contents in (("compiler-component.json", metadata_bytes),
                                   ("core-artifact.json", serialize(wrapper, pretty=True))):
            write_exclusive(partial / relative, contents)
            installed.append(descriptor(partial / relative, relative))
        installation = "component-installation.json"
        write_exclusive(partial / installation,
                        serialize({"schema": "gg-local-component-installation-1", "files": installed}, pretty=True))
        require(not os.path.lexists(final), "Component directory already exists; keep immutable installation")
        partial.rename(final)
        # 完整组件先发布；选择记录最后通过同一目录下的原子替换切换。
        active = {"schema": "gg-native-component-selection-1", "relativeRoot": f"components/{name}",
                  "installation": descriptor(final / installation, installation)}
        pending = destination / f".active-{uuid.uuid4()}.partial"
        write_exclusive(pending, serialize(active, pretty=True))
        try:
            pending.replace(destination / "active-component.json")
        finally:
            pending.unlink(missing_ok=True)
    finally:
        # 随机暂存目录属于当前作业；已发布目录不会通过此路径清理。
        if partial.exists():
            shutil.rmtree(partial)
    runtime = metadata["runtimeProfiles"][0]
    return {"component": name, "compilerBuild": metadata["compilerBuild"],
            "profileId": runtime["runtimeProfileId"], "profileHash": runtime["runtimeProfileHash"],
            "files": len(installed)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path, help="已验证的原生构建目录")
    parser.add_argument("runtime_build", type=Path, help="已生成运行时配对记录的 WASM 构建目录")
    parser.add_argument("destination", type=Path, help="私有组件安装目录")
    parser.add_argument("--webaudio-runtime", type=Path, help="随旧 WASM 档一起登记的 WebAudio 开发档构建目录")
    args = parser.parse_args()
    try:
        result = package(args.build, args.runtime_build, args.destination, args.webaudio_runtime)
    except (OSError, ValueError, KeyError, TypeError) as error:
        parser.exit(1, f"组件装配失败：{error}\n")
    print(serialize(result).decode("utf-8"))


if __name__ == "__main__":
    main()
