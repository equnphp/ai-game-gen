"""只读核对 FPS 离线 APK 的成员和固定关卡，不执行签名或设备验证。"""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import re
import stat
import struct
import sys
import zipfile


LEVEL = "assets/fps-level.json"
LEVEL_LIMIT = 1024 * 1024
APK_LIMIT = 256 * 1024 * 1024
ENTRY_LIMIT = 8192
LIB_DIR = "lib/arm64-v8a/"
LIBS = {LIB_DIR + "libgamegen_editor_native.so", LIB_DIR + "libc++_shared.so"}
ASSETS = {LEVEL, "assets/licenses/Jolt.txt", "assets/licenses/LLVM.txt", "assets/licenses/json.txt"}
SYSTEM_LIBS = {"libdl.so", "libc++_shared.so", "liblog.so", "libandroid.so", "libm.so",
               "libc.so", "libvulkan.so", "libEGL.so", "libGLESv3.so"}
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\Z")
HASH = re.compile(r"sha256:[0-9a-f]{64}\Z")
PATH = re.compile(r"[A-Za-z0-9_$+.-]+(?:/[A-Za-z0-9_$+.-]+)*\Z")
DEX = re.compile(r"classes(?:[2-9]|[1-9][0-9]+)?\.dex\Z")


# 固定本项目 Gradle/AndroidX/Kotlin 构建产生的元数据：仅接受已核实的路径和原字节。
GRADLE_METADATA = {
    'DebugProbesKt.bin': (1738, '158a19eb94aa2f3e2f459db69ee10276c73b945dd6c5f8fc223cf2d85e2b5e33'),
    'META-INF/androidx.activity_activity.version': (6, 'bb7320d831e7a151aa901c35e7326c752fa2ef5024f30768c42319b8bed171ed'),
    'META-INF/androidx.annotation_annotation-experimental.version': (6, '78b591400c56b7b67b8cb3b2b8a8e65e9093897f02ce0878e6b5405c68620fa7'),
    'META-INF/androidx.appcompat_appcompat-resources.version': (6, 'bb7320d831e7a151aa901c35e7326c752fa2ef5024f30768c42319b8bed171ed'),
    'META-INF/androidx.appcompat_appcompat.version': (6, 'bb7320d831e7a151aa901c35e7326c752fa2ef5024f30768c42319b8bed171ed'),
    'META-INF/androidx.arch.core_core-runtime.version': (67, '1b7c606370188534dac5561fba2b2988093829697fce9e6e8832e9291d24ed00'),
    'META-INF/androidx.core_core-ktx.version': (7, 'b4a9545a385e9701482be56a0efee678d467d9c586ec476f2c5986cfaa24e96c'),
    'META-INF/androidx.core_core.version': (7, 'b4a9545a385e9701482be56a0efee678d467d9c586ec476f2c5986cfaa24e96c'),
    'META-INF/androidx.cursoradapter_cursoradapter.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.customview_customview.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.drawerlayout_drawerlayout.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.emoji2_emoji2-views-helper.version': (6, '64d23f858ef51b0f996e4966d4e27c0371b437e2d2787890b1f7ad22d4ec5663'),
    'META-INF/androidx.emoji2_emoji2.version': (6, '64d23f858ef51b0f996e4966d4e27c0371b437e2d2787890b1f7ad22d4ec5663'),
    'META-INF/androidx.fragment_fragment.version': (6, '879a67a197446479e783c8e22a58681fed324f09eac1ce808f6a5a4c5e1894ad'),
    'META-INF/androidx.interpolator_interpolator.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.lifecycle_lifecycle-livedata-core.version': (78, '474006d0cc8100f8dfc68d9269f233a347c29eb4a36d859c20a4953aa41d4dfc'),
    'META-INF/androidx.lifecycle_lifecycle-livedata.version': (73, '8fb16c24c98902ba99917588dbfd038df0d9bf8693c9256e2ba9952c78b44b33'),
    'META-INF/androidx.lifecycle_lifecycle-process.version': (72, 'ade1aef8b090839ec122c696be949dd1633ccbac22bcb1a0f895bacde74f66fd'),
    'META-INF/androidx.lifecycle_lifecycle-runtime.version': (72, '4257cccbba3f7aea521a40937d1bfdd5949f5f3e1ed689c402a4f2977109030b'),
    'META-INF/androidx.lifecycle_lifecycle-viewmodel-savedstate.version': (85, '421fc63528b574159fbab9883b3767b85c6f073415e4f58a166acd93706db90c'),
    'META-INF/androidx.lifecycle_lifecycle-viewmodel.version': (74, '405e9f0f83651ca097dac96b53a9d149a9b6f1c890d232e1f3e86bc03fcc62b1'),
    'META-INF/androidx.loader_loader.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.profileinstaller_profileinstaller.version': (6, '10e2e117b01523891ca271a615ae36e9d5e52348fd7d642f66727602c1b8dcbe'),
    'META-INF/androidx.savedstate_savedstate.version': (6, '6cf4e084b47f33c9b02ef79279d157833868f8f70514169a768be353ee328fea'),
    'META-INF/androidx.startup_startup-runtime.version': (6, 'cc52f678848b814373757b460383bf61960e4943c203735adde0a350b3e50989'),
    'META-INF/androidx.tracing_tracing.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/androidx.vectordrawable_vectordrawable-animated.version': (6, '1575e1af4a95f12f70b4ee6a6adce8160953d93ea17dc2611b90883ccc3ad3b8'),
    'META-INF/androidx.vectordrawable_vectordrawable.version': (6, '1575e1af4a95f12f70b4ee6a6adce8160953d93ea17dc2611b90883ccc3ad3b8'),
    'META-INF/androidx.versionedparcelable_versionedparcelable.version': (6, 'cc52f678848b814373757b460383bf61960e4943c203735adde0a350b3e50989'),
    'META-INF/androidx.viewpager_viewpager.version': (6, '59854984853104df5c353e2f681a15fc7924742f9a2e468c29af248dce45ce03'),
    'META-INF/com/android/build/gradle/app-metadata.properties': (57, 'f4db02dffd58ed7e8cc3f5d450f625d3553b00469e30b757bf9ec329552ad33e'),
    'META-INF/kotlinx_coroutines_android.version': (5, '4f232ffa4f33d6227b6f492a7857a3fb3ea8ea0f8ab1d89fe667211326262a4a'),
    'META-INF/kotlinx_coroutines_core.version': (5, '4f232ffa4f33d6227b6f492a7857a3fb3ea8ea0f8ab1d89fe667211326262a4a'),
    'META-INF/services/kotlinx.coroutines.CoroutineExceptionHandler': (54, '3129b8edf6db07de6f8ff47695e2177c8bba4eed2962d3085c719e5acbb58a33'),
    'META-INF/services/kotlinx.coroutines.internal.MainDispatcherFactory': (52, 'a1ea77ea8f93f419256b6e66f29713f950d8d6e90442b608d880a48003b5eb72'),
    'kotlin/annotation/annotation.kotlin_builtins': (926, 'f7c93e7067ca12ba9b3d94c6e540e4c23cb6fdd8c9aff704b553caba650fc357'),
    'kotlin/collections/collections.kotlin_builtins': (3685, '539b85c2403f6ef0638161ad99df7b11256412e9411335ed2ea3931a3efd7c76'),
    'kotlin/coroutines/coroutines.kotlin_builtins': (200, '59a6d632b8a9f5dba26f2a689c3865e195351df7c3c08aa1669fe0df9f9eb883'),
    'kotlin/internal/internal.kotlin_builtins': (646, 'c76b70a3db1eccbe42ea91a53667d7661edfc615409d3d6e574b5843b1e2a05e'),
    'kotlin/kotlin.kotlin_builtins': (17783, '0633ac9c37e96556927bd7224a5d31c098e13b1416e48290d50bd502aed62d3b'),
    'kotlin/ranges/ranges.kotlin_builtins': (3305, 'b59c1b5a9a491df799eee202ad919376009bd4f822d7e9fcf79c20b350503852'),
    'kotlin/reflect/reflect.kotlin_builtins': (2395, 'f0021ca61426250d6b17e76dd5f732c5908cf67dcaf33b0429a3ead7b1894386'),
}


def require(ok, code):
    if not ok:
        raise ValueError(code)


def closed(value, keys):
    require(isinstance(value, dict) and set(value) == set(keys), "FPS_LEVEL_FIELDS")


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "FPS_DUPLICATE_JSON_KEY")
        result[key] = value
    return result


def uuid(value):
    require(isinstance(value, str) and UUID.fullmatch(value), "FPS_OBJECT_ID")
    return value


def vector(value, length, positive=False):
    require(isinstance(value, list) and len(value) == length and all(
        type(x) in (int, float) and math.isfinite(x) and abs(x) <= 1000000
        and (not positive or x > 0) for x in value), "FPS_VECTOR")


def name(value):
    require(isinstance(value, str) and len(value) <= 120 and value.strip()
            and all(c.isprintable() for c in value), "FPS_NAME")


def decode_level(raw):
    require(0 < len(raw) <= LEVEL_LIMIT, "FPS_LEVEL_SIZE")
    level = json.loads(raw.decode("utf-8"), object_pairs_hook=unique,
                       parse_constant=lambda _: (_ for _ in ()).throw(ValueError("FPS_NUMBER")))
    closed(level, ("format", "snapshot", "scene", "rules", "locale", "mode"))
    require(level["format"] == "gg-fps-player/1" and level["mode"] in ("combat", "range")
            and type(level["locale"]) is int and 0 <= level["locale"] <= 6
            and isinstance(level["snapshot"], str) and HASH.fullmatch(level["snapshot"]), "FPS_ENVELOPE")
    scene, rules = level["scene"], level["rules"]
    closed(scene, ("documentId", "body", "kind", "schemaVersion", "versionId", "contentHash", "revision"))
    closed(rules, ("playerObjectId", "targetObjectIds", "sceneDocumentId", "goal", "yawCdeg"))
    require(scene["kind"] == "scene3d" and type(scene["schemaVersion"]) is int
            and scene["schemaVersion"] == 1 and uuid(scene["documentId"]) == uuid(rules["sceneDocumentId"])
            and isinstance(scene["versionId"], str) and re.fullmatch(r"[a-z0-9:-]{1,96}", scene["versionId"])
            and isinstance(scene["revision"], str) and re.fullmatch(r"[0-9]+", scene["revision"])
            and isinstance(scene["contentHash"], str) and HASH.fullmatch(scene["contentHash"]), "FPS_SCENE")
    require(rules["goal"] == "hit_all_targets" and type(rules["yawCdeg"]) is int
            and -36000 <= rules["yawCdeg"] <= 36000, "FPS_RULES")
    body = scene["body"]
    closed(body, ("name", "format", "tickRate", "gravity", "moveSpeed", "objects", "resources"))
    name(body["name"])
    require(body["format"] == "gg-scene3d/1" and type(body["tickRate"]) is int and body["tickRate"] == 60
            and body["resources"] == [] and type(body["moveSpeed"]) in (int, float)
            and math.isfinite(body["moveSpeed"]) and 0 < body["moveSpeed"] <= 10, "FPS_SCENE_BODY")
    vector(body["gravity"], 3)
    objects = body["objects"]
    require(isinstance(objects, list) and 3 <= len(objects) <= 64, "FPS_OBJECT_COUNT")
    seen, players = set(), set()
    for obj in objects:
        require(isinstance(obj, dict), "FPS_OBJECT")
        character = obj.get("kind") == "character"
        closed(obj, ("id", "kind", "name", "transform", "character" if character else "collider"))
        ident = uuid(obj["id"])
        require(ident not in seen, "FPS_DUPLICATE_OBJECT")
        seen.add(ident)
        name(obj["name"])
        transform = obj["transform"]
        closed(transform, ("translation", "rotation", "scale"))
        vector(transform["translation"], 3)
        vector(transform["rotation"], 4)
        vector(transform["scale"], 3, True)
        if character:
            players.add(ident)
            actor = obj["character"]
            closed(actor, ("radius", "height"))
            radius, height = actor["radius"], actor["height"]
            require(type(radius) in (int, float) and type(height) in (int, float)
                    and math.isfinite(radius) and math.isfinite(height)
                    and 0 < radius <= 1 and 2 * radius <= height <= 3, "FPS_CHARACTER")
        else:
            collider = obj["collider"]
            closed(collider, ("shape", "size"))
            require(obj["kind"] == "static" and collider["shape"] == "box", "FPS_COLLIDER")
            vector(collider["size"], 3, True)
    require(players == {uuid(rules["playerObjectId"])}, "FPS_PLAYER_BINDING")
    targets = rules["targetObjectIds"]
    require(isinstance(targets, list) and 2 <= len(targets) <= 12, "FPS_TARGETS")
    targets = [uuid(target) for target in targets]
    require(len(set(targets)) == len(targets) and set(targets) <= seen - players, "FPS_TARGET_BINDING")
    return level


def native_dependencies(data):
    # 仅解析 ELF64 的程序表和动态字符串表，动态依赖必须与播放器现有允许集一致。
    require(len(data) >= 64 and data[:6] == b"\x7fELF\x02\x01", "FPS_ELF_FORMAT")
    header = struct.unpack_from("<16sHHIQQQIHHHHHH", data)
    require(header[2] == 183 and header[9] == 56 and 0 < header[10] <= 1024, "FPS_ELF_ARCH")
    offset, count = header[5], header[10]
    require(offset + count * 56 <= len(data), "FPS_ELF_HEADERS")
    segments = [struct.unpack_from("<IIQQQQQQ", data, offset + i * 56) for i in range(count)]
    dynamic = [seg for seg in segments if seg[0] == 2]
    require(len(dynamic) == 1 and dynamic[0][2] + dynamic[0][5] <= len(data)
            and dynamic[0][5] % 16 == 0, "FPS_ELF_DYNAMIC")
    entries = []
    for pos in range(dynamic[0][2], dynamic[0][2] + dynamic[0][5], 16):
        tag, value = struct.unpack_from("<qQ", data, pos)
        if tag == 0:
            break
        entries.append((tag, value))
    else:
        raise ValueError("FPS_ELF_DYNAMIC")
    strings = [v for t, v in entries if t == 5]
    sizes = [v for t, v in entries if t == 10]
    require(len(strings) == len(sizes) == 1 and 0 < sizes[0] <= len(data), "FPS_ELF_STRTAB")
    matches = [seg for seg in segments if seg[0] == 1 and seg[3] <= strings[0]
               and strings[0] + sizes[0] <= seg[3] + seg[5]]
    require(len(matches) == 1, "FPS_ELF_STRTAB")
    start = matches[0][2] + strings[0] - matches[0][3]
    require(start + sizes[0] <= len(data), "FPS_ELF_STRTAB")
    table = data[start:start + sizes[0]]
    deps = []
    for tag, index in entries:
        if tag == 1:
            require(index < len(table), "FPS_ELF_NEEDED")
            end = table.find(b"\0", index)
            require(end > index, "FPS_ELF_NEEDED")
            deps.append(table[index:end].decode("ascii"))
    require(deps and set(deps) <= SYSTEM_LIBS, "FPS_UNEXPECTED_NATIVE_DEPENDENCY")
    return deps


def permitted(name):
    return (name in ASSETS or name in LIBS or name in GRADLE_METADATA or name in {"AndroidManifest.xml", "resources.arsc"}
            or bool(DEX.fullmatch(name)) or bool(re.fullmatch(
                r"res/[A-Za-z0-9_$+.-]+/[A-Za-z0-9_$+.-]+\.(?:xml|png|webp|jpg|jpeg|gif|ttf|otf)", name))
            or bool(re.fullmatch(r"META-INF/(?:MANIFEST\.MF|[A-Za-z0-9_-]+\.(?:SF|RSA|DSA|EC))", name)))


def _inspect_with_level_bytes(path):
    # 签名块可位于 ZIP 成员之外；本工具只校验成员与数据，不声称验签。
    require(path.is_file() and 0 < path.stat().st_size <= APK_LIMIT, "FPS_APK_SIZE")
    apk_hash = hashlib.sha256()
    with path.open("rb") as source:
        initial = os.fstat(source.fileno())
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            apk_hash.update(chunk)
        source.seek(0)
        with zipfile.ZipFile(source) as archive:
            infos = archive.infolist()
            require(0 < len(infos) <= ENTRY_LIMIT, "FPS_ENTRY_COUNT")
            names, folded, nodes = set(), {}, {}
            files, total = set(), 0
            level_raw = None
            for entry in infos:
                raw_name = entry.filename
                name = raw_name[:-1] if entry.is_dir() else raw_name
                require(entry.orig_filename == raw_name and PATH.fullmatch(name) and all(p not in (".", "..") for p in name.split("/"))
                        and "opencode" not in name.casefold(), "FPS_ENTRY_PATH")
                require(raw_name not in names, "FPS_DUPLICATE_ENTRY")
                names.add(raw_name)
                previous = folded.setdefault(name.casefold(), name)
                require(previous == name, "FPS_AMBIGUOUS_ENTRY")
                parts = name.split("/")
                for i in range(1, len(parts) + 1):
                    prefix = "/".join(parts[:i])
                    kind = "dir" if i < len(parts) or entry.is_dir() else "file"
                    require(nodes.setdefault(prefix.casefold(), (prefix, kind)) == (prefix, kind), "FPS_PATH_COLLISION")
                mode = entry.external_attr >> 16
                file_type = stat.S_IFMT(mode)
                require((file_type == 0 or (entry.is_dir() and stat.S_ISDIR(mode))
                         or (not entry.is_dir() and stat.S_ISREG(mode))) and not (entry.flag_bits & 0x41)
                        and entry.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED), "FPS_ENTRY_TYPE")
                require(entry.file_size >= 0 and entry.compress_size >= 0
                        and entry.file_size <= APK_LIMIT, "FPS_ENTRY_SIZE")
                total += entry.file_size
                require(total <= APK_LIMIT, "FPS_UNPACKED_SIZE")
                if entry.is_dir():
                    require(entry.file_size == 0, "FPS_DIRECTORY")
                    continue
                require(permitted(name), "FPS_UNEXPECTED_MEMBER")
                files.add(name)
                require(name != LEVEL or entry.file_size <= LEVEL_LIMIT, "FPS_LEVEL_SIZE")
                with archive.open(entry) as member:
                    if name in LIBS:
                        native_dependencies(member.read(APK_LIMIT + 1))
                    elif name == LEVEL:
                        level_raw = member.read(LEVEL_LIMIT + 1)
                    elif name in GRADLE_METADATA:
                        # 名称相同也不得携带替换过的额外内容。
                        size, digest = GRADLE_METADATA[name]
                        require(entry.file_size == size, "FPS_METADATA_MISMATCH")
                        require(hashlib.sha256(member.read(size + 1)).hexdigest() == digest,
                                "FPS_METADATA_MISMATCH")
                    else:
                        while member.read(1024 * 1024):
                            pass
            require(ASSETS <= files and LIBS <= files
                    and {"AndroidManifest.xml", "resources.arsc", "classes.dex"} <= files, "FPS_MISSING_MEMBER")
            require(level_raw is not None, "FPS_LEVEL_MISSING")
            level = decode_level(level_raw)
        final = os.fstat(source.fileno())
        require((initial.st_size, initial.st_mtime_ns, initial.st_ctime_ns)
                == (final.st_size, final.st_mtime_ns, final.st_ctime_ns), "FPS_APK_CHANGED")
    report = {"snapshot": level["snapshot"], "mode": level["mode"], "objects": len(level["scene"]["body"]["objects"]),
              "apkSha256": "sha256:" + apk_hash.hexdigest(), "apkBytes": initial.st_size,
              "levelSha256": "sha256:" + hashlib.sha256(level_raw).hexdigest(), "levelBytes": len(level_raw)}
    return level, report, level_raw


def inspect(path):
    # 保持原有调用方的返回形状。
    level, report, _ = _inspect_with_level_bytes(path)
    return level, report


def read_level_from_apk(path):
    # 返回同一受限 ZIP 检查中取得的原字节，避免验证后重新打开源文件。
    _, _, raw = _inspect_with_level_bytes(path)
    return raw


def verify(apk, previous=None):
    level, result = inspect(apk)
    if previous is not None:
        prior, old = inspect(previous)
        # 对关卡和模式做结构化精确比较，不要求不同构建的 DEX 或 SO 字节一致。
        fields = ("snapshot", "scene", "rules", "mode")
        canonical = lambda value: json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)
        require(all(canonical(level[field]) == canonical(prior[field]) for field in fields), "FPS_PREVIOUS_MISMATCH")
        result["previous"] = old
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--apk", required=True, type=Path)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    try:
        print(json.dumps(verify(args.apk, args.previous), ensure_ascii=False, separators=(",", ":")))
    except (OSError, ValueError, TypeError, KeyError, OverflowError, RecursionError,
            zipfile.BadZipFile, EOFError, struct.error, UnicodeError) as error:
        code = str(error) if re.fullmatch(r"FPS_[A-Z_]+", str(error)) else "FPS_INVALID_APK"
        print(json.dumps({"error": code}, separators=(",", ":")), file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
