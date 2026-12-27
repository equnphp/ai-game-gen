"""在 Windows 主机登记受控 Ninja 的原生编译器身份。"""

import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import subprocess
import sys
import tempfile


PHASES = ("stamp", "prepare", "verify")
PYTHON_FLAGS = ("-I", "-B", "-S")
SOURCE_SUFFIXES = {".c", ".cpp", ".h", ".hpp", ".json", ".sql", ".cmake", ".cjs", ".py", ".in", ".txt"}
INPUT_SUFFIXES = {".cpp", ".c", ".h", ".hpp", ".a", ".lib", ".so", ".obj", ".o"}
LINK_SUFFIXES = {".a", ".lib", ".so"}
FORBIDDEN_ENV = ("CPATH", "CPLUS_INCLUDE_PATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "COMPILER_PATH",
                 "SDKROOT", "CCC_OVERRIDE_OPTIONS", "CL", "_CL_", "INCLUDE", "LIB", "LDFLAGS", "CFLAGS", "CXXFLAGS")
IDENTITY_ENV = ("PATH", "PATHEXT", "SystemRoot", "SystemDrive", "TEMP", "TMP", "LANG", "LC_ALL",
                "SOURCE_DATE_EPOCH", "ZERO_AR_DATE")
SYSTEM_LIBS = {"bcrypt", "kernel32", "user32", "gdi32", "winspool", "shell32", "ole32", "oleaut32", "uuid",
               "comdlg32", "advapi32", "atomic", "m", "dl", "log", "android"}
LINK_OPTION = re.compile(
    r"-Wl,(?:--build-id=sha1|--no-rosegment|--no-undefined-version|--fatal-warnings|--no-undefined"
    r"|--exclude-libs,ALL|-z,max-page-size=16384|-soname,[A-Za-z0-9_.-]+|--out-implib,[A-Za-z0-9_.-]+"
    r"|--major-image-version,0,--minor-image-version,0)"
)
DRIVER_OPTION = re.compile(
    r"--no-default-config|--target=\S+|--sysroot=\S+|-D.+|-I.+|-L.+|-isystem.+|-iquote.+|-idirafter.+"
    r"|-fuse-ld=.+|-stdlib=libc\+\+|-rtlib=compiler-rt|-unwindlib=libunwind|-g[0-3]?|-O[0-3sz]"
    r"|-std=(?:gnu\+\+20|c\+\+20)|-fPIC|-fpic|-fvisibility=(?:hidden|default)|-fvisibility-inlines-hidden"
    r"|-fno-limit-debug-info|-ffunction-sections|-fdata-sections|-funwind-tables|-fstack-protector-strong"
    r"|-no-canonical-prefixes|-static|-static-libstdc\+\+|-shared|-MD|-MT|-MF|-o|-c|-Qunused-arguments"
    # 标量 Box2D 以 C17 编译，并显式关闭快速浮点、乘加融合与自动向量化以保证确定性。
    r"|-std=gnu17|-fno-fast-math|-ffp-contract=off|-fno-vectorize|-fno-slp-vectorize"
    r"|-fno-tree-loop-vectorize|-fno-tree-slp-vectorize"
    r"|-Xlinker|-W[A-Za-z0-9_=-]+|-l[A-Za-z0-9_+-]+|-m(?!llvm$)[A-Za-z0-9_.=+-]+"
)
INDIRECT_DRIVER = re.compile(
    r"^(?:--config|-B|-Xclang|-fplugin|-fpass-plugin|-specs|-wrapper|--gcc-toolchain"
    r"|--gcc-install-dir|-gcc-toolchain|-fmodule|-ivfsoverlay)"
)
PAIRED_PATHS = ("-I", "-isystem", "-iquote", "-idirafter", "-isysroot", "--sysroot", "-resource-dir", "-L", "-F", "-iframework")
ATTACHED_PATHS = ("--sysroot=", "-isystem", "-iquote", "-idirafter", "-I", "-L", "-F", "-iframework")
CMD_WRAPPER = re.compile(r'("[^"]+[/\\]cmd\.exe"|[^\s"]*cmd\.exe)\s+/c\s+"(.*)"', re.I)


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def digest(contents):
    return "sha256:" + hashlib.sha256(contents).hexdigest()


def key_order(key):
    # 兼容原 JSON.stringify 的索引键顺序及 UTF-16 字符串排序。
    if re.fullmatch(r"0|[1-9][0-9]{0,9}", key) and int(key) < 4294967295:
        return (0, int(key))
    return (1, key.encode("utf-16-be"))


def canonical(value):
    if isinstance(value, dict):
        return {key: canonical(value[key]) for key in sorted(value, key=key_order)}
    if isinstance(value, list):
        return [canonical(item) for item in value]
    return value


def encoded(value):
    return json.dumps(canonical(value), ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8")


def pretty(value):
    return (json.dumps(value, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode("utf-8")


def file_digest(path):
    before = path.lstat()
    require(stat.S_ISREG(before.st_mode) and not before.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
            f"Non-regular identity input: {path}")
    checksum = hashlib.sha256()
    count = 0
    with path.open("rb") as stream:
        while data := stream.read(1048576):
            checksum.update(data)
            count += len(data)
        after = os.fstat(stream.fileno())
    require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns)
            == (after.st_dev, after.st_ino, count, after.st_mtime_ns) and after.st_size == count,
            f"Input changed while hashing: {path}")
    return {"sha256": "sha256:" + checksum.hexdigest(), "bytes": str(count)}


def file_tree(directory, skip_directories=()):
    for entry in sorted(directory.iterdir(), key=lambda path: path.name):
        metadata = entry.lstat()
        require(not metadata.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
                f"Redirected build input: {entry}")
        if stat.S_ISDIR(metadata.st_mode):
            if entry.name not in skip_directories:
                yield from file_tree(entry, skip_directories)
        else:
            require(stat.S_ISREG(metadata.st_mode), f"Unsupported build input: {entry}")
            yield entry


def replace(path, contents):
    if path.is_file() and path.read_bytes() == contents:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(contents)
            stream.close()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def words(command):
    # 按旧工具的 Microsoft CRT 规则拆词，保留参数中的反斜杠与字面引号。
    tokens = []
    index = 0
    while index < len(command):
        if command[index].isspace():
            index += 1
            continue
        token = []
        quoted = False
        while index < len(command) and (quoted or not command[index].isspace()):
            start = index
            while index < len(command) and command[index] == "\\":
                index += 1
            count = index - start
            if index < len(command) and command[index] == '"':
                token.append("\\" * (count // 2))
                if count % 2:
                    token.append('"')
                else:
                    quoted = not quoted
                index += 1
            else:
                token.append("\\" * count)
                if index < len(command):
                    token.append(command[index])
                    index += 1
        require(not quoted, "Unclosed command quote")
        tokens.append("".join(token))
    return tokens


def segments(command):
    quoted = False
    start = 0
    for token in re.finditer(r'"|&&|[&|<>%]', command):
        value = token.group()
        if value == '"':
            prefix = command[:token.start()]
            if (len(prefix) - len(prefix.rstrip("\\"))) % 2 == 0:
                quoted = not quoted
        elif not quoted:
            require(value == "&&", "Unsupported shell action in compiler closure")
            yield command[start:token.start()].strip()
            start = token.end()
    require(not quoted, "Unclosed command quote")
    yield command[start:].strip()


class Build:
    def __init__(self, config_path, phase):
        self.phase = phase
        self.config_path = config_path.resolve(strict=True)
        self.cfg = json.loads(self.config_path.read_bytes())
        require(sys.platform == "win32" and self.cfg["platform"] in ("windows-x64", "android-arm64-v8a")
                and self.cfg["generator"] == "Ninja" and self.cfg["buildType"], "Unsupported identity build host")
        require(not any(os.environ.get(name) for name in FORBIDDEN_ENV),
                "Implicit compiler environment must be expressed in CMake configuration")
        self.environment = [{"name": name, "value": os.environ[name]} for name in sorted(IDENTITY_ENV)
                            if name in os.environ]
        self.source = Path(self.cfg["source"]).resolve(strict=True)
        self.build = Path(self.cfg["build"]).resolve(strict=True)
        self.generated = self.build / "generated"
        self.catalog = Path(self.cfg["catalogTool"]).resolve()
        self.toolchain = Path(self.cfg["toolchain"]).resolve(strict=True)
        self.cmake = Path(self.cfg["cmake"]).resolve(strict=True)
        self.ninja = Path(self.cfg["ninja"]).resolve(strict=True)
        self.compiler = Path(self.cfg["compiler"]).resolve(strict=True)
        self.python = Path(sys.executable).resolve(strict=True)
        cache = (self.build / "CMakeCache.txt").read_text(encoding="utf-8")
        # 可选作者事务测试也会进入同一 Ninja 依赖库。登记实际动作，不能忽略测试目录。
        self.motion_tests = bool(re.search(r"^GG_BUILD_MOTION_TESTS:[^=]+=(ON|1|YES|TRUE)$", cache, re.M | re.I))
        enabled = re.search(r"^GG_BUILD_ENGINE3D:[^=]+=(.*)$", cache, re.M)
        self.jolt_root = None
        self.sprite_anim_dev = False
        if enabled and enabled[1].upper() in ("1", "ON", "TRUE", "YES"):
            # Jolt是第三方依赖的C++17例外；只随显式开发开关进入身份，不改变OFF闭包。
            root = re.search(r"^GG_JOLT_PHYSICS_ROOT:[^=]+=(.*)$", cache, re.M)
            require(root, "GG_BUILD_ENGINE3D requires GG_JOLT_PHYSICS_ROOT")
            self.jolt_root = Path(root[1]).resolve(strict=True)
            require((self.jolt_root / "Jolt/Jolt.cmake").is_file(), "Jolt source root is incomplete")
        sprite_anim = re.search(r"^GG_ENABLE_SPRITE_ANIM_DEV:[^=]+=(.*)$", cache, re.M)
        self.sprite_anim_dev = bool(sprite_anim and sprite_anim[1].upper() in ("1", "ON", "TRUE", "YES"))
        require(self.python == Path(self.cfg["python"]).resolve(strict=True),
                "Running Python does not match the configured identity interpreter")
        python_root = Path(sys.base_prefix).resolve(strict=True)
        require(sys.flags.isolated and sys.flags.no_site and sys.dont_write_bytecode
                and self.python.is_relative_to(python_root)
                and all(path and Path(path).resolve().is_relative_to(python_root) for path in sys.path),
                "Python must run in an isolated, content-addressed interpreter package")
        self.script = Path(__file__).resolve(strict=True)
        self.cmd = Path(os.environ.get("ComSpec") or Path(os.environ["SystemRoot"]) / "System32/cmd.exe").resolve(strict=True)
        self.packages = [("toolchain", self.toolchain), ("cmake", self.cmake.parent.parent),
                         ("ninja", self.ninja.parent), ("python", python_root)]
        if self.jolt_root is not None:
            self.packages.append(("jolt", self.jolt_root))
        self.package_hashes = {}
        self.tools = {}
        self.link_inputs = {}

    def run(self, tool, *args):
        result = subprocess.run([str(tool), *args], cwd=self.build, stdout=subprocess.PIPE, check=True)
        require(len(result.stdout) <= 33554432, f"Build tool report exceeded capture limit: {tool}")
        return result.stdout

    def source_files(self):
        # 生成器源码和工具包入身份；目标对象、最终 DLL/SO 和身份派生头排除。
        package_records = []
        for name, root in self.packages:
            record = {"id": name, "files": [
                {"logicalPath": f"tool/{name}/{path.relative_to(root).as_posix()}", **file_digest(path)}
                for path in file_tree(root)
            ]}
            self.package_hashes[name] = digest(encoded(record))
            package_records.append(record)
        replace(self.generated / "compiler-packages.json", pretty(package_records))
        records = [
            {"logicalPath": f"src/{path.relative_to(self.source).as_posix()}", **file_digest(path)}
            for path in file_tree(self.source, {"out", "docs", ".git"})
            if path.suffix in SOURCE_SUFFIXES and not path.name.endswith("README.txt")
            and not path.is_relative_to(self.build)
        ]
        for name in ("contracts.hpp", "compiler-configuration.json", "compiler-packages.json", "engine3d/scene3d.schema.hpp", "engine3d/playtest-replay.schema.hpp"):
            records.append({"logicalPath": f"generated/{name}", **file_digest(self.generated / name)})
        records.append({"logicalPath": "generated/build.ninja", **file_digest(self.build / "build.ninja")})
        records.append({"logicalPath": "generated/rules.ninja", **file_digest(self.build / "CMakeFiles/rules.ninja")})
        # 测试片段按档位生成的 game-build.hpp 是真实的编译输入；按生成域相对路径登记，
        # 否则一旦这些目标参与构建，校验会把它们判成未声明依赖。
        for path in sorted(self.build.glob("gg-game-*.generated/game-build.hpp")):
            records.append({"logicalPath": "generated/" + path.relative_to(self.build).as_posix(), **file_digest(path)})
        return sorted(records, key=lambda record: record["logicalPath"])

    def tool(self, executable):
        path = Path(executable).resolve(strict=True)
        if path in self.tools:
            return self.tools[path]["id"]
        package = next((name for name, root in self.packages if path.is_relative_to(root)), None)
        name = path.name
        target = "windows-x64"
        if path == self.catalog:
            raw = self.run(path)
            version = "gg-catalog-identity-1"
        elif path == self.cmd:
            raw = self.run(path, "/d", "/c", "ver")
            match = re.search(rb"[0-9]+(?:\.[0-9]+){2,}", raw)
            version = "Windows " + (match[0].decode("ascii") if match else "unknown")
        else:
            require(package is not None, f"Unowned build tool: {path}")
            raw = self.run(path, "--version")
            report = raw.decode("utf-8", errors="replace")
            version = report.strip().splitlines()[0]
            match = re.search(r"Target:\s*([^\r\n]+)", report)
            if match:
                target = match[1]
            if path == self.python:
                # 不从目标三元组推断宿主 Python 的机器码。
                with path.open("rb") as stream:
                    dos = stream.read(64)
                    require(dos[:2] == b"MZ" and len(dos) == 64, "Missing Python PE header")
                    stream.seek(struct.unpack_from("<I", dos, 60)[0])
                    signature, machine = struct.unpack("<4sH", stream.read(6))
                require(signature == b"PE\0\0" and machine in (0x8664, 0xAA64), "Unsupported identity Python ABI")
                target = "windows-arm64" if machine == 0xAA64 else "windows-x64"
        binary = file_digest(path)
        identity = f"tool-{len(self.tools):03d}-{name.lower()}"
        self.tools[path] = {
            "id": identity, "version": version, "target": target, "binarySha256": binary["sha256"],
            "versionReportSha256": digest(raw),
            "packageInputHash": self.package_hashes[package] if package else digest(encoded({"name": name, **binary})),
        }
        return identity

    def logical(self, file):
        full = (self.build / file).resolve()
        # generated/ 下的文件直接使用生成域中的相对路径，保持历史身份命名。
        if full.is_relative_to(self.generated):
            return "generated/" + full.relative_to(self.generated).as_posix()
        if full.is_relative_to(self.build):
            return "generated/" + full.relative_to(self.build).as_posix()
        if full.is_relative_to(self.source):
            return "src/" + full.relative_to(self.source).as_posix()
        for name, root in self.packages:
            if full.is_relative_to(root):
                return f"tool/{name}/{full.relative_to(root).as_posix()}"
        raise ValueError(f"Input outside declared source/tool closure: {full}")

    def jolt_compile_action(self, args):
        # 生成PCH源码位于构建目录，因此同时核对目标和源码闭包，不能只凭扩展名放行。
        if self.jolt_root is None or "-o" not in args:
            return False
        output = Path(args[args.index("-o") + 1]).as_posix()
        if "CMakeFiles/Jolt.dir/" not in output:
            return False
        sources = [Path(arg) for arg in args if Path(arg).suffix in {".c", ".cc", ".cpp", ".cxx"}]
        return bool(sources) and all(
            path.resolve().is_relative_to(self.jolt_root)
            or path.resolve().is_relative_to(self.build / "CMakeFiles/Jolt.dir") for path in sources)

    def jolt_archive_objects(self, executable, args):
        if self.jolt_root is None or not re.search(r"llvm-ar(?:\.exe)?$", executable, re.I) or len(args) != 3:
            return []
        if args[:2] != ["qc", "libJolt.a"] or Path(args[2][1:]).as_posix() != "CMakeFiles/Jolt.rsp":
            return []
        # Ninja会在命令后删除rsp文件，使用同一build.ninja中的归档语句还原真实对象清单。
        for line in (self.build / "build.ninja").read_text(encoding="utf-8").splitlines():
            if not line.startswith("build libJolt.a: "):
                continue
            objects = [part for part in line.split()[3:] if part.endswith(".obj")]
            require(objects and len(objects) == len(set(objects)), "Jolt archive object list is invalid")
            for obj in objects:
                require(Path(obj).as_posix().startswith("CMakeFiles/Jolt.dir/")
                        and (self.build / obj).resolve().is_relative_to(self.build),
                        "Jolt archive object escapes target directory")
            return objects
        raise ValueError("Jolt archive response file is not registered in build.ninja")

    def compiler_options(self, args, compile_mode, jolt_compile=False):
        require("--no-default-config" in args, "Implicit Clang configuration is forbidden")
        tokens = iter(args)
        for arg in tokens:
            if arg.startswith("-Wl,"):
                # NDK r27d 的 Release 链接会回收未使用段；该无参数开关仍按原文计入身份。
                ndk_release_gc = (arg == "-Wl,--gc-sections" and not compile_mode
                                  and self.cfg["platform"] == "android-arm64-v8a"
                                  and self.cfg["buildType"] == "Release")
                require(LINK_OPTION.fullmatch(arg) or ndk_release_gc, f"Unregistered linker option: {arg}")
            elif arg.startswith("-"):
                if arg == "-fpch-instantiate-templates":
                    require(jolt_compile, "Unregistered PCH option: " + arg)
                    continue
                if arg == "-Xclang":
                    operand = next(tokens, "")
                    if jolt_compile and operand in ("-emit-pch", "-include", "-include-pch"):
                        continue
                    require(jolt_compile and (self.build / operand).resolve().is_relative_to(self.build / "CMakeFiles/Jolt.dir"),
                            "Unregistered Clang PCH argument: " + operand)
                    continue
                if arg == "-x":
                    language = next(tokens, "")
                    require(jolt_compile and language == "c++-header",
                            "Unregistered PCH language: " + language)
                    continue
                if arg == "-std=c++17":
                    # 第三方依赖例外只允许Jolt目标；仓库自有代码仍必须使用C++20。
                    require(jolt_compile, "Unregistered compiler option: -std=c++17")
                    continue
                if arg == "-fPIE":
                    # NDK 为设备测试可执行文件生成位置无关代码，不改变共享库的选项范围。
                    output = Path(args[args.index("-o") + 1]) if "-o" in args[:-1] else Path()
                    require(self.motion_tests and compile_mode and self.cfg["platform"] == "android-arm64-v8a"
                            and output.suffix == ".o" and (self.build / output).resolve().is_relative_to(
                                self.build / "CMakeFiles/gg-motion-authoring-tests.dir"),
                            "Unregistered compiler option: -fPIE")
                    continue
                if arg == "-include":
                    include = next(tokens, "")
                    require(jolt_compile and include == "type_traits",
                            "Unregistered compiler include: -include " + include)
                    continue
                require(DRIVER_OPTION.fullmatch(arg) or arg in ("-I", "-L", "-isystem", "-iquote", "-idirafter",
                                                                "--sysroot", "-resource-dir"),
                        f"Unregistered compiler option: {arg}")
            if arg == "-Xlinker":
                operand = next(tokens, "")
                prefix, separator, value = operand.partition("=")
                require(prefix == "--dependency-file" and separator and value
                        and (self.build / value).resolve().is_relative_to(self.build),
                        "Unsupported indirect linker argument")
                continue
            require(not INDIRECT_DRIVER.match(arg), f"Unsupported indirect driver option: {arg}")
            search = None
            if arg in PAIRED_PATHS:
                search = next(tokens, "")
                require(search, f"Missing compiler search path: {arg}")
            else:
                for prefix in ATTACHED_PATHS:
                    if arg.startswith(prefix) and len(arg) > len(prefix):
                        search = arg[len(prefix):]
                        break
            if search:
                full = (self.build / search).resolve()
                roots = ((self.toolchain,) if arg.startswith(("-L", "--sysroot")) or arg in ("-isysroot", "-resource-dir")
                         else (self.source, self.build, self.toolchain)
                         + ((self.jolt_root,) if self.jolt_root is not None else ()))
                require(any(full.is_relative_to(root) for root in roots), f"Compiler search escapes inputs: {arg}")
            if arg.startswith("-l"):
                require(arg[2:] in SYSTEM_LIBS, f"Unregistered library search: {arg}")
            if arg.startswith("-fuse-ld="):
                selected = Path(arg[9:])
                require(selected.is_absolute() and selected.resolve(strict=True).is_relative_to(self.toolchain),
                        "Linker must be an explicit toolchain binary")
                self.tool(selected)
        require(compile_mode or any(arg.startswith("-fuse-ld=") for arg in args), "Explicit linker required")

    def action(self, executable, args):
        tool_id = self.tool(executable)
        archive_objects = self.jolt_archive_objects(executable, args)
        require(not any(("@" in arg or re.search(r"\.(?:cfg|rsp|def|lds|ldscript)$", arg, re.I))
                        and not (archive_objects and arg == args[2]) for arg in args),
                "Indirect compiler/linker input is not supported")
        compile_mode = "-c" in args
        archive = re.search(r"llvm-(?:ar|ranlib)(?:\.exe)?$", executable, re.I)
        link = not compile_mode and "-o" in args and re.search(r"clang(?:\+\+)?(?:\.exe)?$", executable, re.I)
        if compile_mode or link:
            self.compiler_options(args, compile_mode, self.jolt_compile_action(args))
        archiver = archive and re.search(r"llvm-ar(?:\.exe)?$", executable, re.I)
        if archive and not archive_objects:
            parts = args[1:] if archiver else args
            require(parts and re.fullmatch(r"lib[A-Za-z0-9_-]+\.a", parts[0])
                    and (args[0] in ("qc", "rc") if archiver else len(parts) == 1)
                    and all(Path(part).suffix in (".o", ".obj") and (self.build / part).resolve().is_relative_to(self.build)
                            for part in parts[1:]), "Unsupported archive action")
        # 排除派生目标与 depfile 参数；它们不得回灌成为实际链接输入。
        operands = [arg for index, arg in enumerate(args) if index == 0 or args[index - 1] not in ("-o", "-MF", "-MT")]
        source_operands = []
        if archive_objects:
            source_operands = archive_objects
        elif compile_mode or link or archive:
            source_operands = operands[2:] if archiver else operands
        inputs = [self.logical(arg) for arg in source_operands if not arg.startswith("-") and Path(arg).suffix in INPUT_SUFFIXES]
        if link and self.phase != "stamp":
            for arg in operands:
                if not arg.startswith("-") and Path(arg).suffix in LINK_SUFFIXES:
                    self.link_inputs[self.logical(arg)] = file_digest((self.build / arg).resolve())
        kind = "compile" if compile_mode else "archive" if archive else "link" if link else "generate"
        language = ("c" if any(arg.endswith(".c") for arg in args) else "cpp") if compile_mode else "none"
        response_files = ["generated/CMakeFiles/Jolt.rsp"] if archive_objects else []
        action = {"kind": kind, "language": language, "toolId": tool_id, "inputPaths": inputs,
                  "arguments": args, "responseFiles": response_files}
        return {**action, "actionId": "action-" + digest(encoded(action))[7:]}

    def actions(self):
        for tool in (self.python, self.cmake, self.ninja, self.compiler):
            self.tool(tool)
        if self.phase != "stamp":
            self.tool(self.catalog)
        self.tool(self.cmd)
        targets = ["ggartifact", "ggcore"]
        if self.motion_tests:
            targets.append("gg-motion-authoring-tests")
        if self.jolt_root is not None:
            # 开发库与测试也进入真实动作闭包，不能只登记包而漏掉Jolt编译参数。
            targets.extend(["gg_engine3d", "gg-engine3d-tests", "gg-engine3d-authoring-tests", "gg-engine3d-asset-tests", "gg-engine3d-playtest-tests"])
        if self.sprite_anim_dev:
            targets.extend(["gg-sprite-anim-dev", "gg-sprite-anim-dev-tests"])
        if self.cfg["platform"] == "android-arm64-v8a":
            targets.append("ggcore_jni")
        actions = []
        report = self.run(self.ninja, "-t", "commands", *targets).decode("utf-8")
        for line in report.splitlines():
            if not line.strip():
                continue
            wrapper = CMD_WRAPPER.fullmatch(line.strip())
            if wrapper:
                require(Path(wrapper[1].strip('"')).resolve(strict=True) == self.cmd, "Unknown command shell")
                command_segments = segments(wrapper[2])
            else:
                command_segments = segments(line)
            for segment in command_segments:
                executable, *args = words(segment)
                if executable.lower() == "cd":
                    require(args == ["."] or (len(args) == 2 and args[0].lower() == "/d"
                            and Path(args[1]).resolve(strict=True) == self.build), "Ninja command changed working directory")
                    continue
                if Path(executable).resolve() == self.python:
                    require(len(args) == 6 and tuple(args[:3]) == PYTHON_FLAGS
                            and Path(args[3]).resolve() == self.script and args[4] in PHASES
                            and Path(args[5]).resolve() == self.config_path, "Unregistered Python action")
                    continue
                actions.append(self.action(executable, args))
        return actions

    def verify(self, previous, identity, identity_hash, compiler_build):
        require(digest(encoded(previous)) == identity_hash,
                "Compiler inputs changed during build; rebuild identity and Artifact")
        names = list(("ggcore.dll", "ggartifact.dll", "gg_sqlite3.dll") if self.cfg["platform"] == "windows-x64"
                     else ("libggcore.so", "libggartifact.so", "libgg_sqlite3.so"))
        if self.jolt_root is not None:
            names.extend(["libJolt.a", "libgg_engine3d.a", "gg-engine3d-tests.exe", "gg-engine3d-authoring-tests.exe", "gg-engine3d-asset-tests.exe", "gg-engine3d-playtest-tests.exe"])
        if self.sprite_anim_dev:
            names.extend(["gg-sprite-anim-dev.exe", "gg-sprite-anim-dev-tests.exe"])
        if self.motion_tests:
            names.append("gg-motion-authoring-tests" + (".exe" if self.cfg["platform"] == "windows-x64" else ""))
        require(compiler_build.encode("ascii") in (self.build / names[1]).read_bytes(),
                "Artifact did not embed this compiler input identity")
        known = {item["logicalPath"] for item in identity["sourceFiles"]}
        known.update(path for action in identity["actions"] for path in action["inputPaths"])
        report = self.run(self.ninja, "-t", "deps").decode("utf-8")
        for line in report.splitlines():
            if re.match(r"^    \S", line):
                path = self.logical(line.strip())
                require(path == "generated/compiler-build.hpp" or path.startswith("tool/") or path in known
                        or (self.jolt_root is not None and path.startswith("generated/CMakeFiles/Jolt.dir/")),
                        f"Compiler discovered an undeclared dependency: {path}")
        return {"schema": "gg-compiler-build-verified-1", "kind": "build_consistency",
                "compilerBuildInputsHash": identity_hash, "compilerBuild": compiler_build,
                "files": [{"relativeFile": name, **file_digest(self.build / name)} for name in names]}


def main():
    require(len(sys.argv) == 3 and sys.argv[1] in PHASES, "Invalid compiler identity phase")
    phase, config_path = sys.argv[1:]
    build = Build(Path(config_path), phase)
    sources = build.source_files()
    actions = build.actions()
    unique = sorted({action["actionId"]: action for action in actions}.values(), key=lambda action: action["actionId"])
    if phase == "stamp":
        stamp = digest(encoded({"sourceFiles": sources, "tools": list(build.tools.values()), "actions": unique,
                                "environment": build.environment, "configuration": build.cfg}))
        replace(build.generated / "compiler-input-stamp.hpp",
                f"// 传递对象内容变化时重新编译，不纳入最终二进制。\n#pragma once\n// {stamp}\n".encode("utf-8"))
        return

    catalog_report = json.loads(build.run(build.catalog))
    catalog_hash = catalog_report["catalogHash"]
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", catalog_hash)
            and catalog_report["rawHash"] == file_digest(build.source / "engine/node-catalog.json")["sha256"],
            "Catalog tool is not bound to this source catalog")
    triples = {arg[9:] for action in actions if action["kind"] == "compile"
               for arg in action["arguments"] if arg.startswith("--target=")}
    require(len(triples) <= 1, "Mixed compiler targets")
    triple = triples.pop() if triples else build.run(build.compiler, "-dumpmachine").decode("utf-8").strip()
    cfg = build.cfg
    identity = {
        "schema": "gg-compiler-build-inputs-1",
        "configuration": {"platform": cfg["platform"], "buildType": cfg["buildType"], "cmakeGenerator": cfg["generator"],
                          "cmakeVersion": cfg["cmakeVersion"], "targetTriple": triple,
                          "sysrootInputHash": build.package_hashes["toolchain"], "environment": build.environment},
        "sourceFiles": sources,
        "tools": sorted(build.tools.values(), key=lambda tool: tool["id"]),
        "dependencies": [{"id": "compiled-static-inputs", "version": "content-addressed-1",
                          "sourceInputHash": digest(encoded(sources)), "configHash": digest(encoded(actions)),
                          "linkInputHashes": [item["sha256"] for _, item in sorted(build.link_inputs.items())]}],
        "actions": unique, "catalogHash": catalog_hash,
        "contractFiles": [item for item in sources if item["logicalPath"].startswith("src/")
                          and item["logicalPath"].endswith((".json", ".sql"))],
    }
    if build.jolt_root is not None:
        identity["configuration"]["joltSourceInputHash"] = build.package_hashes["jolt"]
    identity_hash = digest(encoded(identity))
    compiler = "gg-compiler-1-" + identity_hash[7:]
    input_path = build.build / "compiler-build-inputs.json"
    if phase == "prepare":
        replace(input_path, pretty(identity))
        header = f'// 真实构建输入派生。\n#pragma once\ninline constexpr char gg_compiler_build[]="{compiler}";\n'
        replace(build.generated / "compiler-build.hpp", header.encode("utf-8"))
    else:
        receipt = build.verify(json.loads(input_path.read_bytes()), identity, identity_hash, compiler)
        replace(build.build / "compiler-build-verified.json", pretty(receipt))


if __name__ == "__main__":
    try:
        main()
    except (ValueError, OSError, KeyError, IndexError, TypeError, struct.error, subprocess.CalledProcessError) as error:
        sys.exit(f"Compiler identity: {error}")



