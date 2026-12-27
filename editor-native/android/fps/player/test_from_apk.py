"""离线检查从 FPS APK 读取关卡及重新暂存的边界。"""

import argparse
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import warnings
import zipfile

import assemble
from test_assemble import sample
from test_verify_export import fixture_elf, world_manifest


class FromApk(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.apk = self.root / "source.apk"
        self.target = self.root / "staged"
        self.level = sample()
        # 保留空白、换行及非 ASCII 字符，以检测任何重新序列化。
        self.raw = (json.dumps(self.level, ensure_ascii=False, indent=3) + "\n").encode("utf-8")

    def write_apk(self, raw=None, *, omit_level=False, extra=()):
        members = [
            ("AndroidManifest.xml", world_manifest("com.aimeta.gamegen.fps")),
            ("resources.arsc", b"source resources"),
            ("classes.dex", b"source dex sentinel"),
            ("assets/licenses/Jolt.txt", b"source jolt sentinel"),
            ("assets/licenses/LLVM.txt", b"source llvm sentinel"),
            ("assets/licenses/json.txt", b"source json sentinel"),
            ("lib/arm64-v8a/libgamegen_editor_native.so", fixture_elf()),
            ("lib/arm64-v8a/libc++_shared.so", fixture_elf()),
        ]
        if not omit_level:
            members.append(("assets/fps-level.json", self.raw if raw is None else raw))
        members.extend(extra)
        # 压缩大空白边界，避免在临时目录生成大文件。
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)
            with zipfile.ZipFile(self.apk, "w", compression=zipfile.ZIP_DEFLATED) as archive:
                for name, content in members:
                    archive.writestr(name, content)

    def args(self):
        return argparse.Namespace(template=False, from_apk=self.apk, level=None,
                                  rust=self.root / "current.so", ndk=self.root / "ndk")

    def test_stage_preserves_level_bytes_and_uses_explicit_inputs(self):
        self.write_apk(extra=[("res/drawable/source.xml", b"source resource sentinel")])
        args = self.args()
        llvm = args.ndk / "toolchains/llvm/prebuilt/windows-x86_64"
        shared = llvm / "sysroot/usr/lib/aarch64-linux-android/libc++_shared.so"
        shared.parent.mkdir(parents=True)
        shared.write_bytes(b"new shared library")
        (args.ndk / "source.properties").write_text("Pkg.Revision = 27.3.13750724", encoding="utf-8")
        (llvm / "NOTICE").write_text("local notice", encoding="utf-8")
        args.rust.write_bytes(b"new fps-level.json library")

        def readelf(*command, **_kwargs):
            if "--wide" in command:
                return " FUNC GLOBAL DEFAULT 1 android_main\n FUNC GLOBAL DEFAULT 1 JNI_OnLoad\n"
            return "Shared library: [libc.so]"

        # 核对外部原生工具由主会话负责，此处只替换工具边界，来源 APK 检查仍真实执行。
        with mock.patch.object(assemble, "check_aarch64"), \
                mock.patch.object(assemble, "check_libcxx_digest"), \
                mock.patch.object(assemble, "run", side_effect=readelf):
            decoded, entries = assemble.stage(args, self.target)

        self.assertEqual(decoded, self.level)
        self.assertEqual((self.target / "assets/fps-level.json").read_bytes(), self.raw)
        self.assertEqual((self.target / "jniLibs/arm64-v8a/libgamegen_editor_native.so").read_bytes(), args.rust.read_bytes())
        self.assertEqual((self.target / "jniLibs/arm64-v8a/libc++_shared.so").read_bytes(), shared.read_bytes())
        self.assertEqual(set(entries), {
            "assets/fps-level.json", "assets/licenses/Jolt.txt", "assets/licenses/LLVM.txt",
            "assets/licenses/json.txt", "lib/arm64-v8a/libgamegen_editor_native.so",
            "lib/arm64-v8a/libc++_shared.so",
        })
        # 来源 APK 的 DEX、资源和许可内容不能进入新暂存区。
        for file in self.target.rglob("*"):
            if file.is_file():
                self.assertNotIn(b"sentinel", file.read_bytes())

    def assert_rejected_before_staging(self, expected):
        with self.assertRaisesRegex(ValueError, expected):
            assemble.stage(self.args(), self.target)
        self.assertFalse(self.target.exists())

    def test_missing_duplicate_and_case_ambiguous_level(self):
        for name, options, error in [
            ("missing", {"omit_level": True}, "FPS_MISSING_MEMBER"),
            ("duplicate", {"extra": [("assets/fps-level.json", self.raw)]}, "FPS_DUPLICATE_ENTRY"),
            ("case", {"extra": [("ASSETS/FPS-LEVEL.JSON", self.raw)]}, "FPS_AMBIGUOUS_ENTRY"),
        ]:
            with self.subTest(name=name):
                self.write_apk(**options)
                self.assert_rejected_before_staging(error)

    def test_unsafe_and_colliding_paths_are_rejected(self):
        for path, error in [
            ("assets/../project.sqlite", "FPS_ENTRY_PATH"),
            ("/assets/fps-level.json", "FPS_ENTRY_PATH"),
            ("assets\\fps-level.json", "FPS_ENTRY_PATH"),
            ("assets/fps-level.json/child", "FPS_PATH_COLLISION"),
            ("assets/project.sqlite", "FPS_UNEXPECTED_MEMBER"),
        ]:
            with self.subTest(path=path):
                if path == "assets\\fps-level.json":
                    # Windows 的 writestr 会规范化反斜杠，先写等长哨兵再替换 ZIP 原始文件名。
                    marker = b"assetsXfps-level.json"
                    replacement = b"assets\\fps-level.json"
                    self.assertEqual(len(marker), len(replacement))
                    self.write_apk(extra=[(marker.decode("ascii"), b"x")])
                    raw = self.apk.read_bytes()
                    self.assertEqual(raw.count(marker), 2)
                    with zipfile.ZipFile(self.apk) as archive:
                        entry = archive.getinfo(marker.decode("ascii"))
                        local_name = entry.header_offset + 30
                        central_name = raw.find(marker, archive.start_dir)
                        self.assertEqual(raw[entry.header_offset:entry.header_offset + 4], b"PK\x03\x04")
                        self.assertEqual(raw[local_name:local_name + len(marker)], marker)
                        self.assertGreaterEqual(central_name, archive.start_dir + 46)
                        self.assertEqual(raw[central_name - 46:central_name - 42], b"PK\x01\x02")
                    self.apk.write_bytes(raw.replace(marker, replacement))
                    with zipfile.ZipFile(self.apk) as archive:
                        entries = [entry for entry in archive.infolist() if entry.orig_filename == path]
                        self.assertEqual(len(entries), 1)
                        entry = entries[0]
                        self.assertEqual(archive.read(entry), b"x")
                else:
                    self.write_apk(extra=[(path, b"x")])
                self.assert_rejected_before_staging(error)

    def test_rejects_oversized_level_and_invalid_json(self):
        invalid = [
            (b" " * (assemble.LIMIT + 1), "FPS_LEVEL_SIZE"),
            (b"", "FPS_LEVEL_SIZE"),
            (b'{"format":"x","format":"y"}', "FPS_DUPLICATE_JSON_KEY"),
            (b'{}', "FPS_LEVEL_FIELDS"),
        ]
        for raw, error in invalid:
            with self.subTest(error=error):
                self.write_apk(raw=raw)
                self.assert_rejected_before_staging(error)

    def test_non_zip_source_is_rejected_before_staging(self):
        self.apk.write_bytes(b"not an apk")
        with self.assertRaises(zipfile.BadZipFile):
            assemble.stage(self.args(), self.target)
        self.assertFalse(self.target.exists())

    def test_invalid_encoding_and_malformed_json_are_rejected(self):
        for raw in (b"\xff", b'{"format":'):
            with self.subTest(raw=raw):
                self.write_apk(raw=raw)
                with self.assertRaises(ValueError):
                    assemble.stage(self.args(), self.target)
                self.assertFalse(self.target.exists())


if __name__ == "__main__":
    unittest.main()
