#!/usr/bin/env python3
"""Windows ARM64 Ninja 编译器的开发身份与构建一致性回执。"""

import ctypes
from ctypes import wintypes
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


PLATFORM = "windows-arm64"
BUILD_PREFIX = "gg-compiler-windows-dev-1-"
INPUT_SCHEMA = "gg-compiler-build-inputs-windows-dev-1"
RECEIPT_SCHEMA = "gg-compiler-build-verified-windows-dev-1"
LIBRARIES = ("ggartifact.dll", "ggcore.dll", "gg_sqlite3.dll")
PHASES = ("stamp", "prepare", "verify")
TARGET = re.compile(r"(?:aarch64|arm64)-(?:[a-z0-9_]+-)?(?:mingw32|windows-gnu)")
CMD = re.compile(r'("[^\"]+[/\\]cmd\.exe"|[^\s"]*cmd\.exe)\s+(?:(?:/[ds])\s+)*/c\s+"(.*)"', re.I)
LINKER_OPTION = re.compile(
    r"-Wl,(?:--out-implib,[A-Za-z0-9_.-]+|--major-image-version,0,--minor-image-version,0"
    r"|--no-undefined|--fatal-warnings|--exclude-libs,ALL|--build-id=sha1)"
)
DRIVER_OPTION = re.compile(
    r"--no-default-config|--target=\S+|-fuse-ld=.+|-D.+|-g[0-3]?|-O[0-3sz]?"
    r"|-std=(?:gnu\+\+20|c\+\+20)|-f(?:PIC|pic|no-limit-debug-info|function-sections|data-sections"
    r"|visibility=(?:hidden|default)|visibility-inlines-hidden|unwind-tables|stack-protector-strong)"
    r"|-Qunused-arguments|-no-canonical-prefixes"
    r"|-m(?:arch=armv8-a|cpu=generic)|-static(?:-libstdc\+\+)?|-shared"
    r"|-stdlib=libc\+\+|-rtlib=compiler-rt|-unwindlib=libunwind|-MD|-MMD|-c|-W[A-Za-z0-9_=-]+"
)
SYSTEM_LIBRARIES = {
    "bcrypt", "kernel32", "user32", "gdi32", "winspool", "shell32", "ole32",
    "oleaut32", "uuid", "comdlg32", "advapi32", "atomic", "m",
}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def encoded(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), sort_keys=True,
                      allow_nan=False).encode("utf-8")


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def identity_header(compiler_build):
    return f'#pragma once\ninline constexpr char gg_compiler_build[]="{compiler_build}";\n'.encode()


def write(path, content):
    if path.is_file() and path.read_bytes() == content:
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, delete=False) as stream:
        temporary = Path(stream.name)
        try:
            stream.write(content)
            stream.close()
            temporary.replace(path)
        finally:
            temporary.unlink(missing_ok=True)


def file_record(path):
    checksum = hashlib.sha256()
    with path.open("rb") as stream:
        before = os.fstat(stream.fileno())
        require(stat.S_ISREG(before.st_mode), f"Not a regular input: {path}")
        while chunk := stream.read(1024 * 1024):
            checksum.update(chunk)
        after = path.stat()
        require((before.st_ino, before.st_size, before.st_mtime_ns)
                == (after.st_ino, after.st_size, after.st_mtime_ns),
                f"Input changed while hashing: {path}")
    return {"sha256": "sha256:" + checksum.hexdigest(), "bytes": before.st_size}


def pe_machine(path, dll=False):
    with path.open("rb") as stream:
        stub = stream.read(64)
        require(len(stub) == 64 and stub[:2] == b"MZ", f"Missing DOS header: {path}")
        offset = struct.unpack_from("<I", stub, 0x3C)[0]
        require(offset >= 64, f"Invalid PE header offset: {path}")
        stream.seek(offset)
        header = stream.read(26)
    require(len(header) == 26 and header[:4] == b"PE\0\0", f"Missing PE header: {path}")
    machine = struct.unpack_from("<H", header, 4)[0]
    if dll:
        optional_length, flags, magic = struct.unpack_from("<HHH", header, 20)
        require(optional_length >= 2 and flags & 0x2000 and magic == 0x20B,
                f"Expected a PE32+ DLL: {path}")
    return machine


def argv_parser():
    # Ninja 的直接进程参数采用 Windows 规则，cmd 链的分隔符在调用这里前剥离。
    parse = ctypes.windll.shell32.CommandLineToArgvW
    parse.argtypes = (wintypes.LPCWSTR, ctypes.POINTER(ctypes.c_int))
    parse.restype = ctypes.POINTER(wintypes.LPWSTR)
    free = ctypes.windll.kernel32.LocalFree
    free.argtypes = (wintypes.HLOCAL,)
    free.restype = wintypes.HLOCAL

    def words(line):
        require(line.strip(), "Empty Windows Ninja action")
        count = ctypes.c_int()
        result = parse(line.strip(), ctypes.byref(count))
        require(result, "Cannot tokenize Windows Ninja command")
        try:
            return [result[i] for i in range(count.value)]
        finally:
            free(ctypes.cast(result, wintypes.HLOCAL))

    return words


def cmd_segments(line):
    # 只接受 CMake 生成的直连 && 动作，不执行 shell 文字或解析变量展开。
    require(not any(c in line for c in "%!^"), "Unsupported cmd expansion in Ninja command")
    quoted, start = False, 0
    for token in re.finditer(r'"|&&|[&|<>]', line):
        value = token.group()
        if value == '"':
            prefix = line[:token.start()]
            if (len(prefix) - len(prefix.rstrip("\\"))) % 2 == 0:
                quoted = not quoted
        elif not quoted:
            require(value == "&&", f"Unsupported cmd operator: {value}")
            yield line[start:token.start()].strip()
            start = token.end()
    require(not quoted, "Unclosed Ninja command quote")
    yield line[start:].strip()


class BuildInputs:
    def __init__(self, config_path):
        self.config_path = config_path.resolve(strict=True)
        self.config = json.loads(self.config_path.read_bytes())
        require(sys.platform == "win32" and self.config["platform"] == PLATFORM,
                "Windows identity requires a Windows host and a Windows ARM64 target")
        require(self.config["generator"] == "Ninja" and self.config["buildType"],
                "Windows identity requires single-configuration Ninja with CMAKE_BUILD_TYPE")
        overrides = ("CPATH", "CPLUS_INCLUDE_PATH", "C_INCLUDE_PATH", "LIBRARY_PATH", "COMPILER_PATH",
                     "SDKROOT", "CCC_OVERRIDE_OPTIONS", "CL", "_CL_", "INCLUDE", "LIB", "LIBPATH",
                     "LDFLAGS", "CFLAGS", "CXXFLAGS")
        require(not any(os.environ.get(name) for name in overrides),
                "Implicit compiler and linker environment must be expressed in CMake")
        self.source = Path(self.config["source"]).resolve(strict=True)
        self.build = Path(self.config["build"]).resolve(strict=True)
        self.generated = self.build / "generated"
        self.toolchain = Path(self.config["toolchain"]).resolve(strict=True)
        self.script = Path(__file__).resolve(strict=True)
        self.python = Path(sys.executable).resolve(strict=True)
        self.host_machine = pe_machine(self.python)
        require(self.host_machine in (0x8664, 0xAA64), "Identity Python must be Windows x64 or ARM64")
        catalog_path = Path(self.config["catalogTool"])
        require(catalog_path.is_absolute(), "CMake must supply the host catalog tool by absolute path")
        self.catalog_tool = catalog_path.resolve()
        require(not self.catalog_tool.is_relative_to(self.build) or self.host_machine == 0xAA64,
                "A cross build needs a catalog executable from a separate x64 host build directory")
        self.cmd = (Path(os.environ["SystemRoot"]) / "System32/cmd.exe").resolve(strict=True)
        self.words = argv_parser()
        self.tools = {}
        self.files = {}
        self.target_probes = {}
        self.link_archives = set()
        self.launchers = {}
        for name in ("cmake", "ninja", "compiler", "cCompiler", "archiver", "ranlib", "linker"):
            path = Path(self.config[name])
            require(path.is_absolute(), f"CMake must supply an absolute path for {name}")
            self.launchers[name] = path.resolve(strict=True)
        for name in ("compiler", "cCompiler", "archiver", "ranlib", "linker"):
            require(self.launchers[name].is_relative_to(self.toolchain), f"Tool outside LLVM-MinGW: {name}")

    def run(self, tool, *args):
        result = subprocess.run([str(tool), *args], cwd=self.build, capture_output=True, check=False)
        require(result.returncode == 0,
                f"{tool.name} failed: {result.stderr.decode('utf-8', errors='replace').strip()}")
        return result.stdout

    def record(self, path):
        real = path.resolve(strict=True)
        if real not in self.files:
            self.files[real] = file_record(real)
        return {"path": real.as_posix(), **self.files[real]}

    def tool(self, path, report=None):
        if path not in self.tools:
            machine = pe_machine(path)
            require(machine in (0x8664, 0xAA64), f"Unsupported executable ABI: {path}")
            if report is None:
                report = self.run(path, "--version")
            self.tools[path] = {**self.record(path), "executableMachine": f"0x{machine:04x}",
                                "reportSha256": digest(report),
                                "report": report.decode("utf-8", errors="replace").strip()}

    def tree(self, root):
        def fail(error):
            raise error

        for directory, directories, files in os.walk(root, onerror=fail):
            parent = Path(directory)
            for name in (*directories, *files):
                path = parent / name
                require(not path.lstat().st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT,
                        f"Redirected compiler input: {path}")
            directories.sort()
            for name in sorted(files):
                yield parent / name

    def action_output(self, args, cwd):
        require(args.count("-o") == 1 and args.index("-o") < len(args) - 1,
                "Clang action must have one explicit output")
        output = (cwd / args[args.index("-o") + 1]).resolve()
        require(output.is_relative_to(self.build), f"Output outside build directory: {output}")
        return output

    def clang_action(self, tool, args, cwd, kind):
        require("--no-default-config" in args, "Implicit Clang configuration is forbidden")
        targets = [arg[9:] for arg in args if arg.startswith("--target=")]
        require(targets and all(TARGET.fullmatch(target) for target in targets),
                "Every Windows ARM64 compile and link action needs an explicit ARM64 GNU target")
        probe = tool, targets[-1]
        if probe not in self.target_probes:
            actual = self.run(tool, "--no-default-config", f"--target={targets[-1]}", "-dumpmachine").decode().strip()
            require(TARGET.fullmatch(actual), f"Unsupported effective Clang target: {actual}")
            self.target_probes[probe] = actual
        output = self.action_output(args, cwd)
        if kind == "link":
            linkers = [Path(arg[9:]) for arg in args if arg.startswith("-fuse-ld=")]
            require(len(linkers) == 1 and linkers[0].is_absolute()
                    and linkers[0].resolve(strict=True) == self.launchers["linker"],
                    "Clang must invoke the configured LLVM-MinGW linker by absolute path")

        tokens = iter(args)
        for arg in tokens:
            if arg in ("-o", "-MF", "-MT", "-MQ"):
                require(next(tokens, None), f"Missing operand for {arg}")
                continue
            if arg == "-Xlinker":
                operand = next(tokens, "")
                require(operand.startswith("--dependency-file=") and
                        (cwd / operand.partition("=")[2]).resolve().is_relative_to(self.build),
                        "Only an in-build linker dependency file is supported")
                continue
            for flag in ("--sysroot", "-resource-dir", "-isystem", "-iquote", "-idirafter", "-L", "-I"):
                if arg.startswith(flag):
                    value = arg[len(flag):].lstrip("=") or next(tokens, "")
                    require(value, f"Missing path for {flag}")
                    location = (cwd / value).resolve(strict=True)
                    roots = (self.toolchain,) if flag in ("--sysroot", "-resource-dir", "-L") else (
                        self.source, self.build, self.toolchain)
                    require(any(location.is_relative_to(root) for root in roots),
                            f"Compiler search escapes the captured inputs: {location}")
                    break
            else:
                if arg.startswith("-l"):
                    require(arg[2:] in SYSTEM_LIBRARIES, f"Unknown linker library: {arg}")
                elif arg.startswith("-"):
                    require(DRIVER_OPTION.fullmatch(arg) or LINKER_OPTION.fullmatch(arg),
                            f"Unregistered Clang or linker option: {arg}")
                else:
                    location = (cwd / arg).resolve()
                    require(location.suffix.lower() in (".c", ".cc", ".cpp", ".cxx", ".o", ".obj", ".a", ".lib"),
                            f"Unregistered Clang operand: {location}")
                    if location.is_relative_to(self.build):
                        if kind == "link" and location.suffix.lower() in (".a", ".lib"):
                            self.link_archives.add(location)
                    else:
                        require(location.is_relative_to(self.source) or location.is_relative_to(self.toolchain),
                                f"Clang operand escapes the captured inputs: {location}")
                        self.record(location)
        return {"kind": kind, "tool": tool.as_posix(), "directory": cwd.as_posix(), "arguments": args,
                "targetTriple": self.target_probes[probe], "output": output.relative_to(self.build).as_posix()}

    def actions(self):
        raw = self.run(self.launchers["ninja"], "-t", "commands", "ggartifact", "ggcore", "gg_sqlite")
        actions = []
        for line in raw.decode("utf-8").splitlines():
            if not line.strip():
                continue
            wrapper = CMD.fullmatch(line.strip())
            segments = (line,)
            if wrapper:
                cmd_path = Path(wrapper[1].strip('"'))
                require(cmd_path.is_absolute() and cmd_path.resolve(strict=True) == self.cmd,
                        "Unexpected cmd executable in Ninja action")
                self.tool(self.cmd, str(sys.getwindowsversion()).encode())
                segments = cmd_segments(wrapper[2])
            cwd = self.build
            for segment in segments:
                executable, *args = self.words(segment)
                if executable.lower() == "cd" and (args == ["."] or (len(args) == 2 and args[0].lower() == "/d")):
                    cwd = (cwd / args[-1]).resolve(strict=True)
                    require(cwd.is_relative_to(self.build), "Ninja command changed to an undeclared directory")
                    continue
                tool = Path(executable)
                require(tool.is_absolute(), f"Ninja executable has no declared absolute path: {executable}")
                tool = tool.resolve(strict=True)
                if (tool == self.python and len(args) == 3 and args[1] in PHASES
                        and (cwd / args[0]).resolve() == self.script
                        and (cwd / args[2]).resolve() == self.config_path):
                    continue
                require(all(not arg.startswith("@") and not re.search(r"\.(?:rsp|cfg|def|lds|ldscript)$", arg, re.I)
                            for arg in args), f"Indirect input in Ninja action: {tool.name}")
                if tool in (self.launchers["compiler"], self.launchers["cCompiler"]):
                    actions.append(self.clang_action(tool, args, cwd, "compile" if "-c" in args else "link"))
                    continue
                if tool == self.launchers["archiver"]:
                    kind = "archive"
                    require(len(args) >= 3 and args[0] in ("qc", "rc"), "Unsupported LLVM archive action")
                    operands = args[1:]
                elif tool == self.launchers["ranlib"]:
                    kind = "ranlib"
                    require(len(args) == 1, "Unsupported LLVM ranlib action")
                    operands = args
                else:
                    kind = "generate"
                    require(tool == self.launchers["cmake"] and len(args) == 4 and args[:3] == ["-E", "rm", "-f"],
                            f"Unregistered Ninja action: {tool}")
                    operands = args[3:]
                require(all((cwd / name).resolve().is_relative_to(self.build) for name in operands),
                        "Archive action reaches outside the build directory")
                actions.append({"kind": kind, "tool": tool.as_posix(), "directory": cwd.as_posix(), "arguments": args})
        linked = {action["output"] for action in actions if action["kind"] == "link"}
        require(set(LIBRARIES).issubset(linked), "Ninja did not report Core, Artifact and SQLite DLL links")
        require(any(action["kind"] == "compile" for action in actions), "Ninja did not report compiler actions")
        return {"commandReportSha256": digest(raw), "actions": actions}

    def capture(self):
        for tool in (self.python, *self.launchers.values()):
            self.tool(tool)
        for name in ("CMakeLists.txt", "tools/compiler-identity/catalog.cpp"):
            self.record(self.source / name)
        for name in ("artifact", "cmake", "core", "engine", "platform", "sdk", "third_party"):
            for path in self.tree(self.source / name):
                self.record(path)
        for name in ("generated/contracts.hpp", "build.ninja", "CMakeFiles/rules.ninja"):
            self.record(self.build / name)
        self.record(self.config_path)
        self.record(self.script)
        package = []
        for path in self.tree(self.toolchain):
            entry = self.record(path)
            package.append({"relativeFile": path.relative_to(self.toolchain).as_posix(),
                            "sha256": entry["sha256"], "bytes": entry["bytes"]})
        commands = self.actions()
        inputs = {"schema": INPUT_SCHEMA, "configuration": self.config,
                  "toolchainHash": digest(encoded(package)), "tools": list(self.tools.values()),
                  "sourceFiles": [{"path": path.as_posix(), **self.files[path]} for path in sorted(self.files)
                                  if not path.is_relative_to(self.toolchain)],
                  "environment": {key: os.environ[key] for key in
                                  ("PATH", "PATHEXT", "SystemRoot", "SystemDrive", "TEMP", "TMP",
                                   "LANG", "LC_ALL", "SOURCE_DATE_EPOCH", "ZERO_AR_DATE") if key in os.environ},
                  **commands}
        return inputs, package

    def catalog_report(self):
        tool = self.catalog_tool.resolve(strict=True)
        require(pe_machine(tool) == self.host_machine, f"Catalog tool does not match host executable ABI: {tool}")
        raw = self.run(tool)
        self.tool(tool, raw)
        report = json.loads(raw)
        require(report.get("rawHash") == self.record(self.source / "engine/node-catalog.json")["sha256"]
                and re.fullmatch(r"sha256:[0-9a-f]{64}", report.get("catalogHash", "")),
                "Catalog executable is not bound to the source catalog")
        return report["catalogHash"], self.tools[tool]

    def verify(self, inputs, identity_hash, compiler_build):
        previous = json.loads((self.build / "compiler-build-inputs.json").read_bytes())
        require(encoded(previous) == encoded(inputs), "Windows compiler inputs changed during the build")
        require((self.generated / "compiler-build.hpp").read_bytes() == identity_header(compiler_build),
                "Generated Windows compiler identity header changed during the build")
        raw_deps = self.run(self.launchers["ninja"], "-t", "deps").decode("utf-8")
        expected = {(self.build / action["output"]).resolve() for action in inputs["actions"]
                    if action["kind"] == "compile"}
        observed = set()
        output = None
        for line in raw_deps.splitlines():
            if not line.startswith("    "):
                name, marker, status = line.partition(": #deps ")
                output = (self.build / name).resolve() if marker else None
                if output in expected:
                    require("(VALID)" in status, f"Stale Ninja dependencies for {output}")
                    observed.add(output)
            elif output in expected:
                dependency = (self.build / line.strip()).resolve(strict=True)
                require(dependency in self.files or dependency == self.generated / "compiler-build.hpp",
                        f"Unaccounted Ninja dependency for {output}: {dependency}")
        require(observed == expected, "Ninja did not report all compilation dependencies")
        libraries = []
        for name in LIBRARIES:
            path = self.build / name
            require(pe_machine(path, dll=True) == 0xAA64, f"Expected a Windows ARM64 DLL: {name}")
            libraries.append({"relativeFile": name, **file_record(path)})
        require(compiler_build.encode() + b"\0" in (self.build / LIBRARIES[0]).read_bytes(),
                "Windows Artifact does not embed its development compiler identity")
        return {"schema": RECEIPT_SCHEMA, "kind": "development_build_consistency", "platform": PLATFORM,
                "compilerBuildInputsHash": identity_hash, "compilerBuild": compiler_build, "files": libraries}


def main():
    require(len(sys.argv) == 3 and sys.argv[1] in PHASES,
            "usage: windows-build.py {stamp,prepare,verify} compiler-configuration.json")
    phase, config_path = sys.argv[1:]
    build = BuildInputs(Path(config_path))
    inputs, package = build.capture()
    if phase == "stamp":
        write(build.generated / "compiler-input-stamp.hpp", f"#pragma once\n// {digest(encoded(inputs))}\n".encode())
        return
    # 只有 prepare 后可见的链接归档进入最终输入，身份头与三个最终 DLL 不回灌散列。
    inputs["builtLinkInputs"] = [build.record(path) for path in sorted(build.link_archives)]
    inputs["catalogHash"], inputs["catalogTool"] = build.catalog_report()
    identity_hash = digest(encoded(inputs))
    compiler_build = BUILD_PREFIX + identity_hash.removeprefix("sha256:")
    if phase == "prepare":
        write(build.generated / "compiler-packages.json",
              encoded({"schema": "gg-compiler-tools-windows-dev-1", "toolchain": package}) + b"\n")
        write(build.build / "compiler-build-inputs.json", encoded(inputs) + b"\n")
        write(build.generated / "compiler-build.hpp", identity_header(compiler_build))
    else:
        receipt = build.verify(inputs, identity_hash, compiler_build)
        write(build.build / "compiler-build-verified.json", encoded(receipt) + b"\n")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, IndexError) as error:
        sys.exit(f"Windows compiler identity: {error}")
