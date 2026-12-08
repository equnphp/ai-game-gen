"""开发闭包夹具：仅验证格式与拒绝边界，不表示真实安装身份。"""
import importlib.util
import json
import os
import sys
import tempfile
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
        self.link_line = f'Running `"{exe}" -o "{producer}" fixture.o`'
        self.log.write_text(self.rust_line + "\n" + self.link_line, encoding="utf-8")
        self.args = SimpleNamespace(manifest=str(manifest), lock=str(lock), metadata=str(metadata_path), crate_root=str(crate),
                                    rustc=exe, cargo=exe, linker=exe, producer=str(producer), log=str(self.log), generation="fixture.1")

    def tearDown(self):
        self.temp.cleanup()

    def test_binding_and_determinism(self):
        inputs, binding = identity.build(self.args)
        self.assertEqual((inputs, binding), identity.build(self.args))
        model, doc = json.loads(inputs), json.loads(binding)
        self.assertEqual(doc["buildInputs"]["sha256"], identity.digest(inputs))
        self.assertEqual(doc["cookerBuild"], identity.digest(identity.canonical(doc["identity"])))
        self.assertEqual(model["rustcActions"][0]["inputClosureSha256"], model["linkActions"][0]["inputClosureSha256"])
        schema_path = MODULE.parents[3] / "architecture/full-local-v1/packages/android-apk-editor-export.1/cooker-binding.schema.json"
        try:
            import jsonschema
        except ImportError:
            return
        schema = json.loads(schema_path.read_text(encoding="utf-8"))
        jsonschema.Draft202012Validator(schema).validate(doc)
        jsonschema.Draft202012Validator(schema).validate(model)

    def test_absent_link_is_rejected(self):
        self.log.write_text(self.rust_line, encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "clang"):
            identity.build(self.args)

    def test_bad_generation_is_rejected(self):
        self.args.generation = "a..b"
        with self.assertRaisesRegex(ValueError, "generation"):
            identity.build(self.args)

    def test_lock_checksum_mismatch_is_rejected(self):
        file = self.root / "registry" / "dep-1.0.0" / ".cargo-checksum.json"
        file.write_text(json.dumps({"package": "b" * 64}), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Cargo.lock"):
            identity.build(self.args)


if __name__ == "__main__":
    unittest.main()
