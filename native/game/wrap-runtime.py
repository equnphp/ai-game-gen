#!/usr/bin/env python3
"""离线拼接 Emscripten 胶水并生成同批游戏运行时收据。"""

import argparse
import hashlib
import json
import os
from pathlib import Path
from uuid import uuid4

# wrapper 模板里的胶水占位标记；纯 ASCII，按字节匹配可兼容 CRLF/BOM 等编码细节
MARKER = b"// @GAMEGEN_GENERATED_GLUE@"


def sha256_hex(data):
    # 裸的小写十六进制摘要，与基线 crypto hex 输出一致
    return hashlib.sha256(data).hexdigest()


def atomic_write(destination, payload):
    # 同目录独占临时文件，重试或并行工序不会复用上一写入的临时路径。
    partial = destination.with_name(f".{destination.name}.{uuid4().hex}.partial")
    try:
        with partial.open("xb") as handle:
            handle.write(payload)
        os.replace(partial, destination)
    finally:
        if partial.exists():
            partial.unlink()


def main():
    parser = argparse.ArgumentParser(description="静态拼接生成胶水到 wrapper 模板（可选输出 pair 收据）")
    parser.add_argument("template", type=Path, help="wrapper 模板路径")
    parser.add_argument("generated", type=Path, help="已生成的胶水路径")
    parser.add_argument("output", type=Path, help="包装后的 JS 输出路径")
    parser.add_argument("inventory", type=Path, nargs="?", help="可选 inventory JSON 路径")
    parser.add_argument("--factory-only", action="store_true",
                        help="WebAudio 浏览器路线：输出即 MODULARIZE 胶水原字节，不做 CJS 包装")
    args = parser.parse_args()

    if args.factory_only:
        # 浏览器页面按经典脚本加载胶水，顶层 var GameGenRuntimeFactory 成为全局；不做任何包装与改写。
        output = args.generated.read_bytes()
    else:
        # 全程按字节处理：不解码不重编码，CRLF/BOM/有效 UTF-8 与胶水字节保持一模一样
        template = args.template.read_bytes()

        # 标记必须恰好出现一次；随后只替换这一次
        if template.count(MARKER) != 1:
            raise SystemExit("Wrapper marker mismatch")
        output = template.replace(MARKER, args.generated.read_bytes(), 1)

    # 收据先在内存里备好，落盘时保证 JS 先写、receipt 最后写
    receipt_bytes = None
    pair_path = None
    if args.inventory is not None:
        inventory = json.loads(args.inventory.read_bytes())

        # 收据始终登记成品名称；正常构建使用即将写出的 JS 字节。
        directory = args.output.parent
        game_js = output if args.output.name == "game-runtime.js" else (directory / "game-runtime.js").read_bytes()
        wasm = (directory / "game-runtime.wasm").read_bytes()

        # 嵌套 files 顺序保持 js 在前、wasm 在后，字段名顺序与基线一致
        files = [
            {"name": "game-runtime.js", "bytes": len(game_js), "sha256": sha256_hex(game_js)},
            {"name": "game-runtime.wasm", "bytes": len(wasm), "sha256": sha256_hex(wasm)},
        ]

        # 字段顺序与 schema/ABI/flags 取值均照抄基线对象字面量
        receipt = {
            "schema": "gg-game-runtime-pair-1",
            "abi": "1.1",
            "profileId": inventory["profileId"],
            "profileHash": inventory["profileHash"],
            "runtimeBuild": inventory["runtimeBuild"],
            "variant": inventory["identity"]["variant"],
            "files": files,
            "initialization": "not_run",
            "world_scenarios": "not_run",
            "compatibility_verified": False,
            "quality_verified": False,
            "release_permitted": False,
        }
        # 两空格缩进、非 ASCII 不转义、UTF-8 无 BOM、末尾补一个 LF
        receipt_bytes = (json.dumps(receipt, ensure_ascii=False, indent=2) + "\n").encode("utf-8")
        pair_path = directory / "game-runtime.pair.json"

    # 先原子写包装后的 JS，receipt 最后原子更新
    atomic_write(args.output, output)
    if receipt_bytes is not None:
        atomic_write(pair_path, receipt_bytes)


if __name__ == "__main__":
    main()
