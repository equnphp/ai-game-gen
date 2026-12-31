import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from PIL import Image

MODULE = Path(__file__).with_name("ui_capture_compare.py")
spec = importlib.util.spec_from_file_location("ui_capture_compare", MODULE)
ui = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ui)


class CompareTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.root = Path(self.temp.name)
        self.old_root = ui.REPO_ROOT
        ui.REPO_ROOT = self.root
        self.design = self.root / "design.png"
        self.actual = self.root / "actual.png"
        Image.new("RGB", (4, 4), "red").save(self.design)
        Image.new("RGB", (4, 4), "red").save(self.actual)

    def tearDown(self):
        ui.REPO_ROOT = self.old_root
        self.temp.cleanup()

    def test_exact_and_changed_pixel(self):
        out = self.root / "out"
        exact = ui.compare(self.design, self.actual, out, {"id": "exact"})
        self.assertTrue(exact["exact"])
        self.assertTrue(exact["passed"])
        changed = Image.new("RGB", (4, 4), "red")
        changed.putpixel((2, 1), (0, 0, 255))
        changed.save(self.actual)
        result = ui.compare(self.design, self.actual, out, {"id": "changed"})
        self.assertEqual(result["changedPixels"], 1)
        self.assertEqual(result["differenceRatio"], 1 / 16)
        self.assertFalse(result["passed"])

    def test_ignored_region_is_reported_and_excluded(self):
        changed = Image.new("RGB", (4, 4), "red")
        changed.putpixel((2, 1), (0, 0, 255))
        changed.save(self.actual)
        result = ui.compare(self.design, self.actual, self.root / "out", {
            "id": "ignored", "ignore": [{"rect": [2, 1, 1, 1], "reason": "系统时钟"}],
        })
        self.assertTrue(result["exact"])
        self.assertEqual(result["ignoredRegions"][0]["reason"], "系统时钟")

    def test_raw_conversion_and_manifest_validation(self):
        raw = self.root / "capture.rgba"
        raw.write_bytes(bytes([255, 0, 0, 255]) * 16)
        output = ui.raw_to_png(raw, 4, 4, self.root / "raw.png")
        with Image.open(output) as image:
            self.assertEqual(image.getpixel((0, 0)), (255, 0, 0))
        manifest = self.root / "manifest.json"
        scenario = {"id": "one", "design": "design.png", "actions": []}
        manifest.write_text(json.dumps({"version": 1, "package": "com.aimeta.gamegen", "scenarios": [scenario, scenario]}))
        with self.assertRaises(ValueError):
            ui.load_manifest(manifest)


if __name__ == "__main__":
    unittest.main()