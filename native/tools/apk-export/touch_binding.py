#!/usr/bin/env python3
"""从真实的同代运行时和触控文件生成 Android 私有安装绑定。"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import sys

RULE = "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046"
PROFILE = "gg-wasm32-apk-main-touch-dev-1"
MAX_BYTES = 256 * 1024 * 1024
HEX = re.compile(r"[0-9a-f]{64}\Z")
GENERATION = re.compile(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,63}\Z")


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError("JSON 存在重复字段: " + key)
        result[key] = value
    return result


def read_input(name, path, expected=None):
    # 只读取调用方明确给出的真实文件，并在指定预期摘要时核对原字节。
    file = Path(path)
    if not file.is_absolute() or file.is_symlink() or not file.is_file():
        raise ValueError(f"{name}: 必须是绝对路径的普通文件")
    with file.open("rb") as stream:
        data = stream.read(MAX_BYTES + 1)
    if not data or len(data) > MAX_BYTES:
        raise ValueError(f"{name}: 文件为空或超出 256 MiB")
    actual = digest(data)
    if expected is not None and expected != actual:
        raise ValueError(f"{name}: 原字节摘要不匹配，实际 {actual}")
    return data


def build_binding(generation, pair_bytes, javascript, wasm, core, host, index, bootstrap):
    if not isinstance(generation, str) or not GENERATION.fullmatch(generation) or ".." in generation:
        raise ValueError("generation 不符合 Android 安装代次规则")
    try:
        pair = json.loads(pair_bytes.decode("utf-8"), object_pairs_hook=unique_object,
                          parse_constant=lambda _: (_ for _ in ()).throw(ValueError("非法 JSON 数值")))
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ValueError("runtime pair 不是有效 UTF-8 JSON") from error
    if not isinstance(pair, dict) or pair.get("schema") != "gg-game-runtime-pair-1" or \
            pair.get("abi") != "1.1" or pair.get("profileId") != PROFILE:
        raise ValueError("runtime pair 的 schema、ABI 或 profile 不匹配")
    profile = pair.get("profileHash")
    build = pair.get("runtimeBuild")
    if not isinstance(profile, str) or not profile.startswith("sha256:") or not HEX.fullmatch(profile[7:]) or \
            not isinstance(build, str) or not re.fullmatch(r"gg-game-abi1\.1-[0-9a-f]{16}", build):
        raise ValueError("runtime pair 的 profileHash 或 runtimeBuild 无效")
    rows = pair.get("files")
    if not isinstance(rows, list):
        raise ValueError("runtime pair 缺少文件清单")
    # 同一代 JS/WASM 的成员名、大小和原始摘要必须分别唯一吻合。
    for name, data in (("game-runtime.js", javascript), ("game-runtime.wasm", wasm)):
        matching = [row for row in rows if isinstance(row, dict) and row.get("name") == name]
        if len(matching) != 1 or type(matching[0].get("bytes")) is not int or \
                matching[0]["bytes"] != len(data) or matching[0].get("sha256") != digest(data)[7:]:
            raise ValueError("runtime pair 文件不匹配: " + name)

    def desc(path, data, mime=None):
        result = {"path": path, "bytes": len(data), "sha256": digest(data)}
        if mime is not None:
            result["mime"] = mime
        return result

    return {
        "schema": "gg-apk-main-touch-host-binding/1", "componentId": "apk-webview-offline/1",
        "hostPlatform": "android-arm64", "targetRulesetHash": RULE,
        "runtimeProfileId": PROFILE, "runtimeProfileHash": profile, "runtimeBuild": build,
        "runtimePairHash": digest(pair_bytes), "bridgeId": "gg-game-touch/1", "bridgeVersion": 1,
        "generation": generation,
        "runtimePair": desc("provenance/apk-game-runtime.pair.json", pair_bytes),
        "touchCore": desc("assets/game/host/apk-touch-core.js", core, "text/javascript"),
        "touchHost": desc("assets/game/host/apk-touch-host.js", host, "text/javascript"),
        "bootstrapEntry": desc("assets/game/index.html", index, "text/html"),
        "bootstrapScript": desc("assets/game/host/apk-player-bootstrap.js", bootstrap, "text/javascript"),
        "scriptOrder": ["runtime/game-runtime.js", "host/apk-touch-core.js",
                        "host/apk-touch-host.js", "host/apk-player-bootstrap.js"],
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--generation", required=True)
    names = ("runtime-pair", "runtime-js", "runtime-wasm", "touch-core", "touch-host", "bootstrap-entry", "bootstrap-script")
    for name in names:
        parser.add_argument("--" + name, required=True)
        parser.add_argument("--" + name + "-sha256", help="可选的 sha256: 原字节预期摘要")
    parser.add_argument("--output", required=True, help="绑定文件绝对路径；已存在时仅允许相同字节")
    args = parser.parse_args()
    try:
        data = [read_input(name, getattr(args, name.replace("-", "_")),
                           getattr(args, name.replace("-", "_") + "_sha256")) for name in names]
        raw = canonical(build_binding(args.generation, *data))
        output = Path(args.output)
        if not output.is_absolute() or output.is_symlink():
            raise ValueError("输出必须是绝对路径，且不能是符号链接")
        # 已存在的不同文件不覆盖，避免把其他构建代次的绑定悄然替换。
        try:
            with output.open("xb") as stream:
                try:
                    stream.write(raw)
                    stream.flush()
                    os.fsync(stream.fileno())
                except BaseException:
                    stream.close()
                    output.unlink(missing_ok=True)
                    raise
        except FileExistsError:
            if not output.is_file() or output.read_bytes() != raw:
                raise ValueError("输出文件已存在且内容不同")
        print(json.dumps({"output": str(output), "bytes": len(raw), "sha256": digest(raw)}, ensure_ascii=False))
    except (OSError, ValueError) as error:
        print("touch_binding: " + str(error), file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
