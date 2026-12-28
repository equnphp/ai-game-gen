"""纯内存配对协议测试，绝不调用真实 CLI 或连接设备。"""
import importlib.util
from pathlib import Path
import uuid
import unittest

spec = importlib.util.spec_from_file_location("paired_dialogue", Path(__file__).with_name("paired-dialogue.py"))
pair = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pair)


class PlayableTests(unittest.TestCase):
    def setUp(self):
        api = pair.range_module()
        self.game = pair.Playable(None, {"offerId": str(uuid.uuid4())}, api)
        instructions = (pair.ROOT.parent/"src/project_dialogue/playable.txt").read_bytes().decode("utf-8")
        text = "按对话制作3D射击试玩：" + ("选择巡逻。" * 100) + "。" + instructions
        schema = pair.digest(("fps/1\n"+instructions).encode())
        self.game.kind = "range"
        self.game.grant = {"id": str(uuid.uuid4()), "project": str(uuid.uuid4()),
                           "promptHash": pair.digest((schema+"\n"+pair.digest(text.encode())).encode())}
        self.request = {"taskId": self.game.grant["id"], "project": self.game.grant["project"],
                        "start": str(uuid.uuid4()), "planHash": pair.digest(b"plan"), "userText": text}

    def test_explicit_prompt_and_project(self):
        self.assertGreater(len(self.game.verify(self.request).encode()), 1024)
        for key in ("taskId", "project", "planHash", "userText"):
            with self.subTest(key=key), self.assertRaises(pair.Refusal):
                self.game.verify(dict(self.request, **{key: str(uuid.uuid4())}))

    def test_reject_changed_game_unknown_fields_and_private_content(self):
        for text in ("跨回合", "https://example.net", "token=x", "稿" * 1500):
            request = dict(self.request, userText=self.request["userText"].replace("选择巡逻。", text))
            with self.assertRaises(pair.Refusal):
                self.game.verify(request)
        with self.assertRaises(pair.Refusal):
            self.game.verify(dict(self.request, extra=True))


if __name__ == "__main__":
    unittest.main()
