"""不启动手机。只验证固定快照输入边界，以及新旧运行库的准入条件。"""
from copy import deepcopy
import copy
import hashlib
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


class WorldSnapshot(unittest.TestCase):
    def fixture(self):
        return {"format": "gg-world-player/1", "mode": "explore", "snapshot": "sha256:" + "a" * 64,
                "locale": 6, "world": {"name": "探索世界", "seed": 4294967295, "radius": 512, "goal": 128, "view": "3d"},
                "contentHash": "sha256:" + "b" * 64}

    def test_world_valid_and_legacy_still_valid(self):
        world, raw = canonical_world(self.fixture())
        self.assertEqual(assemble.decode(raw), (world, "探索世界"))
        for view in ("2d", "2.5d", "3d"):
            world["world"]["view"] = view
            world, raw = canonical_world(world)
            self.assertEqual(assemble.decode(raw)[0]["world"]["view"], view)
        del world["world"]["view"]
        with self.assertRaises(ValueError): assemble.decode(json.dumps(world).encode())
        legacy = sample()
        self.assertEqual(assemble.decode(json.dumps(legacy).encode()), (legacy, "训练场"))

    def test_world_rejects_invalid_bounds_and_extra_fields(self):
        for path, value in ((('world', 'seed'), True), (('world', 'seed'), 4294967296),
                            (('world', 'radius'), 15), (('world', 'goal'), 129),
                            (('world', 'name'), ''), (('world', 'name'), 'x' * 81),
                            (('locale',), 7), (('contentHash',), 'sha256:' + 'A' * 64),
                            (('mode',), 'combat'), (('world', 'view'), '4d'), (('world', 'path'), '/private'), (('scene',), {})):
            with self.subTest(path=path):
                item, _ = canonical_world(self.fixture())
                node = item
                for key in path[:-1]: node = node[key]
                node[path[-1]] = value
                if path != ("contentHash",):
                    item, _ = canonical_world(item)
                raw = json.dumps(item, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
                with self.assertRaises(ValueError): assemble.decode(raw)
        _, raw = canonical_world(self.fixture())
        with self.assertRaises(ValueError): assemble.decode(raw + b' ' * (4097 - len(raw)))
        with self.assertRaises(ValueError):
            assemble.decode(raw.replace(b'"mode":"explore"', b'"mode":"explore","mode":"explore"'))
        # 即便 JSON 规范，两个摘要各自错误也必须被拒绝。
        world, _ = canonical_world(self.fixture())
        for field in ("snapshot", "contentHash"):
            broken = copy.deepcopy(world)
            broken[field] = "sha256:" + "0" * 64
            data = json.dumps(broken, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode()
            with self.assertRaises(ValueError): assemble.decode(data)
        with self.assertRaises(ValueError): assemble.decode(raw + b"\n")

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
