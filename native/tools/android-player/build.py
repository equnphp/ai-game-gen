#!/usr/bin/env python3
"""用本机 Android SDK 构建固定玩家壳及离线组装探针。"""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile
import xml.etree.ElementTree as ET
import zlib
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile, ZipInfo

ROOT = Path(__file__).resolve().parent
JAVA = ROOT / "java/org/gamegen/player/PlayerActivity.java"
ACTIVITY = "org.gamegen.player.PlayerActivity"
SDK_VERSION = 36
MIN_SDK = 26
BUILD_TOOLS_VERSION = "36.0.0"
BUDGET = 268435456
ANDROID = "http://schemas.android.com/apk/res/android"
SIGNING_MAGIC = b"APK Sig Block 42"
V2_ID = 0x7109871A
RSA_SHA256 = 0x0103
CLOSURE = {
    "androidx.webkit:webkit:1.12.1": (
        "androidx/webkit/WebViewAssetLoader.class",
        "androidx/webkit/WebViewAssetLoader$Builder.class",
        "androidx/webkit/WebViewAssetLoader$PathMatcher.class",
        "androidx/webkit/WebViewAssetLoader$PathHandler.class",
    ),
    "androidx.core:core:1.13.1": (
        "androidx/core/util/Pair.class",
        "androidx/core/util/ObjectsCompat.class",
    ),
}
ANDROIDX_DIGEST = {
    "androidx.webkit:webkit:1.12.1": "sha256:18a0a51ad129e0c8563f031d46c8a7e61169f56ae84e562a0d75686941262111",
    "androidx.core:core:1.13.1": "sha256:2c27de199535675005553066597a4b20fa1eea7c228ab4ef6b32b5fe39ca1f59",
}
ICON_DENSITIES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}
ICON_RESOURCE_IDS = {
    "color/player_icon_background": "0x7f010000",
    "drawable/player_icon_mark": "0x7f020000",
    "mipmap/player_icon": "0x7f030000",
    "string/player_label": "0x7f040000",
}
ET.register_namespace("android", ANDROID)


def check(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def file_digest(path):
    with path.open("rb") as stream:
        return "sha256:" + hashlib.file_digest(stream, "sha256").hexdigest()


def descriptor(path):
    return {"bytes": path.stat().st_size, "sha256": file_digest(path)}


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), sort_keys=True).encode()


def regular(path):
    check(path.is_file() and not path.is_symlink(), "缺少固定本机工具或文件")
    return path


def tool_environment():
    visible = {"SYSTEMROOT", "WINDIR", "TEMP", "TMP", "TMPDIR", "HOME", "USERPROFILE"}
    return {key: value for key, value in os.environ.items() if key.upper() in visible}


def execute(command, *, sensitive=False, environment=None):
    # 工具诊断在内存中消化。签名失败不转抛进程参数、密钥路径、环境或提供方输出。
    result = subprocess.run(
        [str(item) for item in command], capture_output=True,
        env=tool_environment() if environment is None else environment, check=False,
    )
    if result.returncode:
        detail = f"工具执行失败（{Path(command[0]).name}，退出 {result.returncode}）"
        if not sensitive:
            detail += "\n" + result.stderr.decode("utf-8", errors="replace").strip()[:3000]
        raise ValueError(detail)
    return result.stdout.decode("utf-8", errors="replace").replace("\r\n", "\n")


def executable(directory, name):
    return regular(directory / (name + (".exe" if os.name == "nt" else "")))


class AndroidTools:
    def __init__(self, sdk, jdk):
        platform = sdk / "platforms/android-36"
        tools = sdk / "build-tools" / BUILD_TOOLS_VERSION
        properties = (platform / "source.properties").read_text().splitlines()
        check(
            "AndroidVersion.ApiLevel=36" in properties and "Pkg.Revision=2" in properties,
            "需要 android-36 平台 revision 2",
        )
        check(
            "Pkg.Revision=36.0.0" in (tools / "source.properties").read_text().splitlines(),
            "需要 Android Build Tools 36.0.0",
        )
        self.platform = regular(platform / "android.jar")
        self.java = executable(jdk / "bin", "java")
        self.javac = executable(jdk / "bin", "javac")
        self.aapt = executable(tools, "aapt")
        self.aapt2 = executable(tools, "aapt2")
        self.zipalign = executable(tools, "zipalign")
        self.dexdump = executable(tools, "dexdump")
        self.d8 = regular(tools / "lib/d8.jar")
        self.apksigner = regular(tools / "lib/apksigner.jar")

    def describe(self, names):
        return {name: descriptor(getattr(self, name)) for name in names}

    def d8_command(self):
        return [self.java, "-cp", self.d8, "com.android.tools.r8.D8"]

    def sign_command(self):
        return [self.java, "-jar", self.apksigner]


def new_zip_entry(name, data, archive, compression=ZIP_DEFLATED):
    entry = ZipInfo(name, (1980, 1, 1, 0, 0, 0))
    entry.compress_type = compression
    archive.writestr(entry, data)


def build_shell(tools, webkit, core, stage):
    classes = stage / "classes"
    classes.mkdir()
    dex = stage / "dex"
    dex.mkdir()
    dependencies = stage / "androidx-closure.jar"
    source_inputs = {}
    with ZipFile(dependencies, "w") as sliced:
        for coordinate, aar in zip(CLOSURE, (webkit, core), strict=True):
            _, module, version = coordinate.split(":")
            check(aar.name == f"{module}-{version}.aar", "AndroidX 输入版本不同")
            identified = descriptor(regular(aar))
            check(identified["sha256"] == ANDROIDX_DIGEST[coordinate], "AndroidX 源制品摘要不同")
            with ZipFile(aar) as source:
                with ZipFile(io.BytesIO(source.read("classes.jar"))) as java:
                    members = CLOSURE[coordinate]
                    for member in members:
                        new_zip_entry(member, java.read(member), sliced)
                if module == "webkit":
                    license_name = "META-INF/androidx/webkit/webkit/LICENSE.txt"
                    (stage / "androidx-apache-license.txt").write_bytes(source.read(license_name))
            source_inputs[coordinate] = {
                "artifact": identified, "classes": list(members), "license": "Apache-2.0"
            }
    # 只收 WebViewAssetLoader 及其实际 Pair 闭包，不捆绑作者宿主或整个 AndroidX。
    separator = os.pathsep
    execute([
        tools.javac, "--release", "8", "-encoding", "UTF-8",
        "-classpath", f"{tools.platform}{separator}{dependencies}", "-d", classes, regular(JAVA),
    ])
    application = stage / "player-classes.jar"
    with ZipFile(application, "w") as compiled:
        for member in sorted(classes.rglob("*.class")):
            new_zip_entry(member.relative_to(classes).as_posix(), member.read_bytes(), compiled)
    execute([
        *tools.d8_command(), "--min-api", str(MIN_SDK), "--release",
        "--lib", tools.platform, "--output", dex, application, dependencies,
    ])
    result = regular(dex / "classes.dex")
    check([p.name for p in dex.iterdir()] == ["classes.dex"], "玩家壳应为单个 DEX")
    log = execute([tools.dexdump, result])
    check(f"L{ACTIVITY.replace('.', '/')};" in log, "DEX 缺少固定玩家入口")
    check("Landroidx/webkit/WebViewAssetLoader;" in log, "DEX 缺少锁定 asset loader")
    declared = re.findall(r"(?m)^\s*Class descriptor\s*:\s*'L([^;]+);'", log)
    expected = {member.removesuffix(".class") for group in CLOSURE.values() for member in group}
    check(
        expected <= set(declared) and
        all(x in expected or x.startswith(ACTIVITY.replace(".", "/")) for x in declared),
        "DEX 含未绑定类或少了 AndroidX 运行闭包",
    )
    receipt = {
        "artifact": descriptor(result),
        "activity": ACTIVITY,
        "entry": "https://appassets.androidplatform.net/assets/game/index.html",
        "inputs": {
            "source": descriptor(JAVA),
            "toolFiles": tools.describe(("platform", "java", "javac", "d8")),
            "dependencies": source_inputs,
        },
    }
    return result, receipt


def android_attrib(**properties):
    return {f"{{{ANDROID}}}{key}": str(value) for key, value in properties.items()}


def manifest_file(path, package, version, version_name, debug):
    manifest = ET.Element("manifest", {
        "package": package, **android_attrib(versionCode=version, versionName=version_name),
    })
    ET.SubElement(manifest, "uses-sdk", android_attrib(minSdkVersion=MIN_SDK, targetSdkVersion=SDK_VERSION))
    application = ET.SubElement(manifest, "application", android_attrib(
        label="@string/player_label", icon="@mipmap/player_icon",
        theme="@android:style/Theme.Material.NoActionBar.Fullscreen",
        allowBackup="false", usesCleartextTraffic="false", debuggable=str(debug).lower(),
    ))
    player = ET.SubElement(application, "activity", android_attrib(name=ACTIVITY, exported="true"))
    chooser = ET.SubElement(player, "intent-filter")
    ET.SubElement(chooser, "action", android_attrib(name="android.intent.action.MAIN"))
    ET.SubElement(chooser, "category", android_attrib(name="android.intent.category.LAUNCHER"))
    ET.ElementTree(manifest).write(path, encoding="utf-8", xml_declaration=True)


def player_values(path, label):
    value = ET.Element("resources")
    ET.SubElement(value, "string", {"name": "player_label", "formatted": "false"}).text = '"' + label.replace("\\", "\\\\").replace('"', '\\"') + '"'
    ET.SubElement(value, "color", {"name": "player_icon_background"}).text = "#243F87"
    ET.ElementTree(value).write(path, encoding="utf-8", xml_declaration=True)


def icon_resources(resources, label):
    values = resources / "values"
    values.mkdir(parents=True)
    player_values(values / "base.xml", label)
    drawings = resources / "drawable"
    drawings.mkdir()
    image = ET.Element("vector", android_attrib(width="108dp", height="108dp", viewportWidth=108, viewportHeight=108))
    ET.SubElement(image, "path", android_attrib(fillColor="#FFFFFF", pathData="M46,36 L76,54 L46,72 Z"))
    ET.ElementTree(image).write(drawings / "player_icon_mark.xml", encoding="utf-8", xml_declaration=True)
    icons = resources / "mipmap-anydpi-v26"
    icons.mkdir()
    icon = ET.Element("adaptive-icon")
    ET.SubElement(icon, "background", android_attrib(drawable="@color/player_icon_background"))
    ET.SubElement(icon, "foreground", android_attrib(drawable="@drawable/player_icon_mark"))
    ET.ElementTree(icon).write(icons / "player_icon.xml", encoding="utf-8", xml_declaration=True)
    for density, pixels in ICON_DENSITIES.items():
        target = resources / f"mipmap-{density}"
        target.mkdir()
        (target / "player_icon.png").write_bytes(player_icon(pixels))


def player_icon(size):
    # 组件默认图标与 adaptive 前景共享同一播放符号。输出 PNG 不依赖网络字体/图形库。
    scanlines = bytearray()
    for y in range(size):
        scanlines.append(0)
        py = (y + 0.5) / size - 0.5
        for x in range(size):
            px = (x + 0.5) / size - 0.5
            outside = max(0.0, abs(px) - 0.31)**2 + max(0.0, abs(py) - 0.31)**2 > 0.15**2
            triangle = -0.12 <= px <= 0.22 and abs(py) <= 0.22 * (0.22 - px) / 0.34
            scanlines.extend((0, 0, 0, 0) if outside else (255, 255, 255, 255) if triangle else (36, 63, 135, 255))

    def chunk(kind, payload):
        data = kind + payload
        return struct.pack(">I", len(payload)) + data + struct.pack(">I", zlib.crc32(data))

    return b"\x89PNG\r\n\x1a\n" + b"".join((
        chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)),
        chunk(b"IDAT", zlib.compress(scanlines, 9)),
        chunk(b"IEND", b""),
    ))


def probe_assets(assets, license_source):
    game = assets / "game"
    game.mkdir(parents=True)
    entries = {
        "index.html": (b"<!doctype html><meta charset=utf-8><title>Offline shell probe</title>"
                       b"<p>Offline player shell</p><script src='probe.js'></script>", "text/html"),
        "probe.js": (b"document.documentElement.dataset.probe='loaded';\n", "text/javascript"),
    }
    files = []
    for name, (raw, mime) in sorted(entries.items()):
        (game / name).write_bytes(raw)
        files.append({"path": name, "bytes": len(raw), "sha256": digest(raw), "mime": mime})
    (game / "file-manifest.json").write_bytes(encode({
        "format": "gg-android-player-template-probe/1", "files": files,
    }))
    third_party = assets / "licenses"
    third_party.mkdir()
    shutil.copyfile(license_source, third_party / "androidx-apache-license.txt")
    (third_party / "androidx-notice.txt").write_text(
        "AndroidX WebKit WebViewAssetLoader and AndroidX Core utility classes.\n"
        "Copyright The Android Open Source Project.\n"
        "Source: https://android.googlesource.com/platform/frameworks/support/\n"
        "Dependencies are distributed under the Apache License 2.0.\n",
        encoding="utf-8",
    )


def check_identity(package, version, version_name, label):
    check(
        isinstance(package, str) and re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*)+", package),
        "Android applicationId 不合法",
    )
    check(type(version) is int and 1 <= version <= 2147483647, "versionCode 超出开发规则")
    for value in (version_name, label):
        check(
            isinstance(value, str) and bool(value.strip()) and all(ord(c) >= 32 for c in value)
            and value[0] not in "@?" and len(value.encode()) <= 255,
            "版本名或应用名不合法",
        )


def link_resources(tools, stage, resources, manifest, *, assets=None, stable_ids=None):
    compiled = stage / "resources.zip"
    execute([tools.aapt2, "compile", "--dir", resources, "-o", compiled])
    base = stage / "base.zip"
    options = []
    if assets is not None:
        options.extend(("-A", assets))
    if stable_ids is not None:
        options.extend(("--stable-ids", stable_ids))
    execute([
        tools.aapt2, "link", "-I", tools.platform, "--manifest", manifest, *options,
        "--min-sdk-version", str(MIN_SDK), "--target-sdk-version", str(SDK_VERSION),
        "-o", base, compiled,
    ])
    return base


def build_unsigned(tools, stage, dex, assets, args):
    manifest = stage / "AndroidManifest.xml"
    manifest_file(manifest, args.package, args.version_code, args.version_name, args.build_type == "debug")
    resources = stage / "res"
    player_values(resources / "values/base.xml", args.label)
    base = link_resources(tools, stage, resources, manifest, assets=assets)
    unsigned = stage / "unsigned.apk"
    with ZipFile(base) as old, ZipFile(unsigned, "w") as target:
        for member in old.infolist():
            new_zip_entry(member.filename, old.read(member), target, member.compress_type)
        new_zip_entry("classes.dex", dex.read_bytes(), target, ZIP_STORED)
    aligned = stage / "aligned.apk"
    execute([tools.zipalign, "-f", "4", unsigned, aligned])
    return aligned


def secret_environment():
    names = ("GG_APK_STORE_PASSWORD", "GG_APK_KEY_PASSWORD")
    check(all(os.environ.get(name) for name in names), "调用方未提供本机签名凭据")
    # 只给签名子进程两个口令和启动 JVM 必需的变量。
    values = tool_environment()
    values.update({key: os.environ[key] for key in names})
    return values


def sign(tools, aligned, signed, keystore, alias):
    execute([
        *tools.sign_command(), "sign", "--ks", regular(keystore), "--ks-key-alias", alias,
        "--ks-pass", "env:GG_APK_STORE_PASSWORD", "--key-pass", "env:GG_APK_KEY_PASSWORD",
        "--min-sdk-version", str(MIN_SDK), "--v1-signing-enabled", "false",
        "--v2-signing-enabled", "true", "--v3-signing-enabled", "false", "--v4-signing-enabled", "false",
        "--out", signed, aligned,
    ], sensitive=True, environment=secret_environment())


def slice_field(raw, index=0):
    check(index + 4 <= len(raw), "APK v2 字段缺失")
    width = struct.unpack_from("<I", raw, index)[0]
    index += 4
    check(width <= len(raw) - index, "APK v2 字段截断")
    return raw[index:index + width], index + width


def only_field(raw):
    value, end = slice_field(raw)
    check(end == len(raw), "APK v2 含额外字段")
    return value


def verify_v2_algorithm(apk):
    with apk.open("rb") as stream:
        # 建包阶段没有附加 ZIP 注释；从严格 EOCD 和 Central Directory 偏移读取签名块。
        stream.seek(-22, os.SEEK_END)
        record = stream.read(22)
        check(record[:4] == b"PK\x05\x06" and record[-2:] == b"\0\0", "APK ZIP 目录无效")
        central = struct.unpack_from("<I", record, 16)[0]
        check(central >= 32, "APK v2 块缺失")
        stream.seek(central - 24)
        footer = stream.read(24)
        length = struct.unpack_from("<Q", footer)[0]
        check(footer[8:] == SIGNING_MAGIC and 24 <= length <= central - 8, "APK v2 块无效")
        stream.seek(central - length - 8)
        block = stream.read(length + 8)
    check(len(block) == length + 8 and block[:8] == footer[:8], "APK 签名块长度不一致")
    offset, end = 8, len(block) - 24
    found = None
    while offset < end:
        check(offset + 8 <= end, "APK 签名条目截断")
        width = struct.unpack_from("<Q", block, offset)[0]
        offset += 8
        check(4 <= width <= end - offset, "APK 签名条目长度无效")
        marker = struct.unpack_from("<I", block, offset)[0]
        if marker == V2_ID:
            check(found is None, "APK 重复 v2 记录")
            found = block[offset + 4:offset + width]
        offset += width
    check(found is not None and offset == end, "APK 缺少 v2 签名")
    signer = only_field(only_field(found))
    signed_data, i = slice_field(signer)
    signature_entries, i = slice_field(signer, i)
    key, i = slice_field(signer, i)
    check(i == len(signer) and key, "APK v2 signer 结构无效")
    signature = only_field(signature_entries)
    sid = struct.unpack_from("<I", signature)[0] if len(signature) >= 4 else -1
    digest_entries, _ = slice_field(signed_data)
    apk_digest = only_field(digest_entries)
    did = struct.unpack_from("<I", apk_digest)[0] if len(apk_digest) >= 4 else -1
    check(sid == did == RSA_SHA256, "APK 不是单 signer 的 v2 RSA/SHA-256 开发组合")


def verify(tools, signed, dex, assets, args):
    check(signed.stat().st_size <= BUDGET, "最终 APK 超出开发预算")
    execute([tools.zipalign, "-c", "4", signed])
    verify_v2_algorithm(signed)
    info = execute([*tools.sign_command(), "verify", "--verbose", "--print-certs", signed], sensitive=True)
    check("Verified using v2 scheme (APK Signature Scheme v2): true" in info, "APK v2 实际验签失败")
    certs = re.findall(r"(?m)^Signer #\d+ certificate SHA-256 digest: ([0-9a-fA-F]{64})$", info)
    expected = args.certificate_sha256.removeprefix("sha256:")
    check(len(certs) == 1 and certs[0].lower() == expected, "APK 公钥证书与调用方声明不同")
    badging = execute([tools.aapt, "dump", "badging", signed])
    package = re.search(r"(?m)^package: name='([^']+)' versionCode='([^']+)' versionName='([^']*)'", badging)
    check(package is not None and package.groups() == (args.package, str(args.version_code), args.version_name), "APK 包或版本声明不一致")
    check(
        f"sdkVersion:'{MIN_SDK}'" in badging and f"targetSdkVersion:'{SDK_VERSION}'" in badging
        and f"launchable-activity: name='{ACTIVITY}'" in badging
        and "uses-permission:" not in badging,
        "与已知本机玩家声明不一致",
    )
    install_tree = execute([tools.aapt, "dump", "xmltree", signed, "AndroidManifest.xml"])
    false_flag = r"\(type 0x12\)0x0(?=\s|$)"
    for name in ("allowBackup", "usesCleartextTraffic"):
        check(re.search(rf"android:{name}\([^)]+\)={false_flag}", install_tree), "APK 安装标志不匹配")
    if args.build_type == "release":
        check(re.search(r"android:debuggable\([^)]+\)=" + false_flag, install_tree), "发布模板必须关闭调试")
    expected_members = {"AndroidManifest.xml", "resources.arsc", "classes.dex"}
    expected_members.update(
        f"assets/{p.relative_to(assets).as_posix()}" for p in assets.rglob("*") if p.is_file()
    )
    expected_members.update(("res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml"))
    with ZipFile(signed) as archive:
        received = archive.namelist()
        for density in ICON_DENSITIES:
            matches = [name for name in received
                       if re.fullmatch(rf"res/mipmap-{density}(?:-v[0-9]+)?/player_icon\.png", name)]
            check(len(matches) == 1, "APK 缺少唯一的默认密度图标")
            expected_members.add(matches[0])
        check(len(received) == len(set(received)) and set(received) == expected_members, "APK 文件集合不匹配")
        check(archive.read("classes.dex") == dex.read_bytes(), "APK DEX 读回不匹配")
        for member in sorted(name for name in expected_members if name.startswith("assets/")):
            check(archive.read(member) == (assets / member.removeprefix("assets/")).read_bytes(), "APK 资产读回不同")
    return f"sha256:{expected}"


def template_probe(args):
    check_identity(args.package, args.version_code, args.version_name, args.label)
    check(re.fullmatch(r"(sha256:)?[0-9a-f]{64}", args.certificate_sha256), "需要调用方锁定的证书摘要")
    sdk = AndroidTools(args.android_sdk, args.jdk)
    output = args.output.absolute()
    check(output.suffix.lower() == ".apk" and not os.path.lexists(output), "输出必须是不存在的 APK")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".player-probe-", dir=output.parent) as tmp:
        stage = Path(tmp)
        shell = copy_shell(args.shell, args.shell_receipt_sha256, stage)
        dex = stage / "classes.dex"
        assets = stage / "assets"
        probe_assets(assets, stage / "androidx-apache-license.txt")
        aligned = build_unsigned(sdk, stage, dex, assets, args)
        signed = stage / "verified.apk"
        sign(sdk, aligned, signed, args.keystore, args.key_alias)
        trusted_cert = verify(sdk, signed, dex, assets, args)
        report = {
            "schema": "gg-android-player-template-probe-receipt/1",
            "apk": descriptor(signed), "applicationId": args.package,
            "versionCode": args.version_code, "versionName": args.version_name,
            "compileSdk": SDK_VERSION, "targetSdk": SDK_VERSION, "minSdk": MIN_SDK,
            "buildType": args.build_type, "certificateSha256": trusted_cert,
            "signatureScheme": "v2", "v2SignatureAlgorithm": "0x0103",
            "toolFiles": sdk.describe(("aapt", "aapt2", "zipalign", "apksigner", "dexdump")),
            "shell": shell, "shellReceiptSha256": args.shell_receipt_sha256,
            "formatChecked": True, "deviceOpen": "not_run",
        }
        # 独占创建最终条目，签后的已验字节保持不变。
        os.link(signed, output)
        print(encode(report).decode())


def manifest_model():
    return {
        "activity": ACTIVITY,
        "minSdk": MIN_SDK,
        "targetSdk": SDK_VERSION,
        "application": {"allowBackup": False, "usesCleartextTraffic": False},
        "permissions": [],
        "launcherExported": True,
        "identityFields": ["applicationId", "versionCode", "versionName", "label", "debuggable"],
    }


def copy_shell(source, expected_receipt, stage):
    raw = regular(source / "shell-receipt.json").read_bytes()
    check(digest(raw) == expected_receipt, "壳回执与调用方绑定摘要不同")
    receipt = json.loads(raw)
    check(receipt["activity"] == ACTIVITY, "固定玩家类不匹配")
    model = regular(source / "manifest-model.json")
    check(descriptor(model) == receipt["manifestModel"] and model.read_bytes() == encode(manifest_model()), "壳 manifest 模型不匹配")
    for name, key in (("classes.dex", "artifact"), ("androidx-apache-license.txt", "license")):
        observed = regular(source / name)
        target = stage / name
        shutil.copyfile(observed, target)
        check(descriptor(target) == receipt[key], "组装前壳文件摘要不同")
    names = {"values/base.xml", "drawable/player_icon_mark.xml", "mipmap-anydpi-v26/player_icon.xml"}
    names.update(f"mipmap-{density}/player_icon.png" for density in ICON_DENSITIES)
    check(set(receipt["resources"]) == names, "壳资源模型文件集合不同")
    for name in sorted(names):
        observed = regular(source / "resource-model" / name)
        target = stage / "res" / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(observed, target)
        check(descriptor(target) == receipt["resources"][name], "壳资源摘要不同")
    return receipt


def prepare_shell(args):
    sdk = AndroidTools(args.android_sdk, args.jdk)
    output = args.output.absolute()
    check(not os.path.lexists(output), "壳输出目录已经存在")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".player-shell-", dir=output.parent) as tmp:
        stage = Path(tmp)
        dex, shell = build_shell(sdk, args.webkit_aar, args.core_aar, stage)
        resources = stage / "resource-model"
        icon_resources(resources, "GameGen Player")
        # 组装器自行生成资源表，编译后的 adaptive 图标须引用与它相同的固定资源 ID。
        package = "org.gamegen.player"
        manifest = stage / "AndroidManifest.xml"
        manifest_file(manifest, package, 1, "1.0", False)
        stable_ids = stage / "stable-ids.txt"
        stable_ids.write_text("".join(f"{package}:{name} = {value}\n" for name, value in ICON_RESOURCE_IDS.items()),
                              encoding="utf-8")
        linked = link_resources(sdk, stage, resources, manifest, stable_ids=stable_ids)
        report = execute([sdk.aapt2, "dump", "resources", linked])
        observed_ids = {name: value for value, name in re.findall(r"(?m)^\s*resource (0x[0-9a-f]{8}) (\S+)", report)}
        check(observed_ids == ICON_RESOURCE_IDS, "玩家壳资源 ID 与组装器资源表不匹配")
        apk_resources = stage / "apk-resources"
        names = {"res/drawable/player_icon_mark.xml", "res/mipmap-anydpi-v26/player_icon.xml"}
        names.update(f"res/mipmap-{density}-v4/player_icon.png" for density in ICON_DENSITIES)
        with ZipFile(linked) as archive:
            check({name for name in archive.namelist() if name.startswith("res/")} == names, "玩家壳编译资源集合不同")
            for name in sorted(names):
                target = apk_resources / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_bytes(archive.read(name))
        manifest_bytes = encode(manifest_model())
        shell["resources"] = {
            p.relative_to(resources).as_posix(): descriptor(p)
            for p in sorted(resources.rglob("*")) if p.is_file()
        }
        shell["license"] = descriptor(stage / "androidx-apache-license.txt")
        shell["manifestModel"] = {"bytes": len(manifest_bytes), "sha256": digest(manifest_bytes)}
        shell["compiledResources"] = {name: descriptor(apk_resources / name) for name in sorted(names)}
        shell["resourceCompiler"] = {"toolFiles": sdk.describe(("aapt2", "platform")), "resourceIds": ICON_RESOURCE_IDS}
        # 供受控组装器取固定 DEX、资源原件和构建身份。目录从不存在的路径排他创建。
        output.mkdir()
        shutil.copyfile(dex, output / "classes.dex")
        shutil.copyfile(stage / "androidx-apache-license.txt", output / "androidx-apache-license.txt")
        shutil.copytree(resources, output / "resource-model")
        shutil.copytree(apk_resources, output / "apk-resources")
        (output / "manifest-model.json").write_bytes(manifest_bytes)
        (output / "shell-receipt.json").write_bytes(encode(shell))
        print(encode(shell).decode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    probe = sub.add_parser(
        "template-probe", help="生成带签名的壳模板探针；输入为内置静态夹具"
    )
    shell = sub.add_parser("prepare-shell", help="生成已指纹化的固定 WebView DEX 和资源原件")
    for command in (probe, shell):
        for option in ("android-sdk", "jdk", "output"):
            command.add_argument(f"--{option}", type=Path, required=True)
    for option in ("webkit-aar", "core-aar"):
        shell.add_argument(f"--{option}", type=Path, required=True)
    probe.add_argument("--shell", type=Path, required=True)
    probe.add_argument("--shell-receipt-sha256", required=True)
    probe.add_argument("--keystore", type=Path, required=True)
    for option in ("package", "version-name", "label", "key-alias", "certificate-sha256"):
        probe.add_argument(f"--{option}", required=True)
    probe.add_argument("--version-code", type=int, required=True)
    probe.add_argument("--build-type", choices=("debug", "release"), required=True)
    args = parser.parse_args()
    try:
        if args.command == "prepare-shell":
            prepare_shell(args)
        else:
            template_probe(args)
    except (ValueError, OSError, KeyError, struct.error) as error:
        parser.exit(1, f"{error}\n")


if __name__ == "__main__":
    main()

