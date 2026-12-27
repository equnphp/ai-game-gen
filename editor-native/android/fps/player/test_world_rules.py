"""世界规则原字节和安装回执的隔离回归；不依赖仓库或 Android 工具链。"""
import hashlib
from pathlib import Path
import tempfile
import unittest

import world_rules


RULE = b"gg-world-explore-rules/2"
FILES = (
    "src/viewport/world/sim.rs",
    "src/viewport/world/terrain.rs",
    "src/viewport/world/footprint.rs",
    "src/viewport/world/contact.rs",
    "src/navigation/grid.rs",
)


def sha(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


class WorldRules(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.contents = []
        for index, name in enumerate(FILES):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            content = (f"fixture-{index} 第一行\n第二行\n").encode("utf-8")
            path.write_bytes(content)
            self.contents.append(content)
        self.template = b"\x50\x4b\x03\x04dummy-template\x00"

    def binary(self, digest, suffix=b""):
        # 仅为身份解析使用的字节，不伪装成真实 ELF 或发布凭据。
        return b"fake-binary\x00" + RULE + b"=" + digest.encode("ascii") + b"\x00" + suffix

    def test_sources_hash_order_and_individual_raw_bytes(self):
        rules, inputs = world_rules.sources(self.root)
        self.assertEqual(rules, sha(RULE + b"".join(self.contents)))
        self.assertEqual(len(inputs), 5)
        for row, path, data in zip(inputs, FILES, self.contents):
            self.assertEqual(set(row), {"path", "bytes", "sha256"})
            self.assertEqual(row["path"], path)
            self.assertEqual(row["bytes"], len(data))
            self.assertEqual(row["sha256"], sha(data))
        self.assertEqual(world_rules.sources(self.root), (rules, inputs))

    def test_each_source_and_line_endings_change_identity(self):
        initial, facts = world_rules.sources(self.root)
        native = self.binary(initial)
        for index, name in enumerate(FILES):
            with self.subTest(path=name):
                path = self.root / name
                original = self.contents[index]
                for changed in (original + b"x", original.replace(b"\n", b"\r\n")):
                    path.write_bytes(changed)
                    updated, inputs = world_rules.sources(self.root)
                    self.assertEqual(updated, sha(RULE + b"".join(
                        changed if i == index else data for i, data in enumerate(self.contents))))
                    self.assertNotEqual(updated, initial)
                    self.assertEqual(inputs[index]["bytes"], len(changed))
                    self.assertEqual(inputs[index]["sha256"], sha(changed))
                    for other in range(5):
                        if other != index:
                            self.assertEqual(inputs[other], facts[other])
                    # 原二进制绑定旧规则，不允许把它登记成新规则的产物。
                    with self.assertRaises(ValueError):
                        world_rules.receipt(self.root, native, self.template)
                path.write_bytes(original)

    def test_missing_source_refuses_to_produce_identity(self):
        (self.root / FILES[2]).unlink()
        with self.assertRaises((OSError, ValueError)):
            world_rules.sources(self.root)

    def test_receipt_binds_exact_binary_template_and_rules(self):
        digest, inputs = world_rules.sources(self.root)
        native = self.binary(digest)
        receipt = world_rules.receipt(self.root, native, self.template)
        self.assertEqual(receipt["rulesId"], RULE.decode("ascii"))
        self.assertEqual(receipt["rulesDigest"], digest)
        self.assertEqual(receipt["inputs"], inputs)
        self.assertEqual(receipt["binarySha256"], sha(native))
        self.assertEqual(receipt["templateSha256"], sha(self.template))
        for field in ("sourceRevision", "buildId"):
            self.assertIsInstance(receipt[field], str)
            self.assertTrue(receipt[field])
        altered_binary = native + b"\x01"
        binary_receipt = world_rules.receipt(self.root, altered_binary, self.template)
        self.assertEqual(binary_receipt["binarySha256"], sha(altered_binary))
        self.assertNotEqual(binary_receipt["binarySha256"], receipt["binarySha256"])
        altered_template = self.template + b"\x01"
        template_receipt = world_rules.receipt(self.root, native, altered_template)
        self.assertEqual(template_receipt["templateSha256"], sha(altered_template))
        self.assertNotEqual(template_receipt["templateSha256"], receipt["templateSha256"])
        self.assertEqual(binary_receipt["rulesDigest"], digest)
        self.assertEqual(template_receipt["rulesDigest"], digest)

    def test_bad_embedded_markers_and_empty_inputs_are_rejected(self):
        digest, _ = world_rules.sources(self.root)
        good = self.binary(digest)
        other = "sha256:" + ("0" * 64 if digest[7:] != "0" * 64 else "1" * 64)
        for native in (
            b"",
            b"fake-binary-without-marker",
            b"gg-world-explore-rules/1=" + digest.encode("ascii"),
            self.binary(other),
            good + RULE + b"=" + other.encode("ascii") + b"\x00",
            good + b"gg-world-explore-rules/1=" + digest.encode("ascii") + b"\x00",
        ):
            with self.subTest(native=native):
                with self.assertRaises(ValueError):
                    world_rules.receipt(self.root, native, self.template)
        with self.assertRaises(ValueError):
            world_rules.receipt(self.root, good, b"")


if __name__ == "__main__":
    unittest.main()
