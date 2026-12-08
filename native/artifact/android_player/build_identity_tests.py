"""验证构建身份对依赖变化保持失败关闭。"""

import importlib.util
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("assembler_identity", Path(__file__).with_name("build_identity.py"))
identity = importlib.util.module_from_spec(spec)
spec.loader.exec_module(identity)


class IdentityFailureTests(unittest.TestCase):
    def test_changed_compile_closure_invalidates_old_receipts(self):
        root, parent, ninja, abi, contract = map(Path, sys.argv[1:6])
        with tempfile.TemporaryDirectory(dir=parent) as directory:
            build = Path(directory)
            generated = build / "generated"
            generated.mkdir()
            header = generated / "apk-assembler-build-id.hpp"
            header.write_text("old", encoding="utf-8")
            for name in ("apk-assembler-build-inputs.json", "apk-assembler-link-inputs.json"):
                (generated / name).write_text("old", encoding="utf-8")
            compile_row = {"output": "generated/test.obj", "role": "cxx_compiler", "argv": [],
                           "inputClosureSha256": "sha256:" + "1" * 64}
            changed = {**compile_row, "inputClosureSha256": "sha256:" + "2" * 64}
            archive = {"output": "generated/lib.a", "role": "archiver", "argv": [],
                       "inputClosureSha256": "sha256:" + "3" * 64}
            link = {"output": "generated/test.dll", "role": "linker", "argv": [],
                    "inputClosureSha256": "sha256:" + "4" * 64}
            probe = {"repositoryInputs": [], "abiContractSha256": "sha256:" + "5" * 64,
                     "contractSha256": "sha256:" + "6" * 64}
            # 模拟第二遍依赖发生变化，确保旧收据被清除且身份头复位。
            with patch.object(identity.subprocess, "run"), patch.object(identity, "inspect", return_value=probe), \
                 patch.object(identity, "compile_actions", side_effect=[[compile_row], [changed]]), \
                 patch.object(identity, "archive_action", return_value={"action": archive}), \
                 patch.object(identity, "trace_inputs", return_value={"files": []}), \
                 patch.object(identity, "link_action", return_value=link), \
                 patch.object(identity, "tool_inventory", return_value=[]):
                with self.assertRaisesRegex(ValueError, "不一致"):
                    identity.build_identity(root, build, ninja, abi, contract, "windows-x64")
            self.assertIn("gg-apk-asm-1-pending", header.read_text(encoding="utf-8"))
            self.assertFalse((generated / "apk-assembler-build-inputs.json").exists())
            self.assertFalse((generated / "apk-assembler-link-inputs.json").exists())


if __name__ == "__main__":
    unittest.main(argv=[sys.argv[0]])
