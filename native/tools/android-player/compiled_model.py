#!/usr/bin/env python3
"""为共享 C++ 组装器从已验证的 SDK 探针导出固定编译输入。"""

import argparse
from pathlib import Path
from zipfile import ZipFile

from build import BUDGET, ICON_DENSITIES, check, check_identity, digest, encode, file_digest, regular


def descriptor(path, data):
    return {"path": path, "bytes": len(data), "sha256": digest(data)}


def convert(args):
    # 探针是封闭的组件源。此工具只取固定壳和 logo，动态二进制清单和资源表由 C++ 重建。
    check(file_digest(regular(args.sdk_probe)) == args.probe_sha256, "SDK 探针摘要不同")
    raw_shell = regular(args.shell_receipt).read_bytes()
    check(digest(raw_shell) == args.shell_receipt_sha256, "壳回执摘要不同")
    import json
    shell = json.loads(raw_shell)
    check(
        encode(shell) == raw_shell and shell["activity"] == "org.gamegen.player.PlayerActivity",
        "壳回执不匹配",
    )
    check_identity(args.package, args.version_code, args.version_name, args.label)
    resources = {"res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml"}
    resources.update(f"res/mipmap-{density}-v4/player_icon.png" for density in ICON_DENSITIES)
    assets = {
        "assets/game/index.html", "assets/game/probe.js", "assets/game/file-manifest.json",
        "assets/licenses/androidx-apache-license.txt", "assets/licenses/androidx-notice.txt",
    }
    with ZipFile(args.sdk_probe) as apk:
        names = apk.namelist()
        expected = assets | resources | {"AndroidManifest.xml", "resources.arsc", "classes.dex"}
        check(len(names) == len(expected) and set(names) == expected, "SDK 探针文件集合不一致")
        total = sum(apk.getinfo(name).file_size for name in expected)
        check(total <= BUDGET, "SDK 探针超过输入预算")
        files = {name: apk.read(name) for name in sorted(assets | resources | {"classes.dex"})}
    actual_dex = descriptor("classes.dex", files["classes.dex"])
    check(
        {"bytes": actual_dex["bytes"], "sha256": actual_dex["sha256"]} == shell["artifact"],
        "探针 DEX 与组件壳不匹配",
    )
    model = {
        "schema": "gg-android-player-assembly-input/1",
        "manifest": {
            "applicationId": args.package,
            "versionCode": args.version_code,
            "versionName": args.version_name,
            "label": args.label,
            "orientation": args.orientation,
            "debuggable": args.debuggable,
        },
        "dex": actual_dex,
        "resources": [descriptor(name, files[name]) for name in sorted(resources)],
        "assets": [descriptor(name, files[name]) for name in sorted(assets)],
    }
    output = args.output.absolute()
    output.mkdir(parents=True, exist_ok=False)
    for name, data in files.items():
        target = output / name
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as stream:
            stream.write(data)
    raw_model = encode(model)
    (output / "assembly-input.json").write_bytes(raw_model)
    print(digest(raw_model))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("sdk-probe", "shell-receipt", "output"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    for name in ("probe-sha256", "shell-receipt-sha256", "package", "version-name", "label"):
        parser.add_argument(f"--{name}", required=True)
    parser.add_argument("--version-code", type=int, required=True)
    parser.add_argument("--orientation", choices=("auto", "portrait", "landscape"), default="auto")
    parser.add_argument("--debuggable", action="store_true")
    try:
        convert(parser.parse_args())
    except (ValueError, OSError, KeyError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
