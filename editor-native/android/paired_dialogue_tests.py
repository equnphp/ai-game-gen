"""仅使用合成正文和临时台账，不连接设备或模型。"""
import importlib.util
import io
import tempfile
import threading
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

spec = importlib.util.spec_from_file_location("paired_dialogue", Path(__file__).with_name("paired-dialogue.py"))
pair = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pair)


def uid(): return str(uuid.uuid4())


def fake_runner(root, key, prompt, api, progress):
    return api.run_once(root, key, prompt)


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


class StreamProtocol(unittest.TestCase):
    """走正式事件校验器；内存模拟消息，不启动模型或代理。"""
    key = "only-for-test"
    prefix = '{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"'

    def setUp(self):
        self.api = pair.range_module()
        self.live = pair.LiveReply(self.api, "ses_local")
        self.info(role="user", id="msg_user")
        self.assistant = dict(role="assistant", id="msg_reply", parentID="msg_user",
                              providerID=self.api.PROVIDER, modelID=self.api.MODEL)
        self.info(**self.assistant)
        self.part("step-start", "start")

    def info(self, **fields):
        self.live.accept({"type": "message.updated",
                          "properties": {"info": dict(sessionID=self.live.session, **fields)}})

    def part(self, kind, name, **body):
        self.live.accept({"type": "message.part.updated", "properties": {"part": dict(
            id="prt_"+name, sessionID=self.live.session, messageID="msg_reply", type=kind, **body)}})

    def append(self, value, message="msg_reply"):
        self.live.accept({"type":"message.part.delta","properties":{
            "sessionID": self.live.session, "messageID":message,
            "partID":"prt_text","field":"text","delta":value}})

    def test_stream_requires_matching_terminal_and_usage(self):
        self.part("reasoning", "hidden", text="私有推理")
        self.assertEqual(self.live.text, "")
        self.part("text", "text")
        self.append(self.prefix+"继续")
        self.assertEqual(pair.live_body(self.live.text, self.key), "继续")
        self.append('讨论。"}')
        raw = self.prefix+'继续讨论。"}'
        self.part("text", "text", time={"end":5}, text=raw)
        self.assertIsNone(self.live.events.finish)
        self.part("step-finish", "end", reason="stop", tokens={
            "input":11, "output":17, "cache":{"read":5,"write":0}})
        result = self.live.events.result("task", self.key)
        self.assertEqual(result["proposalJson"],raw)
        self.assertEqual((self.live.pieces,result["inputTokens"],result["outputTokens"]),(2,16,17))

    def test_partial_escape_and_key_never_leak(self):
        self.assertEqual(pair.live_body(self.prefix+r"动作\u4e", self.key),"动作")
        self.assertEqual(pair.live_body(self.prefix+r"动作\u4e2d", self.key),"动作中")
        for n in range(1,len(self.key)+1):
            self.assertEqual(pair.live_body(self.prefix+"正文"+self.key[:n], self.key),"")
        self.assertEqual(pair.live_body('{"reasoning":"私有内容"}', self.key),"")

    def test_mismatched_body_or_delta_is_not_a_delivery(self):
        self.part("text","text")
        with self.assertRaises(pair.Refusal): self.append("x","msg_other")
        self.append("第一段")
        with self.assertRaises(pair.Refusal):
            self.part("text","text",time={"end":1},text="其他内容")
        self.assertIsNone(self.live.events.finish)

    def test_retry_unbound_assistant_and_tools_rejected(self):
        with self.assertRaises(pair.Refusal): self.info(**dict(self.assistant,parentID="msg_other"))
        with self.assertRaises(pair.Refusal): self.part("tool","tool")
        with self.assertRaises(pair.Refusal):
            self.live.accept({"type":"session.status","properties":{"status":{"type":"retry"}}})

    def test_batch_preserves_129th_event_and_does_not_resubmit(self):
        # 正文跨过两个整批的边界。真实收尾事件必须原样到达校验器。
        raw = self.prefix+"走"*310+'"}'
        data = []
        with patch.object(self.live, "accept", data.append):
            self.info(role="user", id="msg_user")
            self.info(**self.assistant)
            self.part("step-start","start")
            self.part("text","text")
            for c in raw: self.append(c)
            self.part("text","text",time={"end":10},text=raw)
            self.part("step-finish","end",reason="stop",tokens={
                "input":22,"output":321,"cache":{"read":0,"write":0}})
        class FakeServer:
            def __init__(self, *args): pass
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def session(self): return "ses_local"
            def submit(self, *args): calls.append(args)
            def next_event(self, timeout): return data.pop(0)
        class Progress:
            def stop_requested(self): return False
            def send(self, *args): published.append(args)
        published, calls = [], []
        with patch.object(pair.importlib.util, "spec_from_file_location") as spec:
            spec.return_value.loader.exec_module.side_effect = lambda module: setattr(module,"Server",FakeServer)
            with patch.object(pair.importlib.util, "module_from_spec",return_value=type("Bridge",(),{})):
                out = pair.run_streamed(None,self.key,"继续",self.api,Progress())
        self.assertEqual(out.text, raw)
        self.assertFalse(data)
        self.assertEqual(len(calls), 1)
        self.assertIn(len(published), (1,2))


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
            def read(self, path, cap, timeout=12): return self.files.get(path)
            def publish(self, path, value, timeout=12): self.files[path] = pair.canonical(value)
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
            first = pair.execute(ledger, adb, offer, task, start, raw, api, "mock-key", fake_runner)
            second = pair.execute(ledger, adb, offer, task, start, raw, api, "mock-key", fake_runner)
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
            def read(self, path, cap, timeout=12): return raw if path.endswith("start.json") else pair.canonical(offer)
            def publish(self, path, value, timeout=12): self.last = value.copy()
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
                receipt = pair.execute(ledger, device, offer, task, start, raw, api, "mock", fake_runner)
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

    def test_progress_and_stop_are_bound_to_exact_original(self):
        _, offer, start = sample()
        with tempfile.TemporaryDirectory(prefix="gg-progress-mock-") as temp:
            ledger = pair.Ledger(Path(temp)); _, receipt = ledger.claim(start, offer)
            class Device:
                raw = None
                rows = []
                def read(self, path, cap, timeout=12): return self.raw
                def publish(self, path, value, timeout=12): self.rows.append(value.copy())
            device = Device(); progress = pair.Progress(device, receipt)
            progress.send("running"); progress.send("streaming", "公开正文")
            self.assertEqual([row["seq"] for row in device.rows], [1, 2])
            self.assertEqual(set(device.rows[0]), {"schema", "offerId", "challenge", "peerId", "startRequestId",
                "modelCallId", "planHash", "payloadHash", "taskId", "seq", "phase", "text"})
            stop = {k: receipt[k] for k in ("offerId", "challenge", "peerId", "startRequestId", "modelCallId", "planHash", "payloadHash")}
            stop.update(schema="gg-project-dialogue-stop/1", stopId=uid())
            device.raw = pair.canonical(dict(stop, challenge=uid()))
            self.assertFalse(progress.stop_requested())
            device.raw = pair.canonical(dict(stop, extra=True))
            self.assertFalse(progress.stop_requested())
            device.raw = pair.canonical(stop)
            self.assertTrue(progress.stop_requested())
            ledger.close()

    def test_stop_terminates_only_the_owned_mock_process(self):
        done = threading.Event()
        class Pipe:
            def readline(self, cap):
                done.wait(2)
                return b""
        class Process:
            def __init__(self, *args, **kwargs):
                self.stdin = io.BytesIO(); self.stdout = Pipe(); self.stderr = Pipe()
                self.code = None; self.kills = 0
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def poll(self): return self.code
            def kill(self): self.kills += 1; self.code = 1; done.set()
            def wait(self, timeout=None): return self.code
        class Events:
            finish = None
        class Api:
            CLI = "mock-cli"; MODEL_ID = pair.MODEL; TITLE = "mock"; AUTH_ENV = "MOCK_KEY"; RUN_TIMEOUT = 2
            @staticmethod
            def isolated_environment(root, key): return {}
        Api.Events = Events
        class Control:
            checks = 0
            phases = []
            def stop_requested(self): self.checks += 1; return self.checks >= 2
            def send(self, phase, text=""): self.phases.append(phase)
        created = []
        def spawn(*args, **kwargs):
            process = Process(*args, **kwargs); created.append(process); return process
        with tempfile.TemporaryDirectory(prefix="gg-stop-mock-") as temp:
            with patch.object(pair.subprocess, "Popen", spawn):
                with self.assertRaises(pair.Cancelled):
                    pair.run_dialogue_cli(Path(temp), "mock", "hello", Api(), Control())
        self.assertEqual(created[0].kills, 1)

    def test_cancelled_receipt_is_durable_and_never_reissued(self):
        task, offer, start = sample(); raw = pair.canonical(start)
        class Device:
            def time_ms(self): return 1
            def read(self, path, cap, timeout=12):
                return raw if path.endswith("start.json") else pair.canonical(offer)
            def publish(self, path, value, timeout=12): pass
        class Api: calls = 0
        def runner(root, key, prompt, api, progress):
            api.calls += 1
            progress.send("stopping")
            raise pair.Cancelled()
        with tempfile.TemporaryDirectory(prefix="gg-cancel-mock-") as temp:
            ledger = pair.Ledger(Path(temp)); api = Api(); device = Device()
            first = pair.execute(ledger, device, offer, task, start, raw, api, "mock", runner)
            second = pair.execute(ledger, device, offer, task, start, raw, api, "mock", runner)
            self.assertEqual(first, second)
            self.assertEqual((first["status"], api.calls), ("cancelled", 1))
            self.assertIsNone(first["resultHash"])
            ledger.close()

    def test_terminal_already_in_pipe_wins_over_local_stop(self):
        done = threading.Event()
        class Pipe:
            def __init__(self, contents=b""): self.buf = io.BytesIO(contents)
            def readline(self, cap): done.wait(2); return self.buf.readline(cap)
        class Process:
            def __init__(self, *args, **kwargs):
                self.stdin = io.BytesIO(); self.stdout = Pipe(b"start\ntext\nfinish\n"); self.stderr = Pipe()
                self.code = None
            def __enter__(self): return self
            def __exit__(self, *args): pass
            def poll(self): return self.code
            def kill(self): self.code = 1; done.set()
            def wait(self, timeout=None): return self.code
        class Events:
            def __init__(self): self.finish=None; self.text=None; self.parts=set()
            def accept(self, line):
                self.parts.add(line)
                if line == b"text\n": self.text = '{"schema":"gg-project-dialogue-reply/1","kind":"discussion","text":"好"}'
                if line == b"finish\n": self.finish = {"reason":"stop"}
        class Api:
            CLI="mock"; MODEL_ID=pair.MODEL; TITLE="mock"; AUTH_ENV="MOCK_KEY"; RUN_TIMEOUT=2
            @staticmethod
            def isolated_environment(root, key): return {}
        Api.Events = Events
        class Control:
            checks=0
            def stop_requested(self): self.checks+=1; return self.checks>=2
            def send(self, phase, text=""): pass
        with tempfile.TemporaryDirectory(prefix="gg-terminal-mock-") as temp:
            with patch.object(pair.subprocess, "Popen", Process):
                result = pair.run_dialogue_cli(Path(temp), "mock", "hello", Api(), Control())
        self.assertIsNotNone(result.finish)


if __name__ == "__main__": unittest.main()
