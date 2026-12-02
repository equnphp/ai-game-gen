#!/usr/bin/env python3
"""用独立 SDK 工具读回共享组装器生成的未签 APK。"""

import argparse
import json
from pathlib import Path
import re
import struct
from zipfile import ZIP_STORED, ZipFile

from build import AndroidTools, BUDGET, SIGNING_MAGIC, check, descriptor, digest, encode, execute, regular


def verify_archive(apk, model):
    check(22 <= regular(apk).stat().st_size <= BUDGET, "APK 文件长度不合法")
    with apk.open("rb") as stream:
        stream.seek(-22, 2)
        eocd = stream.read(22)
        check(eocd[:4] == b"PK\x05\x06" and eocd[-2:] == b"\0\0", "APK 目录结尾不合法")
        size, central = struct.unpack_from("<II", eocd, 12)
        check(central >= 24 and central + size == stream.tell() - 22, "APK 目录边界不合法")
        stream.seek(central - len(SIGNING_MAGIC))
        check(stream.read(len(SIGNING_MAGIC)) != SIGNING_MAGIC, "应为未签 APK")
    descriptors = [model["dex"], *model["resources"], *model["assets"]]
    expected = {entry["path"]: entry for entry in descriptors}
    check(len(expected) == len(descriptors), "模型含重复成员")
    with ZipFile(apk) as archive:
        members = archive.infolist()
        names = [member.filename for member in members]
        checked_names = set(expected) | {"AndroidManifest.xml", "resources.arsc"}
        check(len(names) == len(checked_names) and set(names) == checked_names, "APK 成员集合不同")
        for item in members:
            path = item.filename
            check(item.compress_type == ZIP_STORED, "SDK 读取的未签 APK 含未预期压缩")
            if path in expected:
                row = expected[path]
                check(item.file_size == row["bytes"], "APK 成员长度不同")
                actual = archive.read(item)
                check(len(actual) == row["bytes"] and digest(actual) == row["sha256"],
                      "APK 读回成员摘要不同")
    return names


def verify_model(tools, apk, model):
    manifest = model["manifest"]
    badging = execute([tools.aapt2, "dump", "badging", apk])
    fixed = [
        f"package: name='{manifest['applicationId']}' versionCode='{manifest['versionCode']}' "
        f"versionName='{manifest['versionName']}'",
        "minSdkVersion:'26'", "targetSdkVersion:'36'",
        "launchable-activity: name='org.gamegen.player.PlayerActivity'",
        f"application-label:'{manifest['label']}'",
    ]
    check(all(field in badging for field in fixed), "aapt2 读回包名、版本、SDK、入口或标签不一致")
    check("uses-permission:" not in badging, "离线探针出现权限请求")
    tree = execute([tools.aapt2, "dump", "xmltree", apk, "--file", "AndroidManifest.xml"])
    debug = str(manifest["debuggable"]).lower()
    check(
        f"debuggable(0x0101000f)={debug}" in tree
        and "exported(0x01010010)=true" in tree
        and "allowBackup(0x01010280)=false" in tree
        and "usesCleartextTraffic(0x010104ec)=false" in tree
        and "label(0x01010001)=@0x7f040000" in tree
        and "icon(0x01010002)=@0x7f030000" in tree,
        "aapt2 读回应用安全、标签或 launcher 图标属性不同",
    )
    orientation = re.search(r"screenOrientation\(0x0101001e\)=(-?\d+)", tree)
    actual = orientation.group(1) if orientation else "-1"
    check(actual == {"portrait": "1", "landscape": "0", "auto": "-1"}[manifest["orientation"]],
          "aapt2 读回游戏方向不同")

    resources = execute([tools.aapt2, "dump", "resources", apk])
    required = [
        f"Package name={manifest['applicationId']} id=7f",
        "resource 0x7f010000 color/player_icon_background",
        "resource 0x7f020000 drawable/player_icon_mark",
        "resource 0x7f030000 mipmap/player_icon",
        "resource 0x7f040000 string/player_label",
        f'"{manifest["label"]}"',
    ]
    required += [entry["path"] for entry in model["resources"]]
    check(all(field in resources for field in required), "aapt2 读回资源 ID、文字或图标不同")
    icon = execute([
        tools.aapt2, "dump", "xmltree", apk, "--file",
        "res/mipmap-anydpi-v26/player_icon.xml",
    ])
    check(
        "E: adaptive-icon" in icon
        and re.search(r"A: .*drawable\([^)]+\)=@0x7f010000", icon)
        and re.search(r"A: .*drawable\([^)]+\)=@0x7f020000", icon),
        "aapt2 读回 adaptive 图标资源引用不同",
    )
    return {"badging": badging, "manifest": tree, "resources": resources, "adaptiveIcon": icon}


def verify(args):
    raw = regular(args.model).read_bytes()
    check(digest(raw) == args.model_sha256, "模型读取摘要不同")
    model = json.loads(raw)
    check(encode(model) == raw and model["schema"] == "gg-android-player-assembly-input/1", "模型不合法")
    tools = AndroidTools(args.android_sdk, args.jdk)
    names = verify_archive(args.apk, model)
    execute([tools.zipalign, "-c", "4", args.apk])
    details = verify_model(tools, args.apk, model)
    output = {
        "apk": descriptor(args.apk), "modelSha256": args.model_sha256,
        "files": names, "formatChecked": True, "signature": "not_run",
        "deviceOpen": "not_run", "toolFiles": tools.describe(("aapt2", "zipalign")), **details,
    }
    print(encode(output).decode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("android-sdk", "jdk", "apk", "model"):
        parser.add_argument(f"--{name}", type=Path, required=True)
    parser.add_argument("--model-sha256", required=True)
    try:
        verify(parser.parse_args())
    except (ValueError, OSError, KeyError) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()
