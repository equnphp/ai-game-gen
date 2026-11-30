#!/usr/bin/env python3
"""Derive and check the development-only compiler identity for GNU/Linux Ninja."""

import hashlib
import json
import os
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import re
import shlex
import shutil
import struct
import subprocess
import sys
import tempfile


TARGETS = {"linux-x64": ("x86_64", 62), "linux-arm64": ("aarch64", 183)}
LIBRARIES = ("libggartifact.so", "libggcore.so", "libgg_sqlite3.so")
INPUT_SCHEMA = "gg-compiler-build-inputs-linux-dev-1"
RECEIPT_SCHEMA = "gg-compiler-build-verified-linux-dev-1"
BUILD_PREFIX = "gg-compiler-linux-dev-1-"
HEADER = "compiler-build.hpp"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def encoded(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), sort_keys=True,
                      allow_nan=False).encode("utf-8")


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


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


class BuildInputs:
    def __init__(self, configuration):
        self.config = configuration
        self.source = Path(configuration["source"]).resolve(strict=True)
        self.build = Path(configuration["build"]).resolve(strict=True)
        self.generated = self.build / "generated"
        self.platform = configuration["platform"]
        require(sys.platform == "linux" and self.platform in TARGETS,
                "Linux identity requires a Linux x64/arm64 target and a Linux host")
        require(configuration["generator"] == "Ninja" and configuration["buildType"],
                "Linux identity requires single-configuration Ninja with CMAKE_BUILD_TYPE")
        overrides = ("CPATH", "CPLUS_INCLUDE_PATH", "C_INCLUDE_PATH", "LIBRARY_PATH",
                     "COMPILER_PATH", "GCC_EXEC_PREFIX", "LD_PRELOAD", "LD_AUDIT",
                     "LD_LIBRARY_PATH", "DEPENDENCIES_OUTPUT", "SUNPRO_DEPENDENCIES")
        require(not any(os.environ.get(key) for key in overrides),
                "Implicit GNU search and host loader overrides are unsupported")
        self.env = dict(os.environ, LC_ALL="C")
        self.files = {}
        self.tools = {}
        self.link_inputs = set()
        self.built_link_inputs = set()
        self.headers = set()
        self.launchers = {self.path(configuration[key]): key for key in
                          ("compiler", "cCompiler", "archiver", "ranlib", "cmake", "ninja")}
        self.sysroot = configuration.get("sysroot", "")

    def run(self, args, data=None, stderr=False, cwd=None):
        result = subprocess.run([str(arg) for arg in args], cwd=cwd or self.build,
                                env=self.env, input=data, stdout=subprocess.PIPE,
                                stderr=subprocess.PIPE, check=False)
        if result.returncode:
            raise ValueError(f"{args[0]} failed: {result.stderr.decode(errors='replace').strip()}")
        return (result.stderr if stderr else result.stdout).decode("utf-8")

    def path(self, name, cwd=None):
        return Path(os.path.abspath((cwd or self.build) / name))

    def record(self, path):
        path = Path(path)
        name = str(path)
        if name not in self.files:
            real = path.resolve(strict=True)
            with real.open("rb") as stream:
                sha = hashlib.file_digest(stream, "sha256").hexdigest()
            self.files[name] = {"path": name, "resolvedPath": str(real),
                                "sha256": "sha256:" + sha, "bytes": real.stat().st_size}
        return self.files[name]

    def executable(self, name, cwd=None):
        if "/" in str(name):
            return self.path(name, cwd)
        resolved = shutil.which(str(name), path=self.env.get("PATH"))
        require(resolved, f"GNU tool not found: {name}")
        return Path(resolved)

    def tool(self, name, version=True, cwd=None):
        path = self.executable(name, cwd)
        if str(path) not in self.tools:
            tool = dict(self.record(path))
            if version:
                tool["version"] = self.run([path, "--version"]).splitlines()[0]
            self.tools[str(path)] = tool
        return path

    def validate_compilers(self):
        architecture, _ = TARGETS[self.platform]
        compilers = {}
        for key, language, subprocesses in (
            ("cCompiler", "c", ("cc1", "as", "collect2", "ld")),
            ("compiler", "c++", ("cc1plus", "as", "collect2", "ld")),
        ):
            compiler = self.tool(self.config[key])
            triple = self.run([compiler, "-dumpmachine"]).strip()
            require(triple.startswith(architecture + "-") and triple.endswith("-linux-gnu"),
                    f"GNU target {triple} does not match {self.platform}")
            sysroot_args = [f"--sysroot={self.sysroot}"] if self.sysroot else []
            macros = self.run([compiler, *sysroot_args, "-dM", "-E", "-x", language, "-"],
                              data=b"#include <features.h>\n")
            for symbol in ("__GNUC__", "__GLIBC__", f"__{architecture}__"):
                require(re.search(rf"^#define {symbol} ", macros, re.M),
                        f"{compiler} did not confirm GNU Linux glibc target symbol {symbol}")
            tools = {}
            for program in subprocesses:
                selected = self.run([compiler, f"-print-prog-name={program}"]).strip()
                tools[program] = str(self.tool(selected, version=program in ("as", "ld")))
            configured_linker = self.config.get("linker")
            if configured_linker:
                require(Path(tools["ld"]).samefile(configured_linker),
                        "Configured linker differs from the GNU driver's linker")
            specs = compiler.resolve().parent
            frontend = Path(tools[subprocesses[0]]).resolve().parent
            for candidate in (specs / "specs", frontend / "specs"):
                if candidate.is_file():
                    self.record(candidate)
            compilers[key] = {
                "targetTriple": triple,
                "sysroot": self.run([compiler, *sysroot_args, "-print-sysroot"]).strip(),
                "builtinSpecsHash": digest(self.run([compiler, "-dumpspecs"]).encode()),
                "targetMacrosHash": digest(macros.encode()),
                "tools": tools,
            }
        require(compilers["cCompiler"]["targetTriple"] == compilers["compiler"]["targetTriple"],
                "GNU C and C++ target triples differ")
        return compilers

    def actions(self):
        commands = self.run([self.config["ninja"], "-t", "commands", "ggartifact", "ggcore"])
        result = []
        for line in commands.splitlines():
            lexer = shlex.shlex(line, posix=True, punctuation_chars="&;|")
            lexer.whitespace_split = True
            lexer.commenters = ""
            tokens = list(lexer)
            cwd = self.build
            while tokens:
                end = tokens.index("&&") if "&&" in tokens else len(tokens)
                words, tokens = tokens[:end], tokens[end + 1:]
                require(words and not any(word in (";", "|", "||", "&") for word in words),
                        "Unsupported shell action in Ninja command")
                if words[0] == ":":
                    continue
                if words[0] == "cd":
                    require(len(words) == 2, "Unsupported Ninja working directory")
                    cwd = self.path(words[1], cwd)
                    continue
                path, args = self.executable(words[0], cwd), words[1:]
                kind = self.launchers.get(path)
                if path.resolve() == Path(sys.executable).resolve() and len(args) == 3 \
                        and self.path(args[0], cwd).resolve() == Path(__file__).resolve() \
                        and args[1] in ("stamp", "prepare", "verify"):
                    continue
                require(kind is not None, f"Unregistered executable in Ninja action: {path}")
                require(not any("@" in arg or arg.startswith(("-specs", "--specs", "-B",
                                                              "-wrapper", "-fplugin", "-fuse-ld",
                                                              "-flto", "-fmodule"))
                                for arg in args),
                        f"Unsupported indirect GNU tool input: {path}")
                for index, arg in enumerate(args):
                    if arg == "-Xlinker":
                        require(index + 1 < len(args)
                                and args[index + 1].startswith("--dependency-file="),
                                "Unregistered GNU pass-through linker option")
                    if arg.startswith("-Wl,"):
                        require(re.fullmatch(r"-Wl,(?:-z,max-page-size=\d+|--exclude-libs,ALL"
                                             r"|--dependency-file=[^,]+|--build-id(?:=sha1)?"
                                             r"|-soname,lib[A-Za-z0-9_.-]+\.so(?:\.\d+)*"
                                             r"|-rpath,[^,]+)", arg),
                                f"Unregistered GNU linker option: {arg}")
                if kind in ("compiler", "cCompiler"):
                    kind = "compile" if "-c" in args else "link"
                    require("-o" in args, f"GNU {kind} lacks explicit output")
                elif kind == "cmake":
                    require(args[:2] in (["-E", "rm"], ["-E", "cmake_symlink_library"]),
                            f"Unexpected CMake action: {args}")
                result.append({"kind": kind, "directory": str(cwd),
                               "tool": str(path), "arguments": args})
        require(any(action["kind"] == "compile" for action in result)
                and any(action["kind"] == "link" for action in result),
                "Ninja did not report compiler and linker actions")
        return result

    def compile_inputs(self, action):
        # GNU -M 展开真实包含路径和系统头文件，-MG 允许等待派生身份头。
        args = iter(action["arguments"])
        options = []
        for arg in args:
            if arg in ("-o", "-MT", "-MQ", "-MF"):
                next(args)
            elif arg not in ("-c", "-M", "-MD", "-MMD", "-MP", "-MG"):
                options.append(arg)
        cwd = Path(action["directory"])
        report = self.run([action["tool"], *options, "-M", "-MG", "-MT", "gg_identity"],
                          cwd=cwd).replace("\\\n", "")
        target, separator, dependencies = report.partition(":")
        require(separator and target == "gg_identity", "Unexpected GNU dependency report")
        headers = set()
        for name in shlex.split(dependencies.replace("$$", "$")):
            path = self.path(name, cwd)
            if (path == self.generated / HEADER
                    or name == HEADER and not path.exists()):
                continue
            require(path.is_file(), f"Missing GNU compilation input: {path}")
            headers.add(path)
        return sorted(headers)

    def resolve_library(self, option, search):
        names = [option[3:]] if option.startswith("-l:") else [
            f"lib{option[2:]}.so", f"lib{option[2:]}.a",
        ]
        path = next((directory / name for directory in search for name in names
                     if (directory / name).is_file()), None)
        require(path is not None, f"GNU linker library could not be resolved: {option}")
        return path

    def link_file(self, path, search, sysroot):
        path = self.path(path)
        if path in self.link_inputs or path in self.built_link_inputs:
            return
        if path.is_relative_to(self.build):
            if not path.name.endswith(".o"):
                self.built_link_inputs.add(path)
            return
        require(path.is_file(), f"Missing GNU linker input: {path}")
        self.link_inputs.add(path)
        with path.open("rb") as stream:
            first = stream.read(4096)
        if first.startswith((b"\x7fELF", b"!<arch>\n")):
            return
        # glibc 的 libc.so 等是 GNU ld 脚本，须继续绑定 GROUP/AS_NEEDED 引用。
        require(b"GNU ld script" in first, f"Unsupported GNU linker input: {path}")
        script = re.sub(r"/\*.*?\*/", "", path.read_text(), flags=re.S)
        script = re.sub(r"OUTPUT_FORMAT\s*\([^)]*\)", "", script)
        for token in re.findall(r"[^\s(),]+", script):
            if token in ("INPUT", "GROUP", "AS_NEEDED"):
                continue
            if token.startswith("-l"):
                candidate = self.resolve_library(token, search)
            elif token.startswith("=/"):
                candidate = Path(sysroot or "/") / token[2:]
            elif token.startswith("/"):
                candidate = Path(sysroot) / token[1:] if sysroot else Path(token)
                if not candidate.is_file() and not self.sysroot:
                    candidate = Path(token)
            else:
                candidate = next((directory / token for directory in [path.parent, *search]
                                  if (directory / token).is_file()), path.parent / token)
            self.link_file(candidate, search, sysroot)

    def link_action(self, action):
        cwd = Path(action["directory"])
        args = action["arguments"]
        driver = self.run([action["tool"], *args, "-###"], stderr=True, cwd=cwd)
        search = []
        linkage = []
        for line in driver.splitlines():
            if not line.startswith(" "):
                continue
            words = shlex.split(line)
            if words and Path(words[0]).name == "collect2":
                linkage = words
                break
        require(linkage, f"GNU driver did not report the collect2 link for {action['tool']}")
        self.tool(linkage[0], version=False, cwd=cwd)
        sysroot = next((arg.partition("=")[2] for arg in linkage if arg.startswith("--sysroot=")), "")
        for arg in linkage:
            if arg.startswith("-L"):
                name = arg[2:]
                search.append(self.path(Path(sysroot) / name[1:].lstrip("/")
                                        if name.startswith("=") else name, cwd))
        for index, arg in enumerate(linkage[1:], 1):
            if linkage[index - 1] in ("-o", "-soname", "--dependency-file", "-rpath"):
                continue
            if arg.startswith("-l"):
                self.link_file(self.resolve_library(arg, search), search, sysroot)
            elif arg.startswith("-plugin-opt="):
                plugin_arg = arg.removeprefix("-plugin-opt=")
                if plugin_arg.endswith("/lto-wrapper"):
                    self.tool(plugin_arg, version=False, cwd=cwd)
            elif not arg.startswith("-") and re.search(r"\.(o|a|so(?:\.\d+)*)$", arg):
                self.link_file(self.path(arg, cwd), search, sysroot)
        # collect2 每次试展开会产生随机的 LTO 临时输出名，本身没有输入字节。
        return [re.sub(r"^(-plugin-opt=-fresolution=).*/cc[A-Za-z0-9]+\.res$",
                       r"\g<1><temporary-output>", arg) for arg in linkage]

    def input_source_records(self):
        # 配置期读取的目录和 schema 进入标识，第三方只登记 GNU 实际看到的文件。
        for name in ("CMakeLists.txt",):
            self.record(self.source / name)
        for name in ("artifact", "cmake", "core", "engine", "tools/compiler-identity"):
            for path in sorted((self.source / name).rglob("*")):
                if path.is_file() and path.suffix in {".json", ".sql", ".cmake", ".in", ".py"}:
                    self.record(path)
        for name in ("generated/contracts.hpp", "build.ninja", "CMakeFiles/rules.ninja"):
            self.record(self.build / name)

    def capture(self):
        for key in ("cmake", "ninja", "archiver", "ranlib"):
            self.tool(self.config[key])
        self.tool(sys.executable)
        compilers = self.validate_compilers()
        self.input_source_records()
        actions = self.actions()
        compilations = [action for action in actions if action["kind"] == "compile"]
        # 预处理只读源码；并行展开减少挂载文件系统上的多次等待。
        with ThreadPoolExecutor(max_workers=3) as pool:
            for action, headers in zip(compilations, pool.map(self.compile_inputs, compilations)):
                self.headers.update(headers)
                action["includes"] = [str(path) for path in headers]
        for action in actions:
            if action["kind"] == "link":
                action["resolvedArguments"] = self.link_action(action)
        for path in sorted(self.headers | self.link_inputs):
            self.record(path)
        tools = sorted(self.tools.values(), key=lambda record: record["path"])
        return {
            "schema": INPUT_SCHEMA,
            "configuration": self.config,
            "compilerTargets": compilers,
            "environment": {key: self.env[key] for key in
                            ("PATH", "LC_ALL", "SOURCE_DATE_EPOCH", "ZERO_AR_DATE")
                            if key in self.env},
            "files": sorted(self.files.values(), key=lambda record: record["path"]),
            "tools": tools,
            "actions": actions,
        }

    def catalog_hash(self):
        path = self.source / "engine/node-catalog.json"
        raw = path.read_bytes()
        generated = (self.generated / "contracts.hpp").read_bytes()
        match = re.search(rb'R"GGNODE\((.*?)\)GGNODE"', generated, re.S)
        require(match and match.group(1) == raw,
                "Generated contract does not embed the source node catalog")
        catalog = json.loads(raw, parse_float=lambda value: value)
        # 当前 catalog 数字都为整数，其他类型可能需要 C++ dump 的专门兼容规则。
        require(catalog == json.loads(raw), "Catalog floating point requires C++ canonical encoding")
        return digest(encoded(catalog))

    def verify(self, identity, identity_hash, compiler_build):
        existing = self.build / "compiler-build-inputs.json"
        prepared = json.loads(existing.read_bytes())
        differing = [key for key in sorted(prepared.keys() | identity.keys())
                     if prepared.get(key) != identity.get(key)]
        require(not differing, "Linux compiler inputs changed during the build: "
                + ", ".join(differing))
        libraries = []
        for name in LIBRARIES:
            path = self.build / name
            with path.open("rb") as stream:
                header = stream.read(20)
                require(header[:6] == b"\x7fELF\x02\x01" and len(header) == 20
                        and struct.unpack_from("<HH", header, 16) == (3, TARGETS[self.platform][1]),
                        f"{name} is not the expected 64-bit Linux shared object")
            libraries.append({"relativeFile": name, **self.record(path)})
        require(compiler_build.encode() + b"\0" in (self.build / LIBRARIES[0]).read_bytes(),
                "Linux Artifact does not embed its compiler identity")
        # Ninja记录的实际编译/链接依赖须由当前动作预先解析。
        allowed = {path.resolve(strict=True) for path in self.headers | self.link_inputs}
        for output, must_have_dependencies in self.output_paths(identity["actions"]):
            report = self.run([self.config["ninja"], "-t", "deps", output])
            if must_have_dependencies:
                require("(VALID)" in report.splitlines()[0] if report.splitlines() else False,
                        f"Missing or stale Ninja dependency record for {output}")
            for line in report.splitlines():
                if not line.startswith("    "):
                    continue
                path = self.path(line.strip())
                if path.is_relative_to(self.build) and path.suffix in {".o", ".a", ".so"}:
                    continue
                require(path == self.generated / HEADER or path.resolve(strict=True) in allowed,
                        f"Unaccounted Ninja dependency for {output}: {path}")
        return {"schema": RECEIPT_SCHEMA, "kind": "development_build_consistency",
                "compilerBuildInputsHash": identity_hash, "compilerBuild": compiler_build,
                "platform": self.platform, "files": libraries}

    def output_paths(self, actions):
        for action in actions:
            if action["kind"] in ("compile", "link"):
                args = action["arguments"]
                output = self.path(args[args.index("-o") + 1], Path(action["directory"]))
                has_depfile = any("--dependency-file=" in arg for arg in args)
                yield output.relative_to(self.build).as_posix(), action["kind"] == "compile" or has_depfile


def main():
    require(len(sys.argv) == 3 and sys.argv[1] in ("stamp", "prepare", "verify"),
            "usage: linux-build.py {stamp,prepare,verify} compiler-configuration.json")
    phase, config_file = sys.argv[1:]
    inputs = BuildInputs(json.loads(Path(config_file).read_bytes()))
    capture = inputs.capture()
    generated = inputs.generated
    stamp = digest(encoded(capture))
    stamp_bytes = f"#pragma once\n// {stamp}\n".encode()
    if phase == "stamp":
        write(generated / "compiler-input-stamp.hpp", stamp_bytes)
        return
    require((generated / "compiler-input-stamp.hpp").read_bytes() == stamp_bytes,
            "Linux compiler inputs differ from the pre-compilation stamp")
    # 静态归档和 SQLite 已构建，绑定实际链接字节且避开最终 Artifact 自引用。
    capture["builtLinkInputs"] = [inputs.record(path) for path in sorted(inputs.built_link_inputs)]
    capture["catalogHash"] = inputs.catalog_hash()
    identity_hash = digest(encoded(capture))
    compiler_build = BUILD_PREFIX + identity_hash.removeprefix("sha256:")
    if phase == "prepare":
        write(generated / "compiler-packages.json",
              encoded({"schema": "gg-compiler-tools-linux-dev-1", "tools": capture["tools"]}) + b"\n")
        write(inputs.build / "compiler-build-inputs.json", encoded(capture) + b"\n")
        write(generated / HEADER,
              f'#pragma once\ninline constexpr char gg_compiler_build[]="{compiler_build}";\n'.encode())
    else:
        receipt = inputs.verify(capture, identity_hash, compiler_build)
        write(inputs.build / "compiler-build-verified.json", encoded(receipt) + b"\n")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, IndexError, StopIteration) as error:
        sys.exit(f"Linux compiler identity: {error}")
