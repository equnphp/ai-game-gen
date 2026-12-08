"""读取组装器 Ninja 编译依赖；闭包未核实前禁止生成可激活身份。"""

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys


def describe(path, root):
    # 工作区文件按相对路径登记，避免把绝对工作区位置作为源码身份。
    resolved = path.resolve(strict=True)
    logical = "src/" + resolved.relative_to(root).as_posix()
    data = resolved.read_bytes()
    return {"path": logical, "bytes": len(data),
            "sha256": "sha256:" + hashlib.sha256(data).hexdigest()}


def report(ninja, build, *arguments):
    process = subprocess.run([str(ninja), "-C", str(build), "-t", *arguments],
                             capture_output=True, check=True)
    return process.stdout.decode("utf-8", "strict")


def tool_inventory(build, ninja):
    # 按实际编译动作与配置登记工具；此草稿还不能证明完整链接闭包。
    cache = {}
    for line in (build / "CMakeCache.txt").read_text(encoding="utf-8").splitlines():
        match = re.fullmatch(r"([^/#:]+):[^=]+=(.*)", line)
        if match:
            cache[match[1]] = match[2]
    roles = {"ninja": ninja, "python": Path(sys.executable)}
    for name, key in (("archiver", "CMAKE_AR"), ("ranlib", "CMAKE_RANLIB"),
                      ("linker", "CMAKE_LINKER"), ("cmake", "CMAKE_COMMAND")):
        if key not in cache:
            raise ValueError("缺少工具配置：" + key)
        roles[name] = Path(cache[key])
    for row in json.loads(report(ninja, build, "compdb")):
        output = row.get("output", "").replace("\\", "/")
        if not output.startswith(("CMakeFiles/gg_android_player_unsigned.dir/",
                                  "CMakeFiles/gg_android_player_assembler.dir/")):
            continue
        if not output.endswith((".o", ".obj")):
            continue
        match = re.match(r'^\s*(?:"([^"]+)"|(\S+))', row.get("command", ""))
        if not match:
            raise ValueError("无法确定编译器：" + output)
        name = "c_compiler" if row.get("file", "").endswith(".c") else "cxx_compiler"
        program = Path(match[1] or match[2]).resolve(strict=True)
        if name in roles and roles[name] != program:
            raise ValueError("同一工具角色对应不同可执行文件：" + name)
        roles[name] = program
    if not {"c_compiler", "cxx_compiler"}.issubset(roles):
        raise ValueError("缺少 C 或 C++ 编译动作")
    records = []
    for role, path in sorted(roles.items()):
        path = path.resolve(strict=True)
        version = subprocess.run([str(path), "--version"], capture_output=True, check=True).stdout.decode("utf-8")
        if not version.strip():
            raise ValueError("工具版本为空：" + role)
        records.append({"role": role, "version": version,
                        "sha256": "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest()})
    return records


def windows_words(command):
    # 按 Microsoft CRT 规则拆分 Ninja 的编译命令，保留实际参数顺序。
    result = []
    i = 0
    while i < len(command):
        if command[i].isspace():
            i += 1
            continue
        word = []
        quoted = False
        while i < len(command) and (quoted or not command[i].isspace()):
            start = i
            while i < len(command) and command[i] == "\\":
                i += 1
            count = i - start
            if i < len(command) and command[i] == '"':
                word.append("\\" * (count // 2))
                if count % 2:
                    word.append('"')
                else:
                    quoted = not quoted
                i += 1
            else:
                word.append("\\" * count)
                if i < len(command):
                    word.append(command[i])
                    i += 1
        if quoted:
            raise ValueError("编译命令引号未闭合")
        result.append("".join(word))
    return result


def trace_link(build, ninja):
    # 只重放 Ninja 给出的链接动作；trace 数据仍须逐项解析及核对后才能签发身份。
    commands = report(ninja, build, "commands", "gg_android_player_assembler").splitlines()
    if not commands:
        raise ValueError("缺少组装器链接动作")
    wrapper = re.fullmatch(r'.*?cmd\.exe\s+/C\s+"cd \. && (.+) && cd \."', commands[-1], re.I)
    if not wrapper:
        raise ValueError("不支持的 Ninja 链接命令包装")
    command = windows_words(wrapper[1])
    if not command or "-shared" not in command or "-o" not in command:
        raise ValueError("Ninja 未报告预期的共享模块链接命令")
    output = command[command.index("-o") + 1]
    if output not in ("gg_android_player_assembler.dll", "libgg_android_player_assembler.so"):
        raise ValueError("链接目标不是预期的组装器模块")
    # 跟踪写入独立文件，不能覆盖正式模块或正式导入库。
    command[command.index("-o") + 1] = "trace-" + output
    command = [("-Wl,--out-implib,trace-gg_android_player_assembler.dll.a"
                if arg.startswith("-Wl,--out-implib,") else arg) for arg in command]
    # 当前 llvm-mingw 的 COFF lld 不接受 --trace；其 verbose 报告记录实际读取项。
    flag = "-Wl,-verbose" if output.endswith(".dll") else "-Wl,--trace"
    proc = subprocess.run(command + [flag], cwd=build, capture_output=True)
    if proc.returncode:
        raise ValueError("链接跟踪失败：" + proc.stderr.decode("utf-8", "replace"))
    return {"output": output, "flag": flag, "trace": proc.stdout.decode("utf-8", "strict"),
            "diagnostics": proc.stderr.decode("utf-8", "strict")}


def trace_inputs(root, build, ninja):
    # 归档成员由实际归档文件原字节绑定；此数据仍不代表整个身份闭包已完成。
    result = trace_link(build, ninja)
    cache = (build / "CMakeCache.txt").read_text(encoding="utf-8")
    match = re.search(r"^CMAKE_LINKER:[^=]+=(.+)$", cache, re.M)
    if not match:
        raise ValueError("缺少链接器路径")
    tool_root = Path(match[1].strip()).resolve(strict=True).parent.parent
    roots = sorted(((build, "generated"), (root, "src"), (tool_root, "tool/toolchain")),
                   key=lambda item: len(str(item[0])), reverse=True)
    if result["output"].endswith(".dll"):
        lines = re.findall(r"^ld\.lld: Reading (.+)\r?$", result["diagnostics"], re.M)
    else:
        lines = result["trace"].splitlines()
    if not lines:
        raise ValueError("链接器没有报告实际输入")
    files = {}
    archives = {}
    for line in lines:
        # lld 的 .a(member.o) 表示从归档中提取成员，需绑定实际归档。
        value = re.sub(r"(?i)(\.a)\([^\r\n()]+\)$", r"\1", line.strip())
        path = Path(value)
        path = path if path.is_absolute() else build / path
        if not path.exists() and path.suffix.lower() == ".a":
            # COFF lld 对归档成员只报告 basename，必须对应此前唯一的完整归档路径。
            matches = archives.get(path.name.casefold(), set())
            if len(matches) != 1:
                raise ValueError("无法唯一确定归档成员来源：" + str(path))
            path = next(iter(matches))
        path = path.resolve(strict=True)
        if not path.is_file():
            raise ValueError("链接输入不是文件：" + str(path))
        for base, prefix in roots:
            if path.is_relative_to(base):
                logical = prefix + "/" + path.relative_to(base).as_posix()
                break
        else:
            raise ValueError("链接输入不在登记的工作区或工具包：" + str(path))
        data = path.read_bytes()
        files[logical] = {"path": logical, "bytes": len(data),
                          "sha256": "sha256:" + hashlib.sha256(data).hexdigest()}
        if path.suffix.lower() == ".a":
            archives.setdefault(path.name.casefold(), set()).add(path)
    # 导出清单是链接参数中的输入，部分链接器不会在 trace 中单列它。
    export_file = root / "native/artifact/android_player" / ("assembler.def" if result["output"].endswith(".dll") else "assembler.exports")
    item = describe(export_file, root)
    files[item["path"]] = item
    return {"draft": True, "flag": result["flag"], "files": [files[key] for key in sorted(files)]}


def archive_action(root, build, ninja):
    # 只接受可识别的静态库归档动作；缺失响应文件时拒绝猜测对象清单。
    commands = report(ninja, build, "commands", "gg_android_player_assembler").splitlines()
    candidates = []
    for line in commands:
        wrapper = re.fullmatch(r'.*?cmd\.exe\s+/C\s+"cd \. && (.+) && cd \."', line, re.I)
        if not wrapper:
            continue
        for segment in wrapper[1].split(" && "):
            words = windows_words(segment)
            if words and re.search(r"llvm-ar(?:\.exe)?$", words[0], re.I):
                candidates.append(words)
    if len(candidates) != 1:
        raise ValueError("无法唯一确定静态库归档动作")
    argv = candidates[0]
    if len(argv) < 4 or argv[1] not in ("qc", "rc") or argv[2] != "libgg_android_player_unsigned.a":
        raise ValueError("不支持的归档动作")
    tool = Path(argv[0]).resolve(strict=True)
    tool_root = tool.parent.parent
    files = {}

    def add(value):
        path = Path(value)
        path = (path if path.is_absolute() else build / path).resolve(strict=True)
        if not path.is_relative_to(build) or not path.is_file():
            raise ValueError("归档输入不在构建目录中：" + str(path))
        name = "generated/" + path.relative_to(build).as_posix()
        data = path.read_bytes()
        files[name] = {"path": name, "bytes": len(data), "sha256": "sha256:" + hashlib.sha256(data).hexdigest()}
        return path

    for operand in argv[3:]:
        if operand.startswith("@"):
            rsp = add(operand[1:])
            members = windows_words(rsp.read_text(encoding="utf-8"))
            if not members or any(member.startswith("@") for member in members):
                raise ValueError("空或嵌套归档响应文件")
            for member in members:
                add(member)
        else:
            add(operand)
    items = [files[key] for key in sorted(files)]
    raw = json.dumps(items, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    normalized = ["tool/toolchain/" + tool.relative_to(tool_root).as_posix(), argv[1], "generated/" + argv[2]]
    for operand in argv[3:]:
        prefix = "@" if operand.startswith("@") else ""
        value = operand[1:] if prefix else operand
        path = Path(value)
        path = (path if path.is_absolute() else build / path).resolve(strict=True)
        normalized.append(prefix + "generated/" + path.relative_to(build).as_posix())
    return {"draft": True, "action": {"output": "generated/" + argv[2], "role": "archiver", "argv": normalized,
            "inputClosureSha256": "sha256:" + hashlib.sha256(raw).hexdigest()}, "inputs": items}


def compile_actions(root, build, ninja):
    # 此入口只产出编译动作草稿；归档、链接及系统库尚须单独核对。
    rows = json.loads(report(ninja, build, "compdb"))
    cache = (build / "CMakeCache.txt").read_text(encoding="utf-8")
    match = re.search(r"^CMAKE_LINKER:[^=]+=(.+)$", cache, re.M)
    if not match:
        raise ValueError("缺少链接器工具包路径")
    tool_root = Path(match[1].strip()).resolve(strict=True).parent.parent
    roots = sorted(((build, "generated"), (root, "src"), (tool_root, "tool/toolchain")),
                   key=lambda row: len(str(row[0])), reverse=True)

    def normalize(value):
        text = value.replace("\\", "/")
        for base, alias in roots:
            base_text = str(base).replace("\\", "/").rstrip("/")
            text = re.sub(re.escape(base_text) + r"(?=/|$)", alias, text, flags=re.I)
        if re.search(r"(?:^|[=,:])(?:[A-Za-z]:/|//)", text):
            raise ValueError("参数包含未登记绝对路径：" + text)
        return text

    def descriptor(path):
        data = path.read_bytes()
        return {"path": normalize(str(path)), "bytes": len(data),
                "sha256": "sha256:" + hashlib.sha256(data).hexdigest()}

    actions = []
    for row in rows:
        output = row.get("output", "").replace("\\", "/")
        if not output.startswith(("CMakeFiles/gg_android_player_unsigned.dir/",
                                  "CMakeFiles/gg_android_player_assembler.dir/")):
            continue
        if not output.endswith((".o", ".obj")):
            continue
        argv = windows_words(row["command"])
        if not argv or any(arg.startswith("@") for arg in argv):
            raise ValueError("编译响应文件尚未核对：" + output)
        deps = report(ninja, build, "deps", output).splitlines()
        if not deps or "(VALID)" not in deps[0]:
            raise ValueError("编译依赖不存在或已过期：" + output)
        inputs = {}
        for dep in deps[1:]:
            if not dep.strip():
                continue
            path = Path(dep.strip())
            path = (path if path.is_absolute() else build / path).resolve(strict=True)
            if path == build / "generated" / "apk-assembler-build-id.hpp":
                continue
            item = descriptor(path)
            inputs[item["path"]] = item
        # clang 驱动可能自动加载配置文件，该文件不一定出现在 depfile 中。
        version = subprocess.run([argv[0], "--version"], capture_output=True, check=True).stdout.decode("utf-8", "strict")
        for cfg in re.findall(r"^Configuration file:\s*(.+?)\s*$", version, re.M):
            config = Path(cfg).resolve(strict=True)
            if not config.is_relative_to(tool_root):
                raise ValueError("编译器配置不在工具包：" + str(config))
            item = descriptor(config)
            inputs[item["path"]] = item
        if not inputs:
            raise ValueError("编译动作缺少输入：" + output)
        canonical = json.dumps([inputs[key] for key in sorted(inputs)], ensure_ascii=False,
                               sort_keys=True, separators=(",", ":")).encode("utf-8")
        normalized_args = []
        for index, value in enumerate(argv):
            if index and argv[index - 1] in ("-MT", "-MF", "-o") and not Path(value).is_absolute():
                normalized_args.append("generated/" + value.replace("\\", "/"))
            else:
                normalized_args.append(normalize(value))
        actions.append({"output": "generated/" + output,
                        "role": "c_compiler" if row.get("file", "").endswith(".c") else "cxx_compiler",
                        "argv": normalized_args,
                        "inputClosureSha256": "sha256:" + hashlib.sha256(canonical).hexdigest()})
    if not actions:
        raise ValueError("未发现编译动作")
    return sorted(actions, key=lambda row: row["output"])


def inspect(root, build, ninja, abi, contract):
    root = root.resolve(strict=True)
    build = build.resolve(strict=True)
    ninja = ninja.resolve(strict=True)
    abi = abi.resolve(strict=True)
    contract = contract.resolve(strict=True)
    if not (build / "build.ninja").is_file():
        raise ValueError("构建目录缺少 build.ninja")
    compdb = json.loads(report(ninja, build, "compdb"))
    targets = ("CMakeFiles/gg_android_player_unsigned.dir/",
               "CMakeFiles/gg_android_player_assembler.dir/")
    files = {}
    outputs = []
    for row in compdb:
        output = row.get("output", "").replace("\\", "/")
        if not output.startswith(targets) or not output.endswith((".o", ".obj")):
            continue
        deps = report(ninja, build, "deps", output).splitlines()
        if not deps or "(VALID)" not in deps[0]:
            raise ValueError("编译依赖不存在或已过期：" + output)
        outputs.append(output)
        for name in deps[1:]:
            candidate = Path(name.strip())
            if not candidate.is_absolute():
                candidate = build / candidate
            candidate = candidate.resolve(strict=True)
            if candidate.is_relative_to(root) and not candidate.is_relative_to(build):
                item = describe(candidate, root)
                files[item["path"]] = item
    if not outputs:
        raise ValueError("未发现组装器编译动作")
    return {
        "draft": True,
        "abiContractSha256": "sha256:" + hashlib.sha256(abi.read_bytes()).hexdigest(),
        "contractSha256": "sha256:" + hashlib.sha256(contract.read_bytes()).hexdigest(),
        "compileOutputs": sorted(outputs),
        "repositoryInputs": [files[key] for key in sorted(files)],
    }


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False).encode("utf-8")


def checksum(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def link_action(root, build, ninja, inputs):
    commands = report(ninja, build, "commands", "gg_android_player_assembler").splitlines()
    wrapper = re.fullmatch(r'.*?cmd\.exe\s+/C\s+"cd \. && (.+) && cd \."', commands[-1], re.I)
    if not wrapper:
        raise ValueError("未知链接包装")
    argv = windows_words(wrapper[1])
    if any(value.startswith("@") for value in argv):
        raise ValueError("链接响应文件尚未核对")
    cache = (build / "CMakeCache.txt").read_text(encoding="utf-8")
    linker = re.search(r"^CMAKE_LINKER:[^=]+=(.+)$", cache, re.M)
    if not linker:
        raise ValueError("缺少链接器")
    tool_root = Path(linker[1].strip()).resolve(strict=True).parent.parent
    roots = sorted(((build, "generated"), (root, "src"), (tool_root, "tool/toolchain")),
                   key=lambda item: len(str(item[0])), reverse=True)

    def normalize(value):
        value = value.replace("\\", "/")
        for base, prefix in roots:
            value = re.sub(re.escape(str(base).replace("\\", "/").rstrip("/")) + r"(?=/|$)",
                           prefix, value, flags=re.I)
        if re.search(r"(?:^|[=,:])(?:[A-Za-z]:/|//)", value):
            raise ValueError("未知链接绝对路径：" + value)
        return value

    if "-o" not in argv:
        raise ValueError("缺少链接输出")
    output = argv[argv.index("-o") + 1]
    if output not in ("gg_android_player_assembler.dll", "libgg_android_player_assembler.so"):
        raise ValueError("错误的链接输出")
    # 身份派生对象自身随 ID 改变，按裁定不计入预像闭包。
    skip = "generated/CMakeFiles/gg_android_player_assembler.dir/package_c.cpp."
    closure = {row["path"]: row for row in inputs if not row["path"].startswith(skip)}
    extras = [root / "native/artifact/android_player" / ("assembler.def" if output.endswith(".dll") else "assembler.exports")]
    for path in extras:
        item = describe(path, root)
        closure[item["path"]] = item
    normalized = []
    for i, value in enumerate(argv):
        if (i and argv[i - 1] == "-o") or value.startswith("CMakeFiles/") or value == "libgg_android_player_unsigned.a":
            normalized.append("generated/" + value.replace("\\", "/"))
        elif value.startswith("-Wl,--out-implib,"):
            normalized.append("-Wl,--out-implib,generated/" + value.split(",", 2)[2].replace("\\", "/"))
        elif value.startswith("--dependency-file="):
            normalized.append("--dependency-file=generated/" + value.split("=", 1)[1].replace("\\", "/"))
        else:
            normalized.append(normalize(value))
    return {"output": "generated/" + output, "role": "linker", "argv": normalized,
            "inputClosureSha256": checksum(canonical([closure[key] for key in sorted(closure)]))}


def build_identity(root, build, ninja, abi, contract, platform):
    # 先保存探针状态；失败时不产生身份收据或宣布模块可用。
    root, build, ninja, abi, contract = (path.resolve(strict=True) for path in (root, build, ninja, abi, contract))
    header = build / "generated/apk-assembler-build-id.hpp"
    # 清除旧收据：本次任何失败均不能沿用先前成功证据。
    for name in ("apk-assembler-build-inputs.json", "apk-assembler-link-inputs.json"):
        (build / "generated" / name).unlink(missing_ok=True)
    pending = b'#define GG_APK_ASSEMBLER_BUILD_ID "gg-apk-asm-1-pending"\n'
    header.write_bytes(pending)
    subprocess.run([str(ninja), "-C", str(build), "gg_android_player_assembler"], check=True)
    probe = inspect(root, build, ninja, abi, contract)
    compile_probe = compile_actions(root, build, ninja)
    is_android = any("--target=aarch64-none-linux-android26" in row["argv"] for row in compile_probe)
    if is_android != (platform == "android-arm64"):
        raise ValueError("构建目标与平台声明不一致")
    archive_probe = archive_action(root, build, ninja)["action"]
    link_probe_inputs = trace_inputs(root, build, ninja)["files"]
    linker_probe = link_action(root, build, ninja, link_probe_inputs)
    actions = sorted(compile_probe + [archive_probe, linker_probe], key=lambda row: row["output"])
    if len({row["output"] for row in actions}) != len(actions):
        raise ValueError("动作输出重复")
    source_map = {row["path"]: row for row in probe["repositoryInputs"]}
    for name in ("CMakeLists.txt", "build_identity.py", "assembler.def", "assembler.exports"):
        row = describe(root / "native/artifact/android_player" / name, root)
        source_map[row["path"]] = row
    preimage = {"schema": "gg-apk-assembler-build-inputs/1", "hostPlatform": platform,
                "targetTriple": "aarch64-linux-android26" if platform == "android-arm64" else "x86_64-w64-windows-gnu",
                "abiContractSha256": probe["abiContractSha256"], "contractSha256": probe["contractSha256"],
                "sourceFiles": [source_map[key] for key in sorted(source_map)],
                "tools": tool_inventory(build, ninja), "actions": actions}
    raw = canonical(preimage)
    build_id = "gg-apk-asm-1-" + hashlib.sha256(raw).hexdigest()
    try:
        header.write_text('#define GG_APK_ASSEMBLER_BUILD_ID "' + build_id + '"\n', encoding="utf-8", newline="\n")
        subprocess.run([str(ninja), "-C", str(build), "gg_android_player_assembler"], check=True)
        final_compile = compile_actions(root, build, ninja)
        final_archive = archive_action(root, build, ninja)["action"]
        final_inputs = trace_inputs(root, build, ninja)["files"]
        final_linker = link_action(root, build, ninja, final_inputs)
        if final_compile != compile_probe or final_archive != archive_probe or final_linker != linker_probe:
            raise ValueError("最终构建动作或依赖与探针不一致")
        if {row["path"] for row in final_inputs} != {row["path"] for row in link_probe_inputs}:
            raise ValueError("最终链接输入集合与探针不一致")
        ids = {row["output"]: checksum(canonical(row)) for row in actions}
        link_id = ids[linker_probe["output"]]
        witnesses = []
        for row in final_inputs:
            name = row["path"]
            if name.startswith("generated/") and name.endswith((".o", ".obj", ".a")) and name not in ids:
                raise ValueError("链接输入没有对应生产动作：" + name)
            witnesses.append({**row, "actionId": ids.get(name, link_id)})
        module = build / linker_probe["output"].removeprefix("generated/")
        data = module.read_bytes()
        if build_id.encode("ascii") not in data:
            raise ValueError("最终模块没有编入 build ID")
        (build / "generated/apk-assembler-build-inputs.json").write_bytes(raw)
        (build / "generated/apk-assembler-link-inputs.json").write_bytes(canonical({"buildId": build_id, "files": witnesses}))
        return {"buildId": build_id, "moduleSha256": checksum(data), "files": len(witnesses)}
    except Exception:
        # 任何对账失败都撤销身份头，避免把候选当作完成品。
        header.write_bytes(pending)
        raise


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ("root", "build", "ninja", "abi", "contract"):
        parser.add_argument("--" + option, type=Path, required=True)
    parser.add_argument("--tools-only", action="store_true")
    parser.add_argument("--compile-actions-only", action="store_true")
    parser.add_argument("--trace-only", action="store_true")
    parser.add_argument("--trace-inputs-only", action="store_true")
    parser.add_argument("--archive-action-only", action="store_true")
    parser.add_argument("--build-identity", choices=("windows-x64", "android-arm64"))
    args = parser.parse_args()
    try:
        if args.build_identity:
            print(json.dumps(build_identity(args.root, args.build, args.ninja, args.abi, args.contract, args.build_identity),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        if args.archive_action_only:
            print(json.dumps(archive_action(args.root.resolve(strict=True), args.build.resolve(strict=True),
                                            args.ninja.resolve(strict=True)),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        if args.trace_inputs_only:
            print(json.dumps(trace_inputs(args.root.resolve(strict=True), args.build.resolve(strict=True),
                                          args.ninja.resolve(strict=True)),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        if args.trace_only:
            print(json.dumps(trace_link(args.build.resolve(strict=True), args.ninja.resolve(strict=True)),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        if args.compile_actions_only:
            print(json.dumps(compile_actions(args.root.resolve(strict=True), args.build.resolve(strict=True),
                                             args.ninja.resolve(strict=True)),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        if args.tools_only:
            print(json.dumps(tool_inventory(args.build.resolve(strict=True), args.ninja.resolve(strict=True)),
                             ensure_ascii=False, sort_keys=True, separators=(",", ":")))
            return 0
        draft = inspect(args.root, args.build, args.ninja, args.abi, args.contract)
        print(json.dumps(draft, ensure_ascii=False, sort_keys=True, separators=(",", ":")))
        # 编译依赖不包含完整的链接器、响应文件和工具包闭包，禁止据此签发 build ID。
        print("未完成动作和链接输入闭包核验：不生成 build ID", file=sys.stderr)
        return 1
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(str(error), file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
