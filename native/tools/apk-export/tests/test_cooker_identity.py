"""开发闭包夹具：仅验证格式与拒绝边界，不表示真实安装身份。"""
import importlib.util
import io
import json
import os
import sys
import tempfile
import tarfile
import unittest
from pathlib import Path
from types import SimpleNamespace

MODULE = Path(__file__).resolve().parents[1] / "cooker_identity.py"
spec = importlib.util.spec_from_file_location("cooker_identity", MODULE)
identity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(identity)


class CookerIdentityTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="apk cooker fixture ")
        self.root = Path(self.temp.name)
        crate = self.root / "crate"
        crate.mkdir()
        (crate / "Cargo.toml").write_text('[package]\nname="gg-image-cooker"\nversion="0.1.0"\n', encoding="utf-8")
        (crate / "lib.rs").write_text("// fixture\n", encoding="utf-8")
        registry = self.root / "registry" / "dep-1.0.0"
        registry.mkdir(parents=True)
        (registry / "Cargo.toml").write_text("[package]\nname='dep'\nversion='1.0.0'\n", encoding="utf-8")
        checksum = "a" * 64
        (registry / ".cargo-checksum.json").write_text(json.dumps({"package": checksum, "files": {}}), encoding="utf-8")
        manifest = self.root / "Cargo.toml"
        manifest.write_text("[package]\nname='editor'\nversion='0.1.0'\n", encoding="utf-8")
        lock = self.root / "Cargo.lock"
        lock.write_text('[[package]]\nname="dep"\nversion="1.0.0"\nsource="registry+https://example.invalid"\nchecksum="' + checksum + '"\n', encoding="utf-8")
        metadata = {"packages": [{"id": "root", "name": "gg-image-cooker", "manifest_path": str(crate / "Cargo.toml")},
                                 {"id": "dep", "name": "dep", "version": "1.0.0", "source": "registry+https://example.invalid", "manifest_path": str(registry / "Cargo.toml")}],
                    "resolve": {"nodes": [{"id": "root", "deps": [{"pkg": "dep"}]}, {"id": "dep", "deps": [], "features": ["default"]}]}}
        metadata_path = self.root / "metadata.json"
        metadata_path.write_text(json.dumps(metadata), encoding="utf-8")
        output = self.root / "out"
        output.mkdir()
        (output / "libgg_image_cooker-abc.rlib").write_bytes(b"fixture")
        producer = self.root / "libgamegen_editor_native.so"
        producer.write_bytes(b"fixture producer")
        self.log = self.root / "cargo.log"
        exe = str(Path(sys.executable).resolve())
        self.rust_line = f'Running `"{exe}" --crate-name gg_image_cooker --target aarch64-linux-android --out-dir "{output}" -C extra-filename=-abc`'
        self.link_argv = [exe, "-o", str(producer), "fixture.o"]
        self.link_log = self.root / "link.jsonl"
        self.link_log.write_text(json.dumps(self.link_argv) + "\n", encoding="utf-8")
        self.log.write_text(self.rust_line + "\n", encoding="utf-8")
        self.args = SimpleNamespace(manifest=str(manifest), lock=str(lock), metadata=str(metadata_path), crate_root=str(crate),
                                    rustc=exe, cargo=exe, linker=exe, producer=str(producer), log=str(self.log),
                                    link_log=str(self.link_log), generation="fixture.1")

    def tearDown(self):
        self.temp.cleanup()

    def test_binding_and_determinism(self):
        inputs, binding = identity.build(self.args)
        self.assertEqual((inputs, binding), identity.build(self.args))
        model, doc = json.loads(inputs), json.loads(binding)
        self.assertEqual(doc["buildInputs"]["sha256"], identity.digest(inputs))
        self.assertEqual(doc["cookerBuild"], identity.digest(identity.canonical(doc["identity"])))
        self.assertEqual(model["rustcActions"][0]["inputClosureSha256"], model["linkActions"][0]["inputClosureSha256"])
        self.assertEqual(model["linkActions"][0]["argv"], self.link_argv)
        schema_path = MODULE.parents[3] / "architecture/full-local-v1/packages/android-apk-editor-export.1/cooker-binding.schema.json"
        try:
            import jsonschema
        except ImportError:
            return
        schema = json.loads(schema_path.read_text(encoding="utf-8"))
        jsonschema.Draft202012Validator(schema).validate(doc)
        jsonschema.Draft202012Validator(schema).validate(model)

    def test_absent_link_is_rejected(self):
        self.link_log.write_text("", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "clang"):
            identity.build(self.args)

    def test_missing_link_log_is_rejected(self):
        self.link_log.unlink()
        with self.assertRaises(FileNotFoundError):
            identity.build(self.args)

    def test_duplicate_link_is_rejected(self):
        self.link_log.write_text((json.dumps(self.link_argv) + "\n") * 2, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "恰有一条"):
            identity.build(self.args)

    def test_unrelated_commands_do_not_hide_target(self):
        other = [[self.link_argv[0], "--version"],
                 [self.link_argv[0], "-o", "relative-output.so"], self.link_argv]
        self.link_log.write_text("".join(json.dumps(row) + "\n" for row in other), encoding="utf-8")
        inputs, _ = identity.build(self.args)
        self.assertEqual(json.loads(inputs)["linkActions"][0]["argv"], self.link_argv)

    def test_malformed_link_log_is_rejected(self):
        for line in ('not-json', '{}', '[1]', '[]', '["tool", null]'):
            with self.subTest(line=line):
                self.link_log.write_text(line + "\n", encoding="utf-8")
                with self.assertRaises(ValueError):
                    identity.build(self.args)

    def test_link_for_other_output_is_rejected(self):
        self.link_log.write_text(json.dumps([self.link_argv[0], "-o", str(self.root / "other.so")]) + "\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "恰有一条"):
            identity.build(self.args)

    def test_wrong_linker_and_bad_output_are_rejected(self):
        for argv in ([str(self.root / "missing.exe"), "-o", self.args.producer],
                     [str(self.root / "Cargo.toml"), "-o", self.args.producer],
                     [self.link_argv[0], "-o", "relative.so"],
                     [self.link_argv[0], "-o"],
                     [self.link_argv[0], "-o", self.args.producer, "-o", self.args.producer]):
            with self.subTest(argv=argv):
                self.link_log.write_text(json.dumps(argv) + "\n", encoding="utf-8")
                with self.assertRaises((ValueError, FileNotFoundError)):
                    identity.build(self.args)

    def test_changed_linker_digest_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "链接工具在采集期间发生变化"):
            identity.action_rows(self.log.read_text(encoding="utf-8"), self.link_log.read_text(encoding="utf-8"),
                                 self.args.rustc, self.args.linker, "sha256:" + "0" * 64,
                                 self.args.producer, "sha256:" + "1" * 64)

    def test_bad_generation_is_rejected(self):
        self.args.generation = "a..b"
        with self.assertRaisesRegex(ValueError, "generation"):
            identity.build(self.args)

    def test_lock_checksum_mismatch_is_rejected(self):
        file = self.root / "registry" / "dep-1.0.0" / ".cargo-checksum.json"
        file.write_text(json.dumps({"package": "b" * 64}), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            identity.build(self.args)

    def test_registry_archive_fallback_checks_extracted_bytes(self):
        directory = self.root / "registry2" / "src" / "example" / "dep-1.0.0"
        directory.mkdir(parents=True)
        (directory / "Cargo.toml").write_bytes(b"example package\n")
        cache = self.root / "registry2" / "cache" / "example"
        cache.mkdir(parents=True)
        archive = cache / "dep-1.0.0.crate"
        with tarfile.open(archive, "w:gz") as tar:
            data = (directory / "Cargo.toml").read_bytes()
            info = tarfile.TarInfo("dep-1.0.0/Cargo.toml")
            info.size = len(data)
            tar.addfile(info, io.BytesIO(data))
        checksum = identity.digest(archive.read_bytes()).removeprefix("sha256:")
        Path(self.args.lock).write_text('[[package]]\nname="dep"\nversion="1.0.0"\nsource="registry+https://example.invalid"\nchecksum="' + checksum + '"\n', encoding="utf-8")
        metadata = json.loads(Path(self.args.metadata).read_text(encoding="utf-8"))
        metadata["packages"][1]["manifest_path"] = str(directory / "Cargo.toml")
        Path(self.args.metadata).write_text(json.dumps(metadata), encoding="utf-8")
        identity.build(self.args)
        (directory / "Cargo.toml").write_bytes(b"changed\n")
        with self.assertRaisesRegex(ValueError, "原包不一致"):
            identity.build(self.args)


if __name__ == "__main__":
    unittest.main()
