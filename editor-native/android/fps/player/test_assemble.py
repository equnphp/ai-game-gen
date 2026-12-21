"""不启动手机。只验证固定快照输入边界，以及新旧运行库的准入条件。"""
from copy import deepcopy
import json
import unittest
import uuid

import assemble


def sample():
    # 仅作输入层测试，不把此夹具打入可交付游戏。
    ids = [str(uuid.uuid4()) for _ in range(4)]
    objects = []
    for i, ident in enumerate(ids[:3]):
        obj = {"id": ident, "kind": "static" if i else "character", "name": "样本",
               "transform": {"translation": [i * 2, 0, 0], "rotation": [0, 0, 0, 1], "scale": [1, 1, 1]}}
        if i:
            obj["collider"] = {"shape": "box", "size": [1, 1, 1]}
        else:
            obj["character"] = {"height": 1.8, "radius": 0.35}
        objects.append(obj)
    body = {"format": "gg-scene3d/1", "tickRate": 60, "name": "训练场", "moveSpeed": 3,
            "resources": [], "objects": objects, "gravity": [0, -9.81, 0]}
    rules = {"sceneDocumentId": ids[3], "playerObjectId": ids[0], "targetObjectIds": ids[1:3],
             "goal": "hit_all_targets", "yawCdeg": 0}
    scene = {"documentId": ids[3], "body": body, "kind": "scene3d", "schemaVersion": 1,
             "versionId": str(uuid.uuid4()), "contentHash": "sha256:" + "a" * 64, "revision": "1"}
    return {"format": "gg-fps-player/1", "snapshot": "sha256:" + "b" * 64,
            "scene": scene, "rules": rules, "locale": 0, "mode": "combat"}


class Snapshot(unittest.TestCase):
    def test_valid(self):
        level = sample()
        self.assertEqual(assemble.decode(json.dumps(level).encode()), (level, "训练场"))

    def test_rejects(self):
        level = sample()
        for path, value in [
            (("extra",), "unexpected"),
            (("snapshot",), ""),
            (("scene", "body", "resources"), ["not-a-local-resource"]),
            (("scene", "body", "objects", 0, "id"), level["rules"]["targetObjectIds"][0]),
            (("scene", "body", "objects", 1, "transform", "scale"), [1, float("nan"), 1]),
            (("rules", "sceneDocumentId"), str(uuid.uuid4())),
            (("rules", "targetObjectIds"), [level["rules"]["targetObjectIds"][0]] * 2),
            (("rules", "playerObjectId"), level["rules"]["targetObjectIds"][0]),
        ]:
            with self.subTest(path=path):
                other = deepcopy(level)
                target = other
                for field in path[:-1]:
                    target = target[field]
                target[path[-1]] = value
                with self.assertRaises(ValueError):
                    assemble.decode(json.dumps(other).encode())

    def test_limit_and_duplicate(self):
        for raw in (b" " * (assemble.LIMIT + 1), b'{"format":"x","format":"y"}'):
            with self.assertRaises(ValueError):
                assemble.decode(raw)


if __name__ == "__main__":
    unittest.main()
