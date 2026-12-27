"""世界玩家离线封套与 APK 交叉边界；不依赖设备或真实签名。"""
import copy
import json
from pathlib import Path
import tempfile
import unittest

import assemble
import verify_export as verify
from test_verify_export import canonical_world, fixture_level, world_manifest, write_apk


def source(view="3d"):
    return {"format": "gg-world-player/1", "mode": "explore", "snapshot": "", "locale": 0,
            "world": {"name": "A", "seed": 0, "radius": 16, "goal": 1, "view": view}, "contentHash": ""}


def encode(value):
    # 固定调用两套生产解码入口，输入仅为合成字节。
    return canonical_world(value)[1]


class WorldBoundary(unittest.TestCase):
    def check_valid(self, value):
        expected, raw = canonical_world(value)
        self.assertEqual(assemble.decode(raw), (expected, value["world"]["name"]))
        self.assertEqual(verify.decode_level(raw), expected)

    def check_invalid(self, raw):
        for decode in (assemble.decode, verify.decode_level):
            with self.subTest(decoder=decode.__module__):
                with self.assertRaises((ValueError, UnicodeError)):
                    decode(raw)

    def test_view_specific_lower_upper_bounds(self):
        for view in ("2d", "2.5d", "3d"):
            for high in (False, True):
                with self.subTest(view=view, upper=high):
                    value = source(view)
                    value["world"].update({"name": "界" * 80 if high else "𐐀",
                        "seed": 4294967295 if high else 0,
                        "radius": 512 if high else 16, "goal": 128 if high else 1})
                    value["locale"] = 6 if high else 0
                    self.check_valid(value)

    def test_integer_boolean_and_view_type_boundaries(self):
        for field, invalid in (("seed", [-1, 4294967296, False, 1.0]),
                               ("radius", [15, 513, True, 16.0]),
                               ("goal", [0, 129, False, 1.0])):
            for value in invalid:
                with self.subTest(field=field, value=value):
                    item = source()
                    item["world"][field] = value
                    self.check_invalid(encode(item))
        for value in (True, False, -1, 7, 0.0):
            with self.subTest(locale=value):
                item = source()
                item["locale"] = value
                self.check_invalid(encode(item))
        for view in ("2D", "2.50d", "", None, False, 3, []):
            with self.subTest(view=view):
                self.check_invalid(encode(source(view)))

    def test_unicode_name_and_canonical_bytes(self):
        item = source()
        item["world"]["name"] = '雪/"灯\\塔'
        self.check_valid(item)
        raw = encode(item)
        self.check_invalid(raw.replace("雪".encode(), b"\\u96ea"))
        self.check_invalid(raw.replace(b'"radius":16', b'"radius":16.0'))
        self.check_invalid(b'\xef\xbb\xbf' + raw)
        for invalid in (" 名", "名 ", "\u00a0名", "名\u00a0", "名\u0085"):
            with self.subTest(name=invalid):
                item["world"]["name"] = invalid
                self.check_invalid(encode(item))
        self.check_invalid(encode(source()).replace(b'"name":"A"', b'"name":"\\ud800"'))

    def test_nested_duplicate_and_malformed_utf8(self):
        raw = encode(source())
        self.check_invalid(raw.replace(b'"seed":0', b'"seed":0,"seed":0'))
        self.check_invalid(raw.replace(b'"name":"A"', b'"name":"' + bytes([255]) + b'"'))


class WorldArchive(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.apk = Path(self.directory.name) / "fixture.apk"

    def test_world_manifest_and_path_do_not_cross(self):
        world, raw = canonical_world(source("2d"))
        for package in ("com.aimeta.gamegen.fps", "com.aimeta.gamegen", "com.aimeta.gamegen.world.extra"):
            with self.subTest(package=package):
                write_apk(self.apk, world, raw_level=raw, extra={"AndroidManifest.xml": world_manifest(package)})
                with self.assertRaises(ValueError): verify.inspect(self.apk)
        write_apk(self.apk, world, raw_level=raw, extra={"assets/gamegen/world/extra.json": b"{}"})
        with self.assertRaises(ValueError): verify.inspect(self.apk)

    def test_fps_payload_in_world_package_must_be_rejected(self):
        # FPS 数据也必须使用自己的包名。
        level = fixture_level()
        write_apk(self.apk, level, extra={"AndroidManifest.xml": world_manifest()})
        with self.assertRaises(ValueError):
            verify.inspect(self.apk)


if __name__ == "__main__":
    unittest.main()
