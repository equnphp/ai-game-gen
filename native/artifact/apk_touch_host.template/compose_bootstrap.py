#!/usr/bin/env python3
"""拼接 APK 主视口启动脚本 apk-player-bootstrap.js。

来源只有两份：H5 整图 PNG 路线共用的呈现器 artifact/h5/quad80-png.template（仅去掉行首 export，
函数体逐字节保留）和本目录的 apk-player-bootstrap.body.js。呈现器保持单一来源，APK 不另维护副本。

用法：
  python compose_bootstrap.py           只核对已拼好的文件与两份来源一致，不一致退出 1
  python compose_bootstrap.py --write   重新写出 apk-player-bootstrap.js
"""

import pathlib
import sys

HERE = pathlib.Path(__file__).resolve().parent
PRESENTER = HERE.parent / "h5" / "quad80-png.template"
BODY = HERE / "apk-player-bootstrap.body.js"
OUTPUT = HERE / "apk-player-bootstrap.js"
EXPORTED = b"export function createSpritePresenter("
HEADER = (
    "// APK 主视口开发档（profile gg-wasm32-apk-main-touch-dev-1）启动脚本。由 compose_bootstrap.py 生成，请勿直接修改：\n"
    "// 改动启动逻辑请编辑 apk-player-bootstrap.body.js，再运行 python compose_bootstrap.py --write。\n"
    "// 经典脚本：无 import/export、无 eval/new Function、无内联脚本；加载顺序见 index.template.html。\n"
)
MARK = (
    "// ---- 以下 WebGL 呈现器逐字节取自 artifact/h5/quad80-png.template（仅去掉行首 export），请勿在此修改 ----\n"
)


def lf(data: bytes) -> bytes:
    # 行尾统一为 LF：不同检出方式的 CRLF 不改变拼接结果与身份摘要。
    return data.replace(b"\r\n", b"\n")


def compose() -> bytes:
    presenter = lf(PRESENTER.read_bytes())
    if presenter.count(EXPORTED) != 1:
        raise SystemExit("presenter template changed: expected one exported createSpritePresenter")
    presenter = MARK.encode("utf-8") + presenter.replace(EXPORTED, b"function createSpritePresenter(")
    if b"\nexport " in presenter or b"\nimport " in presenter or b"\nexport{" in presenter:
        raise SystemExit("presenter template still contains module syntax")
    body = lf(BODY.read_bytes())
    if b"function createSpritePresenter" in body:
        raise SystemExit("body must not re-declare the presenter")
    return HEADER.encode("utf-8") + presenter.rstrip(b"\n") + b"\n\n" + body


def main() -> int:
    data = compose()
    if "--write" in sys.argv[1:]:
        OUTPUT.write_bytes(data)
        print(f"wrote {OUTPUT.name}: {len(data)} bytes")
        return 0
    current = lf(OUTPUT.read_bytes()) if OUTPUT.exists() else b""
    if current != data:
        print("apk-player-bootstrap.js is out of date; run: python compose_bootstrap.py --write")
        return 1
    print(f"apk-player-bootstrap.js matches its sources: {len(data)} bytes")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())