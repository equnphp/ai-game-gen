"""使用固定 Android 工具链将一份导出的 FPS 快照打入单独的离线开发 APK。"""

import argparse
from hashlib import sha256
import importlib.util
import json
import math
import os
from pathlib import Path
import re
import shutil
import subprocess
import struct
import sys
import tempfile
import xml.etree.ElementTree as ET
from zipfile import BadZipFile, ZipFile, ZipInfo
import zlib

ROOT = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT))
import world_rules
sys.path.insert(0, str(ROOT.parents[1]))
# 复用编辑器的 ARM64 与 16 KiB 页校验，禁止把整份编辑器暂存区加入游戏。
from package_inputs import APK_ABI_PATH, LIBCXX_NAME, RUST_NAME, check_aarch64, check_libcxx_digest, digest

ID = "com.aimeta.gamegen.fps"
ACTIVITY = "com.aimeta.gamegen.GameGenActivity"
LEVEL = "fps-level.json"
LIMIT = 1048576
WORLD_FORMATS = frozenset(("gg-world-player/1", "gg-world-player/2"))


def require(condition, why):
    if not condition:
        raise ValueError(why)


def unique(pairs):
    data = dict(pairs)
    require(len(data) == len(pairs), "关卡有重复字段")
    return data


def file_digest(path):
    with path.open("rb") as inp:
        return digest(inp)


def vector(value, n=3, positive=False):
    require(isinstance(value, list) and len(value) == n and all(
        type(x) in (float, int) and math.isfinite(x) and abs(x) <= 1000000 and (not positive or x > 0)
        for x in value), "坐标、朝向或缩放无效")


def uuid(value):
    require(isinstance(value, str) and re.fullmatch(
        r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}", value), "对象 ID 无效")
    return value


def title(value):
    require(isinstance(value, str) and len(value) <= 120 and value.strip()
            and all(c.isprintable() for c in value), "场景名称无效")
    return value


def validate_scene(body, rules):
    # 仅开放已有的盒体角色玩法，避免将工程配置、资源路径或对话记录混入快照。
    require(set(body) == {"name", "format", "tickRate", "gravity", "moveSpeed", "objects", "resources"}
            and body["format"] == "gg-scene3d/1" and body["tickRate"] == 60
            and body["resources"] == [] and type(body["moveSpeed"]) in (float, int)
            and 0 < body["moveSpeed"] <= 10, "不支持此场景")
    vector(body["gravity"])
    require(set(rules) == {"playerObjectId", "targetObjectIds", "sceneDocumentId", "goal", "yawCdeg"}
            and rules["goal"] == "hit_all_targets" and type(rules["yawCdeg"]) is int
            and -36000 <= rules["yawCdeg"] <= 36000, "不支持此规则")
    uuid(rules["sceneDocumentId"])
    objects = body["objects"]
    require(isinstance(objects, list) and 3 <= len(objects) <= 64, "场景对象数量超限")
    seen = set()
    players = set()
    for obj in objects:
        ident = uuid(obj["id"])
        require(ident not in seen, "重复对象 ID")
        seen.add(ident)
        title(obj["name"])
        character = obj["kind"] == "character"
        require(set(obj) == {"id", "kind", "name", "transform", "character" if character else "collider"},
                "不支持对象结构")
        trs = obj["transform"]
        require(set(trs) == {"translation", "scale", "rotation"}, "变换字段不一致")
        vector(trs["translation"])
        vector(trs["rotation"], 4)
        vector(trs["scale"], positive=True)
        if character:
            players.add(ident)
            actor = obj["character"]
            require(set(actor) == {"radius", "height"} and type(actor["radius"]) in (float, int)
                    and type(actor["height"]) in (float, int) and 0 < actor["radius"] <= 1
                    and 2 * actor["radius"] <= actor["height"] <= 3, "角色胶囊无效")
        else:
            collider = obj["collider"]
            require(obj["kind"] == "static" and set(collider) == {"shape", "size"}
                    and collider["shape"] == "box", "只支持静态盒体")
            vector(collider["size"], positive=True)
    require(players == {uuid(rules["playerObjectId"])}, "玩家绑定错误")
    targets = rules["targetObjectIds"]
    require(isinstance(targets, list) and 2 <= len(targets) <= 12
            and len({uuid(x) for x in targets}) == len(targets)
            and set(targets) <= (seen - players), "目标绑定错误")
    return title(body["name"])


def validate_world(level, raw):
    # 组装与回读共用规范字节及双摘要核对。
    spec = importlib.util.spec_from_file_location("fps_verify_export", ROOT / "verify_export.py")
    require(spec is not None and spec.loader is not None, "FPS 核对工具不可用")
    verifier = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(verifier)
    verifier.validate_world(level, raw)
    return level, level["world"]["name"]

def decode(raw):
    require(0 < len(raw) <= LIMIT, "关卡超出 1 MiB")
    level = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    if isinstance(level, dict) and level.get("format") in WORLD_FORMATS:
        return validate_world(level, raw)
    require(isinstance(level, dict)
            and set(level) == {"format", "snapshot", "scene", "rules", "locale", "mode"}
            and level["format"] == "gg-fps-player/1" and level["mode"] in ("combat", "range")
            and type(level["locale"]) is int and 0 <= level["locale"] <= 6
            and re.fullmatch(r"sha256:[0-9a-f]{64}", level["snapshot"]), "关卡封套错误")
    scene = level["scene"]
    require(set(scene) == {"documentId", "body", "kind", "schemaVersion", "versionId", "contentHash", "revision"}
            and scene["kind"] == "scene3d" and scene["schemaVersion"] == 1
            and re.fullmatch(r"sha256:[0-9a-f]{64}", scene["contentHash"])
            and re.fullmatch(r"[0-9]+", scene["revision"])
            and re.fullmatch(r"[a-z0-9:-]{1,96}", scene["versionId"])
            and scene["documentId"] == level["rules"]["sceneDocumentId"], "未绑定相同场景文档")
    return level, validate_scene(scene["body"], level["rules"])


def stage(args, root):
    if args.template or getattr(args, "world_template", False):
        level, name = None, "GameGen World" if getattr(args, "world_template", False) else "GameGen FPS"
    else:
        if getattr(args, "from_apk", None) is not None:
            # 原包仅作为关卡来源，校验和原字节读取发生在同一 ZIP 会话。
            spec = importlib.util.spec_from_file_location("fps_verify_export", ROOT / "verify_export.py")
            require(spec is not None and spec.loader is not None, "FPS 核对工具不可用")
            verifier = importlib.util.module_from_spec(spec)
            spec.loader.exec_module(verifier)
            raw = verifier.read_level_from_apk(args.from_apk)
        else:
            with args.level.open("rb") as source:
                raw = source.read(LIMIT + 1)
        level, name = decode(raw)
    assets = root / "assets"
    values = root / "res/values"
    native = root / "jniLibs/arm64-v8a"
    for folder in (assets, values, native):
        folder.mkdir(parents=True)
    if not (args.template or getattr(args, "world_template", False)):
        target = assets / ("gamegen/world/world.json" if level["format"] in WORLD_FORMATS else LEVEL)
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(raw)
    # 名称是数据，不能在 Gradle 或 XML 中解释为指令、格式占位符和资源标识。
    strings = ET.Element("resources")
    label = ET.SubElement(strings, "string", name="game_title", formatted="false", translatable="false")
    label.text = '"' + name.replace("\\", "\\\\").replace('"', '\\"') + '"'
    ET.ElementTree(strings).write(values / "title.xml", encoding="utf-8", xml_declaration=True)
    llvm = args.ndk / "toolchains/llvm/prebuilt/windows-x86_64"
    require("27.3.13750724" in (args.ndk / "source.properties").read_text(), "要求 NDK r27d")
    notices = assets / "licenses"
    notices.mkdir()
    for src, dest in [(ROOT.parent / "Jolt.LICENSE", "Jolt.txt"),
                      (ROOT.parents[3] / "native/third_party/json/LICENSE.MIT", "json.txt"),
                      (llvm / "NOTICE", "LLVM.txt")]:
        shutil.copyfile(src, notices / dest)
    if args.template or getattr(args, "world_template", False):
        return None, {"assets/licenses/" + src.name: file_digest(src) for src in notices.iterdir()}
    for src, dest in [(args.rust, RUST_NAME),
                      (llvm / "sysroot/usr/lib/aarch64-linux-android" / LIBCXX_NAME, LIBCXX_NAME)]:
        shutil.copyfile(src, native / dest)
        check_aarch64(native / dest)
    check_libcxx_digest(file_digest(native / LIBCXX_NAME))
    # 拒绝上一代只能打开编辑器的入口，最终是否可玩还要安装验证。
    require((b"gamegen/world/world.json" if level["format"] in WORLD_FORMATS else b"fps-level.json") in (native / RUST_NAME).read_bytes(), "Rust 入口缺少独立关卡读取路径")
    if level["format"] in WORLD_FORMATS:
        world_rules.check_native(world_rules.ROOT, (native / RUST_NAME).read_bytes())
    elf = llvm / "bin/llvm-readelf.exe"
    dyn = run(elf, "-d", native / RUST_NAME)
    deps = set(re.findall(r"Shared library: \[([^\]]+)\]", dyn))
    # AAudio 自 API 26 起由系统提供；NDK 中只核对对应平台链接桩，不打入 APK。
    if "libaaudio.so" in deps:
        require((llvm / "sysroot/usr/lib/aarch64-linux-android/26/libaaudio.so").is_file(), "NDK 缺少 API 26 AAudio")
    require(deps and deps <= {"libdl.so", LIBCXX_NAME, "liblog.so", "libandroid.so", "libm.so",
                              "libc.so", "libvulkan.so", "libEGL.so", "libGLESv3.so", "libaaudio.so"}, "游戏库依赖未随包提供")
    symbols = run(elf, "--wide", "--dyn-syms", native / RUST_NAME)
    for symbol in ("android_main", "(JNI_OnLoad|Java_com_google_androidgamesdk_GameActivity_initializeNativeCode)"):
        require(re.search(r" FUNC\s+GLOBAL\s+DEFAULT\s+\d+\s+" + symbol + r"$", symbols, re.M),
                "游戏库缺少 GameActivity 入口")
    entries = {"assets/" + src.relative_to(assets).as_posix(): file_digest(src)
               for src in assets.rglob("*") if src.is_file()}
    entries.update({APK_ABI_PATH + "/" + src.name: file_digest(src) for src in native.iterdir()})
    return level, entries


def run(*args, env=None):
    command = [str(arg) for arg in args]
    result = subprocess.run(command, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", check=False)
    if result.returncode:
        raise ValueError(Path(command[0]).name + " 执行失败\n" + result.stdout[-2400:])
    return result.stdout


def make_template(built, target, expected):
    """通过显式选择重建无签名、无 ZIP 注释、无 AGP 私有路径的设备模板。"""
    with ZipFile(built) as source, ZipFile(target, "x", allowZip64=False) as dest:
        members = source.namelist()
        require(len(set(members)) == len(members), "模板存在重复成员")
        for name in sorted(members):
            if name.startswith(("assets/", "lib/")):
                require(name in expected and name.startswith("assets/licenses/"), "模板含运行数据")
            elif name not in {"AndroidManifest.xml", "resources.arsc"} and not (
                re.fullmatch(r"classes(?:[2-9]|[1-9][0-9]+)?\.dex", name) or name.startswith("res/")
            ):
                continue
            require(re.fullmatch(r"[A-Za-z0-9_$+.-]+(?:/[A-Za-z0-9_$+.-]+)*", name)
                    and all(part not in {".", ".."} for part in name.split("/")), "模板路径异常")
            # ZIP 内容统一 STORED。每个成员按四字节对齐，供系统 mmap 资源；重写时保留相同约束。
            member = ZipInfo(name)
            member.create_system = 0
            padding = -(dest.fp.tell() + 30 + len(name)) % 4
            if padding:
                member.extra = b"\x35\xd9" + bytes((padding, 0)) + bytes(padding)
            dest.writestr(member, source.read(name))


def template_receipt(apk, expected, files, world=False):
    # 签名端只补下列三个文件，库必须来自当前受信编辑器 nativeLibraryDir。
    return {"format": "gg-world-player-template/1" if world else "gg-fps-player-template/1", "applicationId": "com.aimeta.gamegen.world" if world else ID, "activity": ACTIVITY,
            "apk": file_digest(apk), "signed": False, "memberCount": len(files),
            "templateDex": [x for x in files if x.endswith(".dex")],
            "members": expected, "add": ["assets/gamegen/world/world.json" if world else "assets/" + LEVEL, APK_ABI_PATH + "/" + RUST_NAME,
                                         APK_ABI_PATH + "/" + LIBCXX_NAME],
            "deviceTested": False, "releasePermitted": False}


def verify(apk, sdk, env, level, expected, world=False):
    # 所有验证操作均以签名后的真实 APK 为输入，不使用未打包的中间清单。
    tool = sdk / "build-tools/36.0.0"
    if level is not None:
        signature = run(tool / "apksigner.bat", "verify", "--min-sdk-version", "26", "--verbose",
                        "--print-certs", apk, env=env)
        cert = re.search(r"Signer #1 certificate SHA-256 digest: ([0-9a-f]{64})", signature)
        require(cert and "Number of signers: 1\n" in signature
                and "Verified using v2 scheme (APK Signature Scheme v2): true" in signature, "签名不符")
    run(tool / "zipalign.exe", "-c", "-P", "16", "4", apk)
    info = run(tool / "aapt.exe", "dump", "badging", apk)
    manifest = run(tool / "aapt.exe", "dump", "xmltree", apk, "AndroidManifest.xml")
    expected_id = "com.aimeta.gamegen.world" if world else ID
    for marker in (f"package: name='{expected_id}'", f"launchable-activity: name='{ACTIVITY}'", "sdkVersion:'26'",
                   "targetSdkVersion:'35'"):
        require(marker in info, "安装身份不符")
    if level is not None:
        require("native-code: 'arm64-v8a'" in info, "APK 缺少游戏库")
    require(not re.search(r"E: (?:uses-permission|permission|provider|service|receiver|activity-alias)", manifest)
            and manifest.count("E: activity ") == 1
            and re.search(r'android:screenOrientation[^\n]*\(type 0x10\)0x6\b', manifest)
            and re.search(r'android\.app\.lib_name[^\n]*\n[^\n]*"gamegen_editor_native"', manifest),
            "游戏权限、方向或入口不符")
    with ZipFile(apk) as archive:
        names = archive.namelist()
        require(len(names) == len(set(names)) and "classes.dex" in names, "APK 条目不符")
        require(set(name for name in names if name.startswith(("assets/", "lib/"))) == set(expected),
                "APK 内包含未登记的资源或依赖")
        for name, fact in expected.items():
            with archive.open(name) as stream:
                require(digest(stream) == fact, "APK 成员摘要不符")
    if level is None:
        return template_receipt(apk, expected, names, world)
    if world:
        return {"format": "gg-world-player-apk-dev/1", "applicationId": expected_id, "activity": ACTIVITY,
                "apk": file_digest(apk), "snapshot": level["snapshot"], "contentHash": level["contentHash"],
                "mode": level["mode"], "certificateSha256": "sha256:" + cert.group(1), "members": expected,
                "deviceTested": False, "releasePermitted": False}
    return {"format": "gg-fps-player-apk-dev/1", "applicationId": ID, "activity": ACTIVITY,
            "apk": file_digest(apk), "snapshot": level["snapshot"], "revision": level["scene"]["revision"],
            "sceneContentHash": level["scene"]["contentHash"], "mode": level["mode"],
            "certificateSha256": "sha256:" + cert.group(1), "members": expected,
            "deviceTested": False, "releasePermitted": False}


def build(args):
    # 工具选择来自同机编辑器构建回执，不能由关卡 JSON 指定路径或命令。
    toolchain = json.loads(args.toolchain.read_text(encoding="utf-8-sig"), object_pairs_hook=unique)
    gradle = Path(toolchain["gradleExecutable"]).resolve(strict=True)
    java = Path(toolchain["javaExecutable"]).resolve(strict=True)
    for cmd, field in [(gradle, "gradleLauncherSha256"), (java, "javaLauncherSha256")]:
        require(sha256(cmd.read_bytes()).hexdigest() == toolchain[field], "工具入口摘要有变化")
    require(toolchain["gradleVersion"] == "8.14.3" and toolchain["ndkVersion"] == "27.3.13750724",
            "要求 Gradle 8.14.3 / NDK r27d")
    output = args.output.absolute()
    receipt = output.with_suffix(".receipt.json")
    require(output.suffix == ".apk" and not output.exists() and not receipt.exists(), "请指定新的 .apk 文件")
    output.parent.mkdir(parents=True, exist_ok=True)
    # 产物通过校验才离开临时目录，失败也删除此任务产生的原生库副本、缓存和临时壳。
    with tempfile.TemporaryDirectory(prefix="gg-fps-", dir=output.parent) as work:
        root = Path(work)
        inputs = root / "inputs"
        level, expected = stage(args, inputs)
        world = args.world_template or (level is not None and level["format"] in WORLD_FORMATS)
        env = os.environ.copy()
        env.update(JAVA_HOME=str(java.parent.parent), ANDROID_HOME=str(args.sdk),
                   ANDROID_SDK_ROOT=str(args.sdk), ORG_GRADLE_PROJECT_fpsStage=str(inputs),
                   ORG_GRADLE_PROJECT_fpsBuild=str(root / "build"),
                   ORG_GRADLE_PROJECT_fpsTemplate=str(args.template or args.world_template).lower(),
                   ORG_GRADLE_PROJECT_worldTemplate=str(world).lower())
        run(gradle, "-p", ROOT, "--offline", "--project-cache-dir", root / "cache",
            "--console", "plain", "--no-daemon", "assembleDebug", env=env)
        apk, = (root / "build/outputs/apk/debug").glob("*.apk")
        if args.template or getattr(args, "world_template", False):
            template = root / ("world-template.apk" if args.world_template else "fps-template.apk")
            make_template(apk, template, expected)
            apk = template
        data = verify(apk, args.sdk, env, level, expected, world)
        if args.world_template and args.rust:
            # 空模板可单独生成，缺少下述配对回执的模板不能进入编辑器。
            # 壳本身不含原生库。把本次构建选定的库、规则和最终无签名模板绑定在外部回执。
            data["worldBinding"] = world_rules.receipt(
                world_rules.ROOT, args.rust.read_bytes(), apk.read_bytes())
        proof = root / "receipt.json"
        proof.write_text(json.dumps(data, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        apk.rename(output)
        proof.rename(receipt)
    print(json.dumps(data["apk"]))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--template", action="store_true", help="生成无签名、无关卡、无原生库的手机导出模板")
    source.add_argument("--world-template", action="store_true", help="生成独立世界模板")
    source.add_argument("--level", type=Path)
    source.add_argument("--from-apk", type=Path, help="从已核 FPS APK 恢复关卡原字节")
    parser.add_argument("--rust", type=Path)
    for name in ("toolchain", "output", "sdk", "ndk"):
        parser.add_argument("--" + name, type=Path, required=True)
    args = parser.parse_args()
    if (args.template and args.rust) or (not (args.template or args.world_template) and not args.rust):
        parser.error("--template 不接受 --rust；--level 或 --from-apk 必须提供 --rust")
    args.sdk = args.sdk.resolve(strict=True)
    args.ndk = args.ndk.resolve(strict=True)
    try:
        build(args)
    except (ValueError, KeyError, OSError, TypeError, OverflowError, RecursionError,
            BadZipFile, EOFError, struct.error, zlib.error) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main()
