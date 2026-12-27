"""FPS APK 核对工具的隔离夹具，不依赖 Android SDK 或设备。"""
import argparse
import copy
import importlib.util
import json
import hashlib
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
import uuid
import warnings
import zipfile


spec = importlib.util.spec_from_file_location("verify_export", Path(__file__).with_name("verify_export.py"))
verify = importlib.util.module_from_spec(spec)
spec.loader.exec_module(verify)
assemble_spec = importlib.util.spec_from_file_location("fps_assemble", Path(__file__).with_name("assemble.py"))
assemble = importlib.util.module_from_spec(assemble_spec)
assemble_spec.loader.exec_module(assemble)



def canonical_world(value):
    # 合成样本按协议生成两级摘要，不能当成安装或运行证据。
    def encoded(obj):
        return json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode("utf-8")
    def digest(obj):
        return "sha256:" + hashlib.sha256(encoded(obj)).hexdigest()
    value = copy.deepcopy(value)
    value["snapshot"] = digest({"format":value["format"], "mode":value["mode"], "world":value["world"]})
    value["contentHash"] = digest({k: value[k] for k in ("format", "mode", "snapshot", "locale", "world")})
    return value, encoded(value)


def fixture_level():
    ids = [str(uuid.uuid4()) for _ in range(4)]
    objects = []
    for index, ident in enumerate(ids[:3]):
        obj = {"id": ident, "name": "样本", "kind": "character" if index == 0 else "static",
               "transform": {"translation": [index, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}
        obj["character" if index == 0 else "collider"] = (
            {"height": 1.8, "radius": 0.35} if index == 0 else {"shape": "box", "size": [1, 1, 1]})
        objects.append(obj)
    return {"format": "gg-fps-player/1", "snapshot": "sha256:" + "b" * 64, "mode": "combat", "locale": 0,
            "scene": {"documentId": ids[3], "kind": "scene3d", "schemaVersion": 1,
                      "versionId": str(uuid.uuid4()), "contentHash": "sha256:" + "a" * 64, "revision": "1",
                      "body": {"name": "训练场", "format": "gg-scene3d/1", "tickRate": 60,
                               "gravity": [0, -9.81, 0], "moveSpeed": 3, "objects": objects, "resources": []}},
            "rules": {"playerObjectId": ids[0], "targetObjectIds": ids[1:3],
                      "sceneDocumentId": ids[3], "goal": "hit_all_targets", "yawCdeg": 0}}


def world_manifest(package="com.aimeta.gamegen.world"):
    # 只构造离线清单解析夹具，不表示真实 APK 验收。
    values = ["manifest", "package", package]
    payload = bytearray()
    offsets = []
    for value in values:
        raw = value.encode("utf-8")
        offsets.append(len(payload))
        payload.extend(bytes((len(value), len(raw))) + raw + b"\0")
    while len(payload) % 4:
        payload.append(0)
    size = 28 + 4 * len(values) + len(payload)
    pool = struct.pack("<HHIIIIII", 1, 28, size, len(values), 0, 256, 28 + 4 * len(values), 0)
    pool += b"".join(struct.pack("<I", x) for x in offsets) + payload
    element = struct.pack("<HHIII", 0x102, 16, 56, 1, 0xffffffff)
    element += struct.pack("<IIHHHHHH", 0xffffffff, 0, 20, 20, 1, 0, 0, 0)
    element += struct.pack("<IIIHBBI", 0xffffffff, 1, 2, 8, 0, 3, 2)
    return struct.pack("<HHI", 3, 8, 8 + len(pool) + len(element)) + pool + element


def fixture_elf(library="libc.so"):
    # 自建最小 ELF 夹具只覆盖动态依赖解析，不能替代真实 Android 原生库验收。
    table = library.encode("ascii") + b"\0"
    size = 240 + len(table)
    ident = b"\x7fELF\x02\x01\x01" + bytes(9)
    header = struct.pack("<16sHHIQQQIHHHHHH", ident, 3, 183, 1, 0, 64, 0, 0, 64, 56, 2, 0, 0, 0)
    load = struct.pack("<IIQQQQQQ", 1, 4, 0, 0, 0, size, size, 4096)
    dynamic = struct.pack("<IIQQQQQQ", 2, 4, 176, 176, 0, 64, 64, 8)
    entries = b"".join(struct.pack("<qQ", tag, value) for tag, value in ((5, 240), (10, len(table)), (1, 0), (0, 0)))
    return header + load + dynamic + entries + table


def write_apk(path, level, *, omit=None, extra=None, native="libc.so", raw_level=None):
    members = {"AndroidManifest.xml": (world_manifest() if level.get("format") == "gg-world-player/1" else world_manifest("com.aimeta.gamegen.fps")), "resources.arsc": b"resources", "classes.dex": b"dex",
               "assets/licenses/Jolt.txt": b"jolt", "assets/licenses/LLVM.txt": b"llvm",
               "assets/licenses/json.txt": b"json", ("assets/gamegen/world/world.json" if level.get("format") == "gg-world-player/1" else "assets/fps-level.json"):
                   raw_level if raw_level is not None else json.dumps(level, ensure_ascii=False).encode(),
               "lib/arm64-v8a/libgamegen_editor_native.so": fixture_elf(native),
               "lib/arm64-v8a/libc++_shared.so": fixture_elf()}
    if omit:
        members.pop(omit)
    if extra:
        members.update(extra)
    with zipfile.ZipFile(path, "w") as archive:
        for name, data in members.items():
            archive.writestr(name, data)


class ExportVerification(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.level = fixture_level()
        self.apk = self.root / "current.apk"
        self.previous = self.root / "previous.apk"
        write_apk(self.apk, self.level)
        write_apk(self.previous, self.level)

    def test_valid_and_same_level(self):
        report = verify.verify(self.apk, self.previous)
        self.assertEqual(report["objects"], 3)
        self.assertEqual(report["snapshot"], self.level["snapshot"])
        self.assertEqual(report["mode"], "combat")
        self.assertEqual(report["levelSha256"], report["previous"]["levelSha256"])

    def test_world_envelope_and_rebuild_preserve_bytes(self):
        world = {"format":"gg-world-player/1", "mode":"explore", "snapshot":"sha256:" + "a" * 64,
                 "locale":2, "world":{"name":"探索世界","seed":0,"radius":16,"goal":1,"view":"2.5d"},
                 "contentHash":"sha256:" + "b" * 64}
        world, raw = canonical_world(world)
        write_apk(self.apk, world, raw_level=raw)
        write_apk(self.previous, world, raw_level=raw)
        self.assertEqual(verify.read_level_from_apk(self.apk), raw)
        self.assertEqual(verify.verify(self.apk, self.previous)["mode"], "explore")
        # 双路径混装及世界内容放入 FPS 路径都必须拒绝。
        write_apk(self.apk, world, raw_level=raw, extra={"assets/fps-level.json": raw})
        with self.assertRaises(ValueError): verify.verify(self.apk)
        write_apk(self.apk, world, raw_level=raw, omit="assets/gamegen/world/world.json",
                  extra={"assets/fps-level.json": raw})
        with self.assertRaises(ValueError): verify.verify(self.apk)
        write_apk(self.apk, world, raw_level=raw)
        self.assertEqual(assemble.decode(raw), (world, "探索世界"))
        write_apk(self.apk, world, raw_level=raw, extra={"AndroidManifest.xml": world_manifest("com.aimeta.gamegen.fps")})
        with self.assertRaises(ValueError): verify.verify(self.apk)
        write_apk(self.apk, world, raw_level=raw)
        changed = copy.deepcopy(world)
        changed["world"]["radius"] = 17
        changed, changed_raw = canonical_world(changed)
        write_apk(self.previous, changed, raw_level=changed_raw)
        with self.assertRaises(ValueError): verify.verify(self.apk, self.previous)

    def test_world_rejects_invalid_or_mixed_payloads(self):
        world = {"format":"gg-world-player/1", "mode":"explore", "snapshot":"sha256:" + "a" * 64,
                 "locale":0, "world":{"name":"W","seed":0,"radius":16,"goal":1,"view":"2.5d"},
                 "contentHash":"sha256:" + "b" * 64}
        for path, value in ((('world','seed'), -1), (('world','radius'), True), (('world','goal'), 129),
                            (('world','extra'), {}), (('world','view'), '4d'), (('rules',), {}), (('mode',), 'range'),
                            (('contentHash',), 'sha256:' + 'A' * 64)):
            with self.subTest(path=path):
                changed, _ = canonical_world(world)
                node = changed
                for key in path[:-1]: node = node[key]
                node[path[-1]] = value
                if path != ("contentHash",):
                    changed, _ = canonical_world(changed)
                raw = json.dumps(changed, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
                write_apk(self.apk, changed, raw_level=raw)
                with self.assertRaises(ValueError): verify.verify(self.apk)
        missing = copy.deepcopy(world)
        del missing["world"]["view"]
        write_apk(self.apk, missing)
        with self.assertRaises(ValueError): verify.verify(self.apk)
        _, raw = canonical_world(world)
        for invalid in (raw + b' ' * (4097 - len(raw)),
                        raw.replace(b'"mode":"explore"', b'"mode":"explore","mode":"explore"')):
            write_apk(self.apk, world, raw_level=invalid)
            with self.assertRaises(ValueError): verify.verify(self.apk)
    def test_missing_sensitive_and_unexpected_native_dependency(self):
        for kwargs in ({"omit": "assets/fps-level.json"},
                       {"extra": {"assets/project.sqlite": b"private"}},
                       {"extra": {"lib/arm64-v8a/libopencode.so": b"private"}},
                       {"native": "libopencode.so"}):
            with self.subTest(kwargs=kwargs):
                write_apk(self.apk, self.level, **kwargs)
                with self.assertRaises(ValueError):
                    verify.verify(self.apk)

    def test_fixed_gradle_metadata_accepts_only_exact_paths_and_bytes(self):
        # 这些成员来自固定构建的真实字节；相近名称和同名改写都不能借兼容规则通过。
        metadata = {
            "META-INF/com/android/build/gradle/app-metadata.properties":
                b"appMetadataVersion=1.1\nandroidGradlePluginVersion=8.13.1\n",
            "META-INF/androidx.activity_activity.version": b"1.7.0\n",
            "META-INF/services/kotlinx.coroutines.CoroutineExceptionHandler":
                b"kotlinx.coroutines.android.AndroidExceptionPreHandler\n",
        }
        write_apk(self.apk, self.level, extra=metadata)
        self.assertEqual(verify.verify(self.apk)["snapshot"], self.level["snapshot"])
        for path, content in (
            ("META-INF/androidx.activity_activity.version", b"1.7.1\n"),
            ("META-INF/com/android/build/gradle/app-metadata.properties", b"private"),
            ("META-INF/androidx.activity_activity.extra.version", b"1.7.0\n"),
            ("META-INF/services/kotlinx.coroutines.PrivateFactory", b"private"),
            ("kotlin/private.kotlin_builtins", b"private"),
            ("DebugProbesKt.bin.extra", b"private"),
        ):
            with self.subTest(path=path):
                write_apk(self.apk, self.level, extra={path: content})
                with self.assertRaises(ValueError):
                    verify.verify(self.apk)

    def test_scene_and_snapshot_tampering(self):
        variants = []
        for path, value in ((("snapshot",), "sha256:" + "c" * 64),
                            (("scene", "documentId"), str(uuid.uuid4())),
                            (("rules", "playerObjectId"), self.level["rules"]["targetObjectIds"][0]),
                            (("scene", "body", "objects", 1, "name"), "变更"),
                            (("mode",), "range")):
            changed = copy.deepcopy(self.level)
            node = changed
            for key in path[:-1]:
                node = node[key]
            node[path[-1]] = value
            variants.append(changed)
        for changed in variants:
            with self.subTest(changed=changed):
                write_apk(self.apk, changed)
                with self.assertRaises(ValueError):
                    verify.verify(self.apk, self.previous)

    def test_duplicate_json_and_oversize(self):
        for raw in (b'{"format":"x","format":"y"}', b" " * (verify.LEVEL_LIMIT + 1)):
            write_apk(self.apk, self.level, raw_level=raw)
            with self.assertRaises(ValueError):
                verify.verify(self.apk)

    def test_duplicate_and_ambiguous_zip_paths(self):
        for entry in ("assets/fps-level.json", "ASSETS/FPS-LEVEL.JSON",
                      "assets/../project.sqlite", "assets/fps-level.json/private"):
            with self.subTest(entry=entry):
                write_apk(self.apk, self.level)
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore", UserWarning)
                    with zipfile.ZipFile(self.apk, "a") as archive:
                        archive.writestr(entry, b"x")
                with self.assertRaises(ValueError):
                    verify.verify(self.apk)

    def test_same_content_permits_distinct_dex_and_locale(self):
        other = copy.deepcopy(self.level)
        other["locale"] = 2
        write_apk(self.apk, other, extra={"classes2.dex": b"new dex"})
        self.assertEqual(verify.verify(self.apk, self.previous)["mode"], "combat")

    def test_extract_exact_bytes_with_one_open_and_preserve_inspect_api(self):
        original = json.dumps(self.level, ensure_ascii=False, indent=2).encode("utf-8")
        write_apk(self.apk, self.level, raw_level=original)
        open_file = Path.open
        openings = []

        def counted(path, *args, **kwargs):
            if path == self.apk:
                openings.append(path)
            return open_file(path, *args, **kwargs)

        with mock.patch.object(Path, "open", counted):
            result = verify.read_level_from_apk(self.apk)
        self.assertEqual(openings, [self.apk])
        self.assertEqual(result, original)
        # 源文件之后变更也不能改变已经交给构建的字节。
        changed = copy.deepcopy(self.level)
        changed["mode"] = "range"
        write_apk(self.apk, changed)
        self.assertEqual(result, original)
        level, report = verify.inspect(self.apk)
        self.assertEqual((level["mode"], report["mode"]), ("range", "range"))

    def test_extract_rejects_missing_duplicate_and_unsafe_members(self):
        for options in ({"omit": "assets/fps-level.json"},
                        {"extra": {"assets/project.sqlite": b"private"}},
                        {"raw_level": b'{"format":"x","format":"y"}'}):
            with self.subTest(options=options):
                write_apk(self.apk, self.level, **options)
                with self.assertRaises(ValueError):
                    verify.read_level_from_apk(self.apk)
        write_apk(self.apk, self.level)
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with zipfile.ZipFile(self.apk, "a") as archive:
                archive.writestr("assets/fps-level.json", b"ambiguous")
        with self.assertRaises(ValueError):
            verify.read_level_from_apk(self.apk)

    def test_stage_rejects_bad_apk_before_creating_inputs(self):
        write_apk(self.apk, self.level, extra={"assets/project.sqlite": b"private"})
        args = argparse.Namespace(template=False, from_apk=self.apk, level=None)
        target = self.root / "rebuild-inputs"
        with self.assertRaises(ValueError):
            assemble.stage(args, target)
        self.assertFalse(target.exists())

    def test_stage_from_apk_copies_only_original_level_and_explicit_libraries(self):
        raw = json.dumps(self.level, ensure_ascii=False, indent=2).encode("utf-8")
        write_apk(self.apk, self.level, raw_level=raw)
        ndk = self.root / "ndk"
        llvm = ndk / "toolchains/llvm/prebuilt/windows-x86_64"
        shared = llvm / "sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
        shared.parent.mkdir(parents=True)
        shared.write_bytes(b"explicit c++")
        (ndk / "source.properties").write_text("Pkg.Revision = 27.3.13750724", encoding="utf-8")
        (llvm / "NOTICE").write_text("fixture notice", encoding="utf-8")
        rust = self.root / "new.so"
        rust.write_bytes(b"new fps-level.json library")
        args = argparse.Namespace(template=False, from_apk=self.apk, level=None, rust=rust, ndk=ndk)

        def readelf(*args, **kwargs):
            if "--wide" in args:
                return " FUNC GLOBAL DEFAULT 1 android_main\n FUNC GLOBAL DEFAULT 1 JNI_OnLoad\n"
            return "Shared library: [libc.so]"

        target = self.root / "rebuild-inputs"
        with mock.patch.object(assemble, "check_aarch64"), mock.patch.object(assemble, "check_libcxx_digest"), \
                mock.patch.object(assemble, "run", side_effect=readelf):
            level, entries = assemble.stage(args, target)
        self.assertEqual(level, self.level)
        self.assertEqual((target / "assets/fps-level.json").read_bytes(), raw)
        self.assertEqual((target / "jniLibs/arm64-v8a/libgamegen_editor_native.so").read_bytes(), rust.read_bytes())
        self.assertEqual((target / "jniLibs/arm64-v8a/libc++_shared.so").read_bytes(), shared.read_bytes())
        self.assertEqual(set(entries), verify.ASSETS | verify.LIBS)

    def test_main_routes_apk_with_rust_and_keeps_level_route(self):
        root = str(self.root)
        common = ["--rust", "new.so", "--toolchain", "toolchain.json", "--output", "out.apk",
                  "--sdk", root, "--ndk", root]
        with mock.patch.object(sys, "argv", ["assemble.py", "--world-template", "--toolchain", "toolchain.json",
                                             "--output", "out.apk", "--sdk", root, "--ndk", root]), \
                mock.patch.object(assemble, "build") as build:
            assemble.main()
            self.assertTrue(build.call_args.args[0].world_template)
        for source, field in ((["--from-apk", str(self.apk)], "from_apk"),
                              (["--level", "level.json"], "level")):
            with self.subTest(source=source), mock.patch.object(sys, "argv", ["assemble.py"] + source + common), \
                    mock.patch.object(assemble, "build") as build:
                assemble.main()
                args = build.call_args.args[0]
                self.assertEqual(getattr(args, field), Path(source[1]))
                self.assertEqual(args.rust, Path("new.so"))

    def test_isolated_python_cli_and_mutual_exclusion(self):
        # 隔离模式忽略环境编码配置，按原始字节检查输出以避免误解码。
        script = Path(__file__).with_name("assemble.py")
        command = [sys.executable, "-I", "-B", "-S", str(script)]
        help_result = subprocess.run(command + ["--help"], capture_output=True)
        self.assertEqual(help_result.returncode, 0, help_result.stderr)
        self.assertIn(b"--from-apk", help_result.stdout)
        required = ["--toolchain", "x", "--output", "x", "--sdk", "x", "--ndk", "x"]
        for sources in (["--from-apk", "a", "--level", "b", "--rust", "c"],
                        ["--from-apk", "a", "--template", "--rust", "c"],
                        ["--template", "--world-template"],
                        ["--from-apk", "a"],
                        ["--template", "--rust", "c"]):
            with self.subTest(sources=sources):
                result = subprocess.run(command + sources + required, capture_output=True)
                self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
