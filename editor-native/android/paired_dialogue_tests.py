"""仅使用合成正文和临时台账，不连接设备或模型。"""
import importlib.util
import tempfile
import unittest
import uuid
from pathlib import Path

spec = importlib.util.spec_from_file_location("paired_dialogue", Path(__file__).with_name("paired-dialogue.py"))
pair = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pair)


def uid(): return str(uuid.uuid4())


def sample():
    task = "任务说明".encode()
    offer = {"schema": pair.SCHEMA, "offerId": uid(), "challenge": uid(), "peerId": uid(),
             "model": pair.MODEL, "taskHash": pair.digest(task), "replySchemaHash": pair.REPLY_HASH,
             "expiresAtUnixMs": 480000}
    wire = {"schema": pair.WIRE_SCHEMA, "purpose": "authoring", "taskVersion": "dialogue/1",
            "input": "继续制作场景", "items": [{"ref": "r1", "category": "text", "kind": "user",
                   "text": "保留入口", "contentHash": pair.digest("保留入口".encode())}],
            "replyKind": "dialogue", "replySchemaHash": pair.REPLY_HASH}
    start = {"schema": pair.SCHEMA, "offerId": offer["offerId"], "challenge": offer["challenge"],
             "startRequestId": uid(), "modelCallId": uid(), "planHash": pair.digest(b"plan"),
             "payloadHash": pair.digest(pair.canonical(wire)), "taskHash": offer["taskHash"],
             "replySchemaHash": pair.REPLY_HASH, "limit": dict(pair.LIMIT), "expiresAtUnixMs": 470000, "wire": wire}
    return task, offer, start


class Protocol(unittest.TestCase):
    def test_canonical_control_unicode_and_duplicate_rejection(self):
        self.assertEqual(pair.canonical({"中": "a\n\t", "a": 1}), b'{"a":1,"\xe4\xb8\xad":"a\\u000a\\u0009"}')
        with self.assertRaises(pair.Refusal): pair.parse(b'{"x":1,"x":2}')
        with self.assertRaises(pair.Refusal): pair.parse(b'{"x":1.0}')

    def test_start_hash_scope_and_private_text(self):
        task, offer, start = sample()
        self.assertTrue(pair.validate_start(start, offer, task, 1).startswith("任务说明 "))
        start["wire"]["items"][0]["text"] = "改动"
        with self.assertRaises(pair.Refusal): pair.validate_start(start, offer, task, 1)
        task, offer, start = sample()
        start["wire"]["input"] = "token=private"
        with self.assertRaises(pair.Refusal): pair.validate_start(start, offer, task, 1)
        task, offer, start = sample()
        start["limit"]["maxCalls"] = True
        with self.assertRaises(pair.Refusal): pair.validate_start(start, offer, task, 1)
        task, offer, start = sample()
        with self.assertRaises(pair.Refusal): pair.validate_start(start, offer, task, 470000)

    def test_durable_original_request_and_conflicting_replay(self):
        _, offer, start = sample()
        with tempfile.TemporaryDirectory(prefix="gg-dialogue-mock-") as temp:
            ledger = pair.Ledger(Path(temp))
            fresh, receipt = ledger.claim(start, offer)
            self.assertTrue(fresh)
            ledger.close()
            ledger = pair.Ledger(Path(temp))
            fresh, old = ledger.claim(start, offer)
            self.assertFalse(fresh)
            self.assertEqual(old, receipt)
            changed = dict(start, payloadHash=pair.digest(b"other"))
            with self.assertRaises(pair.Refusal): ledger.claim(changed, offer)
            ledger.close()

    def test_fake_model_is_claimed_once_and_replayed_without_dispatch(self):
        task, offer, start = sample()
        raw = pair.canonical(start)
        class FakeAdb:
            def __init__(self):
                self.files = {"files/dialogue.offer": pair.canonical(offer),
                              "files/dialogue-" + offer["offerId"] + "/start.json": raw}
            def time_ms(self): return 1
            def read(self, path, cap): return self.files.get(path)
            def publish(self, path, value): self.files[path] = pair.canonical(value)
        class Events:
            def result(self, task_id, key):
                return {"proposalJson": '```json\n{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"好"}\n```',
                        "providerId": "msg_1", "inputTokens": 21, "outputTokens": 9}
        class Api:
            calls = 0
            def run_once(self, root, key, prompt):
                self.calls += 1
                self.prompt = prompt
                return Events()
        with tempfile.TemporaryDirectory(prefix="gg-dialogue-mock-") as temp:
            ledger = pair.Ledger(Path(temp)); adb = FakeAdb(); api = Api()
            first = pair.execute(ledger, adb, offer, task, start, raw, api, "mock-key")
            second = pair.execute(ledger, adb, offer, task, start, raw, api, "mock-key")
            self.assertEqual(api.calls, 1)
            self.assertEqual(first, second)
            self.assertEqual(first["status"], "succeeded")
            self.assertEqual(first["resultHash"], pair.digest(first["reply"].encode()))
            self.assertEqual(api.prompt, task.decode().strip() + " " + pair.canonical(start["wire"]).decode())
            ledger.close()

    def test_invalid_delivery_has_real_usage_and_never_replays(self):
        task, offer, start = sample()
        raw = pair.canonical(start)
        class Device:
            def time_ms(self): return 1
            def read(self, path, cap): return raw if path.endswith("start.json") else pair.canonical(offer)
            def publish(self, path, value): self.last = value.copy()
        class Client:
            calls = 0
            def run_once(self, root, key, prompt):
                self.calls += 1
                return self
            def result(self, task_id, key):
                return {"proposalJson":'{"schema":"gg-project-dialogue-reply/1","kind":"plan","text":"方案",'
                        '"stages":[{"key":"EnemyAI","title":"追击","summary":"追击玩家","dependsOn":[]}]}',
                        "providerId":"msg_bad", "inputTokens":25, "outputTokens":70}
        with tempfile.TemporaryDirectory(prefix="gg-invalid-") as temp:
            ledger = pair.Ledger(Path(temp))
            api, device = Client(), Device()
            for _ in range(2):
                receipt = pair.execute(ledger, device, offer, task, start, raw, api, "mock")
                self.assertEqual((receipt["status"], receipt["outputTokens"]), ("failed", 70))
                self.assertIsNone(receipt["reply"])
            self.assertEqual(api.calls, 1)
            ledger.close()

    def test_renew_idle_offer_after_last_read(self):
        class Device:
            def time_ms(self): return 15000
            def read(self, path, cap):
                self.last_path = path
                return self.raw
        device = Device()
        for data in [None,b"existing"]:
            device.raw = data
            self.assertEqual(pair.wait_start(device,"job",100000,float("inf"),None),data)
            self.assertEqual(device.last_path,"job/start.json")

    def test_every_prompt_example_is_a_valid_candidate(self):
        examples = [line for line in pair.TASK.read_text(encoding="utf-8").splitlines() if line.startswith("{")]
        self.assertEqual(len(examples), 3)
        for raw in examples:
            self.assertEqual(pair.reply_text(raw), raw)
        with self.assertRaises(pair.Refusal):
            pair.reply_text(examples[-1].replace("直接回答", "直接\\n回答"))

    def test_recovery_marks_claimed_call_unknown_without_dispatch(self):
        _, offer, start = sample()
        class FakeAdb:
            def __init__(self): self.saved = None
            def read(self, path, cap): return pair.canonical(start) if path.endswith("start.json") else None
            def publish(self, path, value): self.saved = value.copy()
        with tempfile.TemporaryDirectory(prefix="gg-dialogue-mock-") as temp:
            ledger = pair.Ledger(Path(temp)); ledger.save_offer(offer)
            ledger.claim(start, offer)
            adb = FakeAdb(); pair.reconcile(ledger, adb)
            self.assertEqual(adb.saved["status"], "unknown")
            self.assertEqual(ledger.lookup(start)["status"], "unknown")
            pair.reconcile(ledger, adb)
            self.assertEqual(adb.saved["status"], "unknown")
            ledger.close()

    def test_reply_schema_rejects_extra_fields_bad_choices_and_cycles(self):
        with self.assertRaises(pair.Refusal):
            pair.reply_text('{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"好","code":"x"}')
        with self.assertRaises(pair.Refusal):
            pair.reply_text('{"schema":"gg-project-dialogue-reply/1","kind":"plan","text":"方案",'
                '"stages":[{"key":"a","title":"A","summary":"一","dependsOn":["b"]},'
                '{"key":"b","title":"B","summary":"二","dependsOn":["a"]}]}')
        with self.assertRaises(pair.Refusal):
            pair.reply_text('{"schema":"gg-project-dialogue-reply/1","kind":"clarification","text":"询问",'
                '"questions":[{"key":"a","prompt":"问","reason":"因","impact":"影响",'
                '"required":true,"allowFree":false,"choices":[],"suggestedChoice":null,"blockedStages":[]}]}')


if __name__ == "__main__": unittest.main()
