"""核对 Windows x64 H5 开发组件输入，组装供宿主另行授权的私有安装目录。"""

import argparse
from io import BytesIO
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from zipfile import ZIP_STORED, ZipFile, ZipInfo

sys.dont_write_bytecode = True
import package as h5


TOOLS = {"tools/h5/package.py": "packagerModule", "tools/h5/index.template.html": "siteTemplate",
         "artifact/h5/browser-host.template": "browserHost"}
RUNTIME_BINDINGS = {"runtimeInventory": "runtime-inventory.json", "runtimePairReceipt": "game-runtime.pair.json",
                    "runtimeJs": "game-runtime.js", "runtimeWasm": "game-runtime.wasm"}
ACTION = ["tools/h5/package.py", "--tool-root", "${toolRoot}", "--runtime", "${runtime}",
          "--artifact", "${artifact}", "--licenses", "${licenses}", "--ruleset", "${ruleset}",
          "--route-registration", "${routeRegistration}", "--output", "${output}",
          "--component-root", "${componentRoot}", "--registry-preimage", "${registryPreimage}",
          "--compile-proof", "${compileProof}", "--prepare-reply", "${prepareReply}", "--execute-reply", "${executeReply}"]
PROJECTION = "h5-native-export-installation.json"
VIEWS = {"buildBinding": "provenance/h5-build-binding.json", "packagerBuildInputs": "provenance/packager-build-inputs.json",
         "nativeSelectionRoot": "native-selection", "toolRoot": "tool", "runtime": "runtime", "licenses": "licenses",
         "ruleset": "provenance/target-ruleset.json", "routeRegistration": "provenance/route-registration.json",
         "registryPreimage": "provenance/public-registry.preimage.json", "interpreter": "python/python.exe",
         "entry": "tool/tools/h5/package.py"}


def collect_native(root, expected_runtime):
    # 冻结选择文件和它选中的实际文件。读取后再次核对选择与安装清单，避免装配过程中混代。
    selected_raw = h5.read_under(root, "active-component.json", h5.MIB)
    selected = h5.strict_json(selected_raw)
    parts, records, installation = h5.read_installed_component(root)
    h5.require(h5.read_under(root, "active-component.json", h5.MIB) == selected_raw
               and selected["installation"]["sha256"] == h5.digest(installation), "原生选择在组装期间变化")
    metadata = h5.strict_json(parts["compiler-component.json"])
    bundle = h5.strict_json(parts["native-runtime-bundle.json"])
    compiler_raw = parts["compiler-build-inputs.json"]
    compiler_data = h5.strict_json(compiler_raw)
    compiler_hash = h5.digest(h5.encode(compiler_data))
    compiler_build = "gg-compiler-1-" + compiler_hash[7:]
    receipt = h5.strict_json(parts["compiler-build-verified.json"])
    h5.require(compiler_data["schema"] == "gg-compiler-build-inputs-1" and compiler_data["catalogHash"] == h5.CATALOG
               and compiler_data["configuration"]["platform"] == "windows-x64"
               and receipt["schema"] == "gg-compiler-build-verified-1" and receipt["kind"] == "build_consistency"
               and receipt["compilerBuild"] == compiler_build and receipt["compilerBuildInputsHash"] == compiler_hash
               and metadata["metadataVersion"] == "gg-compiler-component-1" and metadata["compilerBuild"] == compiler_build
               and metadata["compilerBuildInputsHash"] == compiler_hash and metadata["artifactAbi"] == "1.0"
               and metadata["artifactJsonProtocols"] == ["1.0"] and metadata["platform"] == "windows-x64"
               and bundle["manifestVersion"] == "gg-native-runtime-bundle-2" and bundle["platform"] == "windows-x64"
               and bundle["buildId"] == metadata["nativeBuildId"] and metadata["nativeBundle"] == records["native-runtime-bundle.json"]
               and metadata["compilerBuildInputs"] == records["compiler-build-inputs.json"]
               and metadata["artifactLibrary"] == records["ggartifact.dll"], "原生组件回执或 ABI 身份不一致")
    expected_receipt, expected_roles = [], []
    for role, name in h5.WINDOWS_ROLES.items():
        h5.require(h5.windows_x64(parts[name]), f"原生库平台不符 {name}")
        expected_receipt.append(records[name])
        expected_roles.append({**records[name], "id": role, "dependencies": [] if role == "SQLITE" else ["SQLITE"]})
    h5.require(sorted(receipt["files"], key=lambda row: row["relativeFile"]) == sorted(expected_receipt, key=lambda row: row["relativeFile"])
               and sorted(bundle["libraries"], key=lambda row: row["id"]) == sorted(expected_roles, key=lambda row: row["id"])
               and compiler_build.encode() in parts["ggartifact.dll"]
               and all(h5.PUBLIC_E[7:].encode() in parts[name] for name in ("ggcore.dll", "ggartifact.dll")),
               "三库闭包或公开 E reader 身份不符")
    runtime, = metadata["runtimeProfiles"]
    h5.require((runtime["runtimeProfileId"], runtime["runtimeProfileHash"], runtime["runtimeBuild"], runtime["variant"],
                runtime["runtimeAbi"], runtime["runtimePortProtocol"], runtime["bundleFormat"], runtime["irVersion"], runtime["irRevision"])
               == (h5.PROFILE, h5.PROFILE_HASH, h5.RUNTIME_BUILD, "development", "1.1", "1.1", "gg-runtime-bundle-1", 1, 2),
               "原生选择未登记冻结的 2a 开发运行时")
    for key, name in RUNTIME_BINDINGS.items():
        declared = runtime[key]
        relative = declared["relativeFile"]
        h5.require(declared == records[relative] and parts[relative.lower()] == expected_runtime[f"runtime/{name}"],
                   f"原生安装运行时字节不一致 {name}")

    selection_dir = VIEWS["nativeSelectionRoot"]
    generation = selected["relativeRoot"]
    files = {f"{selection_dir}/active-component.json": selected_raw,
             f"{selection_dir}/{generation}/component-installation.json": installation}
    files.update({f"{selection_dir}/{generation}/{name}": parts[name.lower()] for name in records})
    fields = {"nativeSelectionSha256": h5.digest(selected_raw), "nativeInstallationSha256": h5.digest(installation)}
    compiler = {"compilerBuild": compiler_build, "compilerBuildInputs": h5.logical_descriptor("compiler-build-inputs.json", compiler_raw),
                "compilerModule": h5.logical_descriptor("ggartifact.dll", parts["ggartifact.dll"])}
    return files, fields, compiler


def python_files(root, inputs):
    # 只装实际运行打包入口所需的原生扩展，第三方 site-packages 与开发命令都留在源 SDK。
    names = ("python.exe", "python3.dll", "python313.dll", "vcruntime140.dll", "vcruntime140_1.dll", "LICENSE.txt",
             "DLLs/_hashlib.pyd", "DLLs/libcrypto-3.dll")
    contents = {f"python/{name}": h5.read_under(root, name, 64 * h5.MIB) for name in names}
    for name, data in contents.items():
        if not name.endswith(".txt"):
            h5.require(h5.windows_x64(data), f"解释器分发含非 x64 原生模块 {name}")
    tools = inputs["tools"]
    h5.require(isinstance(tools, list) and len(tools) == 1, "打包器解释器清单不是单个 CPython 入口")
    tool = tools[0]
    h5.require(tool == {"name": "python", "implementation": "cpython", "version": tool["version"],
                        **h5.descriptor("python.exe", contents[VIEWS["interpreter"]])}, "CPython 原文件与打包器身份不符")
    h5.require(tool["version"].startswith("3.13.") and "AMD64" in tool["version"], "当前私有解释器布局要求 CPython 3.13 x64")
    excluded = {"site-packages", "__pycache__", "ensurepip", "venv", "test", "tests", "idlelib"}
    lib = h5.directory(root / "Lib")
    modules = {}
    for current, directories, files in os.walk(lib, onerror=raise_walk_error):
        current = h5.directory(Path(current))
        directories[:] = sorted(name for name in directories if name not in excluded)
        for name in directories:
            h5.directory(current / name)
        for name in sorted(files):
            if name.endswith(".py"):
                source = current / name
                relative = source.relative_to(lib).as_posix()
                h5.check_path(relative)
                h5.require(relative.lower() not in modules, f"标准库路径重复 {relative}")
                modules[relative.lower()] = (relative, h5.read_file(source, 4 * h5.MIB))
    zip_bytes = BytesIO()
    with ZipFile(zip_bytes, "w", compression=ZIP_STORED) as archive:
        for relative, data in sorted(modules.values()):
            archive.writestr(ZipInfo(relative), data)
    contents["python/python313.zip"] = zip_bytes.getvalue()
    contents["python/python313._pth"] = b"python313.zip\nDLLs\n"
    return contents, tool


def raise_walk_error(error):
    raise error


def probe_python(root, tool):
    # 从组成后的实际路径启动，核解释器身份、隔离参数与实际扩展加载源。
    probe = ("import argparse, hashlib, json, pathlib, tempfile, sys, _hashlib; "
             "print(json.dumps({'implementation':sys.implementation.name,'version':sys.version,"
             "'paths':sys.path,'isolated':sys.flags.isolated,'noSite':sys.flags.no_site,'noBytecode':sys.flags.dont_write_bytecode,"
             "'hashlibExtension':_hashlib.__file__}))")
    interpreter = root / VIEWS["interpreter"]
    system = Path(os.environ["SystemRoot"]).resolve(strict=True)
    result = subprocess.run([str(interpreter), "-I", "-S", "-B", "-c", probe], cwd=root,
                            env={"SystemRoot": str(system), "WINDIR": str(system), "PATH": str(system / "System32")},
                            capture_output=True, check=False, timeout=20, creationflags=subprocess.CREATE_NO_WINDOW)
    h5.require(result.returncode == 0 and len(result.stdout) < 65536,
               f"私有 CPython 启动失败 {result.returncode}: {result.stderr[:512]!r}")
    actual = h5.strict_json(result.stdout)
    python = interpreter.parent
    h5.require(actual["implementation"] == tool["implementation"] and actual["version"] == tool["version"]
               and all(actual[key] == 1 for key in ("isolated", "noSite", "noBytecode"))
               and actual["paths"] == [str(python / part) for part in ("python313.zip", "DLLs")]
               and actual["hashlibExtension"] == str(python / "DLLs" / "_hashlib.pyd"),
               "实测 CPython 身份或导入路径越出冻结的运行时")


def stage(files, fields, target, python_tool):
    target = target.absolute()
    parent = h5.directory(target.parent)
    h5.require(target.name not in {"", ".", ".."} and not os.path.lexists(target), "请选择新的安装目录")
    rows = [h5.descriptor(path, data) for path, data in sorted(files.items())]
    names = set()
    with tempfile.TemporaryDirectory(prefix=".h5-install-", dir=parent) as tmp:
        root = Path(tmp) / "installation"
        root.mkdir()
        for row in rows:
            relative = row["path"]
            h5.check_path(relative.removesuffix("libc++.dll") + "libcpp.dll" if relative.endswith("/libc++.dll") else relative)
            h5.require(relative.lower() not in names, f"安装路径有大小写别名 {relative}")
            names.add(relative.lower())
            path = root / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            with path.open("xb") as file:
                file.write(files[relative])
            h5.require(h5.descriptor(relative, h5.read_file(path, row["bytes"])) == row, f"安装文件回读不符 {relative}")
        probe_python(root, python_tool)
        projection = h5.encode({"schema": "gg-h5-native-export-installation/1", "channel": "development",
                                "hostPlatform": "windows-x64", "launchPolicy": "windows-private-cpython-isolated-v1",
                                "action": "bound-prepare-execute", "files": rows, **VIEWS, **fields})
        with (root / PROJECTION).open("xb") as file:
            file.write(projection)
        h5.require(h5.read_file(root / PROJECTION, len(projection)) == projection, "安装投影回读不符")
        h5.rename_exclusive(root, target)
    # 只输出可交给独立安装流程核验的 pin 材料。此工具不写设备 Components 激活记录。
    return {"output": str(target), "projection": h5.descriptor(PROJECTION, projection),
            "fileCount": len(rows), "fileBytes": sum(row["bytes"] for row in rows)}


def assemble(args):
    h5.require(os.name == "nt", "此安装投影只支持 Windows x64")
    build_inputs = h5.read_explicit(args.packager_inputs, h5.MIB)
    inputs = h5.strict_json(build_inputs)
    h5.require(build_inputs == h5.encode(inputs) and inputs["format"] == "gg-h5-development-packager-inputs/1"
               and set(inputs) == {"format", "routeRegistrationHash", "sourceFiles", "tools", "actions"}
               and inputs["routeRegistrationHash"] == h5.ROUTE_REGISTRATION
               and inputs["actions"].count({"tool": "python", "argv": ACTION}) == 1,
               "参考打包器输入缺少现行 bound-prepare-execute 动作")
    tools = h5.directory(args.tool_root)
    sources = {path: h5.read_under(tools, path, h5.MIB) for path in TOOLS}
    runtime = h5.read_runtime(h5.directory(args.runtime))
    notices = h5.read_notices(h5.directory(args.licenses))
    license_index = h5.encode({"schema": "gg-h5-notice-index/1", "files": [h5.descriptor(path, data) for path, data in sorted(notices.items())]})
    rules_raw = h5.read_explicit(args.ruleset, h5.MIB)
    route_raw = h5.read_explicit(args.route_registration, h5.MIB)
    registry_raw = h5.read_explicit(args.registry_preimage, h5.MIB)
    rules = h5.strict_json(rules_raw)
    h5.require(rules.pop("sha256") == h5.RULESET and h5.digest(h5.encode(rules)) == h5.RULESET
               and h5.digest(route_raw) == h5.ROUTE_REGISTRATION and h5.digest(registry_raw) == h5.PUBLIC_E,
               "规则、路由或公开 E 预像与冻结身份不符")
    fixed = {VIEWS["ruleset"]: rules_raw, VIEWS["routeRegistration"]: route_raw}
    all_sources = {**sources, **runtime, **notices, **fixed, "licenses/notice-index.json": license_index}
    h5.require(inputs["sourceFiles"] == [h5.descriptor(path, raw) for path, raw in sorted(all_sources.items())],
               "参考打包器的工具、模板、运行时或许可源闭包与实物不符")
    native, fields, compiler = collect_native(h5.directory(args.native_selection), runtime)
    binding = h5.read_explicit(args.reference_binding, h5.MIB)
    expected = {"schema": "gg-h5-build-binding/1", "routeRegistrationHash": h5.ROUTE_REGISTRATION,
                "targetRulesetHash": h5.RULESET, "acceptedSnapshotRegistries": [h5.PUBLIC_E], **compiler,
                "packagerBuildHash": h5.digest(build_inputs),
                "packagerBuildInputs": h5.logical_descriptor(VIEWS["packagerBuildInputs"], build_inputs),
                "packagerModule": h5.logical_descriptor("tools/h5/package.py", sources["tools/h5/package.py"]),
                "browserHost": h5.logical_descriptor("game.js", sources["artifact/h5/browser-host.template"]),
                "siteTemplate": h5.logical_descriptor("index.html", sources["tools/h5/index.template.html"]),
                "licenseSet": h5.logical_descriptor("licenses/notice-index.json", license_index),
                "runtimePairDescriptorHash": h5.PAIR_HASH, "channel": "development", "hostPlatform": "windows-x64"}
    h5.require(binding == h5.encode(expected), "参考构建绑定未通过所有字段和规范字节的核对")
    python, tool = python_files(h5.directory(args.python), inputs)
    # worker 从 runtime/generated 读取 inventory，从 notices 原目录独立重建许可索引。
    runtime["runtime/generated/runtime-inventory.json"] = runtime.pop("runtime/runtime-inventory.json")
    files = {**fixed, **runtime, **notices, **native, **python,
             **{f"{VIEWS['toolRoot']}/{path}": raw for path, raw in sources.items()},
             VIEWS["buildBinding"]: binding, VIEWS["packagerBuildInputs"]: build_inputs,
             VIEWS["registryPreimage"]: registry_raw, "provenance/notice-index.json": license_index}
    return stage(files, fields, args.output, tool)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("tool-root", "runtime", "licenses", "ruleset", "route-registration", "native-selection",
                 "registry-preimage", "python", "reference-binding", "packager-inputs", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    try:
        print(h5.encode(assemble(parser.parse_args())).decode("utf-8"))
    except (OSError, ValueError, KeyError, TypeError, AttributeError, subprocess.SubprocessError) as error:
        parser.exit(1, f"H5 开发安装组装失败：{error}\n")


if __name__ == "__main__":
    main()
