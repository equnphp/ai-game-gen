"""用已选 MSVC 工具和本机资产生产 v3 原生 H5 开发安装及包外 pin。"""

import argparse
import ctypes
import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import tomllib

import assemble_installation as previous
import package as h5


ENTRY = "bin/gg-h5-packager.exe"
TARGET = "x86_64-pc-windows-msvc"
ACTION = [ENTRY, "--pack-h5-v1", "--installation", "${installation}", "--artifact", "${artifact}",
          "--compile-proof", "${compileProof}", "--prepare-reply", "${prepareReply}",
          "--execute-reply", "${executeReply}", "--output", "${output}"]
FIELDS = {key: value for key, value in previous.VIEWS.items() if key != "interpreter"}
FIELDS["entry"] = ENTRY


def local_file(path):
    path = path.absolute()
    h5.directory(path.parent)
    info = path.lstat()
    h5.require(stat.S_ISREG(info.st_mode) and not info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
               f"工具链输入不是常规文件: {path}")
    return path


def descriptor(path, logical):
    # 预像覆盖实际文件字节。SDK 工具链文件只登记摘要，无需装进玩家包或设备组件。
    digest = hashlib.sha256()
    length = 0
    with local_file(path).open("rb") as stream:
        before = os.fstat(stream.fileno())
        while block := stream.read(h5.MIB):
            length += len(block)
            digest.update(block)
        after = os.fstat(stream.fileno())
        h5.require(length == before.st_size == after.st_size and before.st_mtime_ns == after.st_mtime_ns,
                   f"工具链输入读取期间变化: {logical}")
    return {"path": logical, "bytes": length, "sha256": "sha256:" + digest.hexdigest()}


def invoke(argv, cwd, env):
    reply = subprocess.run(argv, cwd=cwd, env=env, shell=False, capture_output=True, timeout=600, check=False)
    h5.require(reply.returncode == 0, (reply.stdout + reply.stderr)[-6000:].decode("utf-8", errors="replace"))
    return reply.stdout.decode("utf-8", errors="replace").strip()


def build(args, sources, action, scratch):
    project = h5.directory(Path(__file__).parent / "native_packager")
    cargo, rustc, linker = map(local_file, (args.cargo, args.rustc, args.linker))
    cargo_home = h5.directory(args.cargo_home)
    cache = h5.directory(args.crate_cache)
    libraries = [h5.directory(value) for value in args.lib_dir]
    system = h5.directory(Path(os.environ["SystemRoot"]))
    temp = scratch / "temp"
    temp.mkdir()
    environment = {"CARGO_HOME": str(cargo_home), "CARGO_TARGET_DIR": str(scratch / "target"), "RUSTC": str(rustc),
                   "CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER": str(linker), "CARGO_ENCODED_RUSTFLAGS": "-C\x1ftarget-feature=+crt-static",
                   "PATH": os.pathsep.join(map(str, (rustc.parent, linker.parent, system / "System32"))),
                   "LIB": os.pathsep.join(map(str, libraries)), "SystemRoot": str(system), "WINDIR": str(system),
                   "TEMP": str(temp), "TMP": str(temp), "CARGO_INCREMENTAL": "0"}
    def version(argv):
        return invoke([str(arg) for arg in argv], project, environment)

    rust_version = version([rustc, "-vV"])
    rust_release = next(row.partition(": ")[2] for row in rust_version.splitlines() if row.startswith("release:"))
    h5.require(rust_release == "1.100.0" and f"host: {TARGET}" in rust_version, "冻结 Rust 工具链版本或平台不符")
    linker_help = subprocess.run([str(linker), "/?"], cwd=project, env=environment, shell=False,
                                 capture_output=True, timeout=20, check=False)
    linker_report = re.search(rb"Microsoft \(R\) Incremental Linker Version [0-9.]+", linker_help.stdout + linker_help.stderr)
    h5.require(linker_report is not None, "无法读取指定 MSVC linker 版本")
    host_tools = [{"name": name, "version": report, **descriptor(path, f"tools/{name}.exe")}
                  for name, path, report in (("cargo", cargo, version([cargo, "--version"])),
                                             ("rustc", rustc, rust_version), ("link", linker, linker_report.group().decode("ascii")))]
    build_argv = ["build", "--release", "--locked", "--offline", "--target", TARGET]
    config = h5.encode({"schema":"gg-h5-native-build-config/1","target":TARGET,"cargoArgv":build_argv,
                        "rustcArgs":["-C","target-feature=+crt-static"],"linker":"tools/link.exe","crt":"static",
                        "environment":{"CARGO_HOME":"selected offline store","CARGO_TARGET_DIR":"owned temp target",
                                       "RUSTC":"tools/rustc.exe","CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER":"tools/link.exe",
                                       "CARGO_ENCODED_RUSTFLAGS":["-C","target-feature=+crt-static"],
                                       "PATH":["rust tool bin","MSVC linker bin","System32"],
                                       "LIB":[f"sdk-lib/{index}" for index, _ in enumerate(libraries)], "TEMP":"owned temp", "TMP":"owned temp",
                                       "SystemRoot":"Windows","WINDIR":"Windows","CARGO_INCREMENTAL":"0"}})
    sources["build/native-build-config.json"] = config
    for path in sorted(project.glob("src/*.rs")) + [project / "Cargo.toml", project / "Cargo.lock"]:
        sources[f"native_packager/{path.relative_to(project).as_posix()}"] = h5.read_explicit(path, h5.MIB)
    rows = [h5.descriptor(name, data) for name, data in sources.items()]
    lock = tomllib.loads(sources["native_packager/Cargo.lock"].decode("utf-8"))
    for crate in lock["package"]:
        if "source" not in crate:
            continue
        h5.require(crate["source"] == "registry+https://github.com/rust-lang/crates.io-index", "Cargo.lock 必须只用封存的 crates.io 缓存")
        filename = f"{crate['name']}-{crate['version']}.crate"
        row = descriptor(cache / filename, f"crates/{filename}")
        h5.require(row["sha256"] == "sha256:" + crate["checksum"], f"Cargo 依赖摘要不一致: {filename}")
        rows.append(row)
    stdlib = h5.directory(rustc.parent.parent / "lib" / "rustlib" / TARGET / "lib")
    runtime_inputs = [path for path in sorted(stdlib.iterdir()) if path.is_file() and path.suffix in {".rlib", ".lib", ".rmeta", ".dll"}]
    h5.require(runtime_inputs, "Rust 目标标准库输入缺失")
    rows.extend(descriptor(path, f"rust-stdlib/{path.name}") for path in runtime_inputs)
    for tool, component in ((rustc, "rust-driver"), (linker, "linker-dependencies")):
        for path in sorted(tool.parent.glob("*.dll")):
            rows.append(descriptor(path, f"{component}/{path.name}"))
    for index, lib in enumerate(libraries):
        rows.extend(descriptor(path, f"sdk-lib/{index}/{path.name}") for path in sorted(lib.glob("*.lib")))
    inputs = h5.encode({"format":"gg-h5-native-packager-inputs/1","routeRegistrationHash":h5.ROUTE_REGISTRATION,
                        "sourceFiles":sorted(rows,key=lambda row: row["path"]),"tools":host_tools,"actions":[action]})
    # 构建身份在真正 Cargo 调用前定稿，EXE 和输出回执均不参与自身预像。
    invoke([str(cargo), *build_argv], project, environment)
    exe = h5.read_explicit(scratch / "target" / TARGET / "release" / "gg-h5-packager.exe", 32*h5.MIB)
    h5.require(h5.windows_x64(exe), "打包器产物不是原生 Windows x64 PE32+")
    return inputs, exe, config, system


def system_imports(raw, system):
    # 从实际最终 PE 独立读普通和 delay 表。入口的 LPAC 资格须另由真实启动证明。
    def uint(at, size=4):
        h5.require(0 <= at <= len(raw)-size, "PE 导入表被截断")
        return int.from_bytes(raw[at:at+size], "little")

    pe = uint(60)
    opt = pe + 24
    sections = opt + uint(pe+20,2)
    count = uint(pe+6,2)
    h5.require(1 <= count <= 96 and uint(opt+108) >= 14, "PE 缺少常规/延迟导入目录")
    views = [(uint(section+12),uint(section+16),uint(section+20))
             for section in range(sections,sections+count*40,40)]

    def off(rva):
        for start,size,offset in views:
            if start <= rva < start+size:
                return offset+rva-start
        raise ValueError("PE 导入 RVA 不可映射")

    def table(index, stride, name_at):
        rva, size = uint(opt+112+index*8),uint(opt+116+index*8)
        if rva == 0 and size == 0:
            return []
        h5.require(rva and size >= stride and size <= 65536,"PE 导入目录形状不符")
        begin = off(rva)
        names = set()
        for pos in range(begin,begin+size-stride+1,stride):
            fields = [uint(pos+i) for i in range(0,stride,4)]
            if not any(fields):
                return sorted(names)
            h5.require(index != 13 or fields[0] == 1,"仅接受 RVA 延迟导入")
            ptr = off(fields[name_at//4])
            end = raw.find(b"\0",ptr,ptr+256)
            name = raw[ptr:end].decode("ascii").lower()
            h5.require(end > ptr and re.fullmatch(r"[a-z0-9_.-]+\.dll",name) and name not in names,"PE 导入模块名无效")
            names.add(name)
        raise ValueError("PE 导入目录缺少终止项")

    def modules(names):
        result = []
        module_name = ctypes.WinDLL("kernel32", winmode=0x800).GetModuleFileNameW
        module_name.argtypes = [ctypes.c_void_p,ctypes.c_wchar_p,ctypes.c_uint]
        module_name.restype = ctypes.c_uint
        for name in names:
            resolved = system / "System32" / name
            api_schema = None
            if name.startswith(("api-ms-win-","ext-ms-win-")):
                module = ctypes.WinDLL(name,winmode=0x800)
                buffer = ctypes.create_unicode_buffer(32768)
                length = module_name(module._handle,buffer,len(buffer))
                h5.require(0 < length < len(buffer),f"API-set 无实际系统绑定: {name}")
                resolved = Path(buffer.value)
                h5.require(resolved.parent == system / "System32",f"API-set 指向非 System32 模块: {name}")
                api_schema = descriptor(system/"System32"/"ApiSetSchema.dll","System32/ApiSetSchema.dll")
            data = h5.read_explicit(resolved, 64*h5.MIB)
            h5.require(h5.windows_x64(data),f"系统导入不是本机 x64 PE: {name}")
            row = {"importName":name,"resolvedModule":h5.descriptor("System32/" + resolved.name,data)}
            if api_schema is not None:
                row["apiSetSchema"] = api_schema
            result.append(row)
        return result

    return h5.encode({"schema":"gg-h5-native-packager-imports/1","module":h5.descriptor(ENTRY,raw),
                      "ordinary":modules(table(1,20,12)),"delay":modules(table(13,32,4))})


def stage(target, files, fields):
    target = target.absolute()
    parent = h5.directory(target.parent)
    h5.require(not os.path.lexists(target), "请选择新的 v3 组件目录")
    rows = [h5.descriptor(path, data) for path, data in sorted(files.items())]
    h5.require(len({row["path"].lower() for row in rows}) == len(rows), "组件路径有大小写别名")
    projection = h5.encode({"schema":"gg-h5-native-export-installation/3","channel":"development","hostPlatform":"windows-x64",
                            "launchPolicy":"windows-native-lpac-zero-v1","action":"native-bound-prepare-execute-v1",
                            "files":rows,**FIELDS,**fields})
    with tempfile.TemporaryDirectory(prefix=".h5-native-v3-",dir=parent) as tmp:
        root = Path(tmp) / "component"
        root.mkdir()
        for row in rows:
            path = root / row["path"]
            path.parent.mkdir(parents=True,exist_ok=True)
            with path.open("xb") as output:
                output.write(files[row["path"]])
            h5.require(h5.descriptor(row["path"],h5.read_file(path,row["bytes"])) == row,"安装文件回读不符")
        with (root / previous.PROJECTION).open("xb") as output:
            output.write(projection)
        h5.require(h5.read_file(root / previous.PROJECTION,len(projection)) == projection,"安装投影回读不符")
        h5.rename_exclusive(root,target)
    return {"output":str(target),"projection":h5.descriptor(previous.PROJECTION,projection),"fileCount":len(rows)}


def assemble(args):
    tools = h5.directory(args.tool_root)
    host = h5.read_under(tools,"artifact/h5/browser-host.template",h5.MIB)
    html = h5.read_under(tools,"tools/h5/index.template.html",h5.MIB)
    rules_raw, route, registry, action_raw = (h5.read_explicit(path,h5.MIB) for path in
        (args.ruleset,args.route_registration,args.registry_preimage,args.action_lock))
    rules = h5.strict_json(rules_raw)
    h5.require(rules.pop("sha256") == h5.RULESET and h5.digest(h5.encode(rules)) == h5.RULESET
               and h5.digest(route) == h5.ROUTE_REGISTRATION and h5.digest(registry) == h5.PUBLIC_E,"不支持规则、路由或 E 注册身份")
    action_lock = h5.strict_json(action_raw)
    action = {"tool":"gg-h5-packager","argv":ACTION}
    h5.require(action_lock["format"] == "gg-h5-native-packager-action-lock/1" and action_lock["action"] == action
               and action_lock["launchPolicy"] == "windows-native-lpac-zero-v1" and action_lock["tokenCapabilities"] == [],"独立动作锁不符")
    runtime = h5.read_runtime(h5.directory(args.runtime))
    native, fields, compiler = previous.collect_native(h5.directory(args.native_selection),runtime)
    notices = h5.read_notices(h5.directory(args.licenses))
    license_index = h5.encode({"schema":"gg-h5-notice-index/1","files":[h5.descriptor(path,data) for path,data in sorted(notices.items())]})
    actual = {"artifact/h5/browser-host.template":host,"tools/h5/index.template.html":html,
              FIELDS["ruleset"]:rules_raw,FIELDS["routeRegistration"]:route}
    sources = {**actual,**runtime,**notices,"licenses/notice-index.json":license_index,"build/native-packager-action.json":action_raw}
    parent = h5.directory(args.build_work_parent)
    with tempfile.TemporaryDirectory(prefix="h5-native-build-",dir=parent) as temporary:
        inputs, exe, config, system = build(args,sources,action,Path(temporary))
    binding = h5.encode({"schema":"gg-h5-build-binding/1","routeRegistrationHash":h5.ROUTE_REGISTRATION,"targetRulesetHash":h5.RULESET,
               "acceptedSnapshotRegistries":[h5.PUBLIC_E],**compiler,"packagerBuildHash":h5.digest(inputs),
               "packagerBuildInputs":h5.logical_descriptor(FIELDS["packagerBuildInputs"],inputs),"packagerModule":h5.logical_descriptor(ENTRY,exe),
               "browserHost":h5.logical_descriptor("game.js",host),"siteTemplate":h5.logical_descriptor("index.html",html),
               "licenseSet":h5.logical_descriptor("licenses/notice-index.json",license_index),"runtimePairDescriptorHash":h5.PAIR_HASH,
               "channel":"development","hostPlatform":"windows-x64"})
    runtime["runtime/generated/runtime-inventory.json"] = runtime.pop("runtime/runtime-inventory.json")
    files = {**runtime,**native,**notices,ENTRY:exe,"tool/artifact/h5/browser-host.template":host,"tool/tools/h5/index.template.html":html,
             FIELDS["ruleset"]:rules_raw,FIELDS["routeRegistration"]:route,FIELDS["registryPreimage"]:registry,
             FIELDS["buildBinding"]:binding,FIELDS["packagerBuildInputs"]:inputs,"provenance/native-build-config.json":config,
             "provenance/native-packager-action.json":action_raw,"provenance/native-packager-imports.json":system_imports(exe,system)}
    return stage(args.output, files, fields)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("tool-root","runtime","licenses","ruleset","route-registration","registry-preimage","action-lock","native-selection",
                 "cargo","rustc","linker","cargo-home","crate-cache","build-work-parent","output"):
        parser.add_argument("--"+flag,type=Path,required=True)
    parser.add_argument("--lib-dir",type=Path,action="append",required=True)
    try:
        print(h5.encode(assemble(parser.parse_args())).decode("utf-8"))
    except (OSError,ValueError,TypeError,KeyError,AttributeError,StopIteration,subprocess.SubprocessError) as error:
        parser.exit(1,f"H5 native installation: {error}\n")


if __name__ == "__main__":
    main()
