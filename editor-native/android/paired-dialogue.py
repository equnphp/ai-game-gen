"""受信电脑端配对；每个原请求最多启动一次固定版官方 CLI。"""
import argparse
import hashlib
import importlib.util
import json
import os
import re
import sqlite3
import subprocess
import sys
import tempfile
import time
import uuid
from pathlib import Path

ROOT = Path(__file__).resolve().parent
TASK = ROOT.parent / "src/project_dialogue/task.txt"
SCHEMA = "gg-project-dialogue-pair/1"
WIRE_SCHEMA = "gg-project-dialogue-input/1"
REPLY_HASH = "sha256:0bd506683eef19d5f991ca70b4f5ae978c7c5e505bb9c4f9988228c7bf391418"
MODEL = "zhipuai-coding-plan/glm-5.3-flash"
LIMIT = {"maxCalls": 1, "maxInputTokens": 32768, "maxOutputTokens": 512,
         "timeoutMs": 95000, "billingMode": "coding_plan", "maxExtraChargeMinor": 0, "currency": None}
START_KEYS = {"schema", "offerId", "challenge", "startRequestId", "modelCallId", "planHash", "payloadHash",
              "taskHash", "replySchemaHash", "limit", "expiresAtUnixMs", "wire"}
OFFER_KEYS = {"schema", "offerId", "challenge", "peerId", "model", "taskHash", "replySchemaHash", "expiresAtUnixMs"}


class Refusal(Exception):
    pass


def require(ok, code):
    if not ok:
        raise Refusal(code)


def digest(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def _string(value):
    # 控制字符固定编码为小写 u00xx，不能使用 JSON 的短转义。
    return '"' + ''.join('\\"' if c == '"' else '\\\\' if c == '\\' else
                         f"\\u{ord(c):04x}" if ord(c) < 32 else c for c in value) + '"'


def canonical(value, depth=0):
    require(depth <= 32, "DEPTH_LIMIT")
    if value is None: return b"null"
    if value is True: return b"true"
    if value is False: return b"false"
    if type(value) is int: return str(value).encode("ascii")
    if type(value) is str:
        require("\0" not in value and not any(0xd800 <= ord(c) <= 0xdfff for c in value), "INVALID_TEXT")
        return _string(value).encode("utf-8")
    if type(value) is list:
        return b"[" + b",".join(canonical(x, depth + 1) for x in value) + b"]"
    require(type(value) is dict and all(type(k) is str for k in value), "INVALID_OBJECT")
    try:
        keys = sorted(value, key=lambda k: k.encode("utf-8"))
        return b"{" + b",".join(canonical(k, depth + 1) + b":" + canonical(value[k], depth + 1) for k in keys) + b"}"
    except UnicodeError:
        raise Refusal("INVALID_TEXT") from None


def _pairs(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "DUPLICATE_FIELD")
        result[key] = value
    return result


def parse(raw, max_bytes=65536):
    require(type(raw) is bytes and 0 < len(raw) <= max_bytes, "INPUT_SIZE")
    def invalid(_): raise Refusal("INVALID_NUMBER")
    try:
        value = json.loads(raw.decode("utf-8"), object_pairs_hook=_pairs, parse_float=invalid, parse_constant=invalid)
        canonical(value)
        return value
    except (UnicodeError, ValueError, RecursionError):
        raise Refusal("INVALID_JSON") from None


def ident(value):
    try:
        parsed = uuid.UUID(value)
        return str(parsed) == value and parsed.version == 4 and parsed.variant == uuid.RFC_4122
    except (ValueError, AttributeError, TypeError):
        return False


def hash_string(value):
    return type(value) is str and re.fullmatch(r"sha256:[0-9a-f]{64}", value) is not None


def safe_text(value):
    require(type(value) is str and bool(value.strip()) and "\0" not in value, "INVALID_TEXT")
    # 不把疑似私有地址、凭据或本地路径写入日志或远端请求。
    require(not re.search(r"(?i)(?:https?://|file://|[a-z]:[\\/]|(?:^|\s)/(?:home|data|sdcard|storage)/|"
                          r"\b(?:api[_-]?key|authorization|bearer|password|secret|token)\s*[:=]|"
                          r"\{(?:file|env):|\blocalhost\b|\b127\.0\.|\b192\.168\.|\b10\.0\.|\bsk-)", value), "PRIVATE_INPUT")


def validate_start(start, offer, task_bytes, now_ms):
    require(type(start) is dict and set(start) == START_KEYS and type(offer) is dict and set(offer) == OFFER_KEYS,
            "INVALID_START")
    require(offer["schema"] == start["schema"] == SCHEMA and offer["model"] == MODEL, "SOURCE_MISMATCH")
    for key in ("offerId", "challenge"):
        require(ident(offer[key]) and start[key] == offer[key], "SOURCE_MISMATCH")
    require(ident(offer["peerId"]) and ident(start["startRequestId"]) and ident(start["modelCallId"]), "INVALID_ID")
    require(type(now_ms) is int and type(start["expiresAtUnixMs"]) is int
            and type(offer["expiresAtUnixMs"]) is int and now_ms < start["expiresAtUnixMs"]
            and start["expiresAtUnixMs"] <= offer["expiresAtUnixMs"], "EXPIRED")
    require(start["taskHash"] == offer["taskHash"] == digest(task_bytes)
            and start["replySchemaHash"] == offer["replySchemaHash"] == REPLY_HASH, "TASK_MISMATCH")
    require(hash_string(start["planHash"]) and hash_string(start["payloadHash"]), "INVALID_HASH")
    require(type(start["limit"]) is dict and canonical(start["limit"]) == canonical(LIMIT), "LIMIT_MISMATCH")
    w = start["wire"]
    require(type(w) is dict and set(w) == {"schema", "purpose", "taskVersion", "input", "items", "replyKind", "replySchemaHash"}
            and w["schema"] == WIRE_SCHEMA and w["purpose"] == "authoring" and w["taskVersion"] == "dialogue/1"
            and w["replyKind"] == "dialogue" and w["replySchemaHash"] == REPLY_HASH, "WIRE_MISMATCH")
    safe_text(w["input"])
    require(type(w["items"]) is list, "WIRE_MISMATCH")
    for index, item in enumerate(w["items"], 1):
        require(type(item) is dict and set(item) == {"ref", "category", "kind", "text", "contentHash"}
                and item["ref"] == f"r{index}" and item["category"] == "text"
                and item["kind"] in ("user", "assistant", "question", "answer"), "WIRE_MISMATCH")
        safe_text(item["text"])
        require(item["contentHash"] == digest(item["text"].encode("utf-8")), "CONTENT_MISMATCH")
    payload = canonical(w)
    require(len(payload) <= 65536 and digest(payload) == start["payloadHash"], "PAYLOAD_MISMATCH")
    try:
        prompt = task_bytes.decode("utf-8").strip() + " " + payload.decode("utf-8")
    except UnicodeError:
        raise Refusal("INVALID_TASK") from None
    # 按字节保守预留固定指令和模型协议空间；来源 tokenizer 仍须单独核验。
    require(len(prompt.encode("utf-8")) <= 28000, "INPUT_BUDGET_UNVERIFIED")
    return prompt


class Ledger:
    def __init__(self, directory):
        directory.mkdir(parents=True, exist_ok=True)
        self.db = sqlite3.connect(str(directory / "dialogue-ledger.sqlite3"), timeout=5, isolation_level=None)
        self.db.execute("PRAGMA journal_mode=WAL")
        self.db.execute("PRAGMA synchronous=FULL")
        self.db.execute("CREATE TABLE IF NOT EXISTS calls (request TEXT PRIMARY KEY, call_id TEXT UNIQUE NOT NULL, "
                        "request_hash TEXT NOT NULL, receipt BLOB NOT NULL)")
        self.db.execute("CREATE TABLE IF NOT EXISTS metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL)")
        self.db.execute("CREATE TABLE IF NOT EXISTS offers (id TEXT PRIMARY KEY, body BLOB NOT NULL)")

    def peer(self):
        self.db.execute("INSERT OR IGNORE INTO metadata VALUES('peer',?)", (str(uuid.uuid4()),))
        value = self.db.execute("SELECT value FROM metadata WHERE key='peer'").fetchone()[0]
        require(ident(value), "LEDGER_CORRUPT")
        return value

    def save_offer(self, offer):
        self.db.execute("INSERT INTO offers VALUES(?,?)", (offer["offerId"], canonical(offer)))

    def offers(self):
        return [parse(row[0], 4096) for row in self.db.execute("SELECT body FROM offers ORDER BY rowid")]

    def lookup(self, start):
        require(type(start) is dict and ident(start.get("startRequestId")), "INVALID_START")
        row = self.db.execute("SELECT request_hash,receipt FROM calls WHERE request=?", (start["startRequestId"],)).fetchone()
        if row is None: return None
        require(row[0] == digest(canonical(start)), "IDEMPOTENCY_CONFLICT")
        return parse(row[1], 262144)

    def finish(self, receipt):
        require(receipt["status"] in ("succeeded", "failed", "unknown"), "INVALID_RECEIPT")
        self.db.execute("BEGIN IMMEDIATE")
        try:
            row = self.db.execute("SELECT receipt FROM calls WHERE request=?", (receipt["startRequestId"],)).fetchone()
            require(row is not None and parse(row[0], 262144)["status"] == "accepted", "INVALID_RECEIPT")
            self.db.execute("UPDATE calls SET receipt=? WHERE request=?", (canonical(receipt), receipt["startRequestId"]))
            self.db.execute("COMMIT")
        except BaseException:
            self.db.execute("ROLLBACK")
            raise

    def claim(self, start, offer):
        fingerprint = digest(canonical(start))
        self.db.execute("BEGIN IMMEDIATE")
        try:
            row = self.db.execute("SELECT request,request_hash,receipt FROM calls WHERE request=? OR call_id=?",
                                  (start["startRequestId"], start["modelCallId"])).fetchall()
            if row:
                require(len(row) == 1 and row[0][0] == start["startRequestId"] and row[0][1] == fingerprint,
                        "IDEMPOTENCY_CONFLICT")
                self.db.execute("COMMIT")
                return False, parse(row[0][2], 262144)
            receipt = {"schema": SCHEMA, "offerId": offer["offerId"], "challenge": offer["challenge"],
                       "peerId": offer["peerId"], "startRequestId": start["startRequestId"],
                       "modelCallId": start["modelCallId"], "planHash": start["planHash"],
                       "payloadHash": start["payloadHash"], "taskId": str(uuid.uuid4()), "status": "accepted",
                       "providerId": None, "inputTokens": None, "outputTokens": None, "reply": None, "resultHash": None}
            self.db.execute("INSERT INTO calls VALUES(?,?,?,?)", (start["startRequestId"], start["modelCallId"],
                            fingerprint, canonical(receipt)))
            self.db.execute("COMMIT")
            return True, receipt
        except BaseException:
            self.db.execute("ROLLBACK")
            raise

    def close(self): self.db.close()


def range_module():
    spec = importlib.util.spec_from_file_location("gg_paired_range", ROOT / "paired-range.py")
    require(spec is not None and spec.loader is not None, "CLI_CONFIG_MISSING")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def verify_cli(range_api):
    # 固定可执行文件与单一 Coding Plan 出口；不能由失败回退其他供应商。
    require(os.name == "nt" and range_api.MODEL_ID == MODEL and range_api.CLI.is_file(), "CLI_MISSING")
    with range_api.CLI.open("rb") as source:
        require(hashlib.file_digest(source, "sha256").hexdigest() == range_api.CLI_SHA256, "CLI_CHANGED")


def verify_provider(range_api, config, confirm_512=False):
    verify_cli(range_api)
    settings = range_api.read(config, 32768)
    # 旧配置可在命令行明确确认本协议的单轮上限。只在内存中使用，不落临时密钥文件。
    require(type(settings.get("maxOutputTokens")) is int and
            (settings["maxOutputTokens"] == 512 or confirm_512 and settings["maxOutputTokens"] == 128),
            "INVALID_GRANT")
    key = range_api.coding_key(config)
    require(settings == range_api.read(config, 32768), "SOURCE_CHANGED")
    return key, digest(canonical(settings))


def reply_text(raw):
    require(type(raw) is str and len(raw.encode("utf-8")) <= 262144, "INVALID_REPLY")
    text = raw.strip()
    if text.startswith("```"):
        match = re.fullmatch(r"```(?:json)?[ \t]*\r?\n([\s\S]*?)\r?\n```", text, re.IGNORECASE)
        require(match is not None, "INVALID_REPLY")
        text = match.group(1).strip()
    value = parse(text.encode("utf-8"), 262144)
    require(type(value) is dict and value.get("schema") == "gg-project-dialogue-reply/1"
            and value.get("kind") in ("discussion", "clarification", "plan"), "INVALID_REPLY")
    kind = value["kind"]
    require(set(value) == ({"schema", "kind", "text"} | ({"questions"} if kind == "clarification" else
            {"stages"} if kind == "plan" else set())), "INVALID_REPLY")
    def visible(v, size):
        require(type(v) is str and 0 < len(v) <= size and v.strip()
                and not any(ord(c) < 32 or 127 <= ord(c) <= 159 for c in v), "INVALID_REPLY")
        safe_text(v)
    def key(v):
        require(type(v) is str and re.fullmatch(r"[a-z][a-z0-9_-]{0,31}", v) is not None, "INVALID_REPLY")
    visible(value["text"], 2048)
    if kind == "clarification":
        questions = value["questions"]
        require(type(questions) is list and 1 <= len(questions) <= 4, "INVALID_REPLY")
        keys = set()
        for q in questions:
            require(type(q) is dict and set(q) == {"key", "prompt", "reason", "impact", "required", "allowFree",
                    "choices", "suggestedChoice", "blockedStages"}, "INVALID_REPLY")
            key(q["key"]); require(q["key"] not in keys, "INVALID_REPLY"); keys.add(q["key"])
            for field, limit in (("prompt", 384), ("reason", 256), ("impact", 256)): visible(q[field], limit)
            require(type(q["required"]) is bool and type(q["allowFree"]) is bool and type(q["choices"]) is list
                    and len(q["choices"]) <= 6 and (q["allowFree"] or q["choices"]), "INVALID_REPLY")
            choices = set()
            for choice in q["choices"]:
                require(type(choice) is dict and set(choice) == {"key", "label"}, "INVALID_REPLY")
                key(choice["key"]); require(choice["key"] not in choices, "INVALID_REPLY")
                choices.add(choice["key"]); visible(choice["label"], 96)
            require(q["suggestedChoice"] is None or
                    type(q["suggestedChoice"]) is str and q["suggestedChoice"] in choices, "INVALID_REPLY")
            # 当前协议回复没有与问题关联的已知阶段列表，不能凭模型生成无依据的阶段引用。
            require(type(q["blockedStages"]) is list and not q["blockedStages"], "INVALID_REPLY")
    if kind == "plan":
        stages = value["stages"]
        require(type(stages) is list and 1 <= len(stages) <= 8, "INVALID_REPLY")
        graph = {}
        for stage in stages:
            require(type(stage) is dict and set(stage) == {"key", "title", "summary", "dependsOn"}, "INVALID_REPLY")
            key(stage["key"]); require(stage["key"] not in graph, "INVALID_REPLY")
            visible(stage["title"], 96); visible(stage["summary"], 384)
            deps = stage["dependsOn"]
            require(type(deps) is list and len(deps) <= 8, "INVALID_REPLY")
            for dep in deps: key(dep)
            require(len(set(deps)) == len(deps), "INVALID_REPLY")
            graph[stage["key"]] = deps
        done = set()
        active = set()
        def visit(node):
            require(node in graph and node not in active, "INVALID_REPLY")
            if node in done: return
            active.add(node)
            for dep in graph[node]: visit(dep)
            active.remove(node); done.add(node)
        for node in graph: visit(node)
    return text


class Adb:
    def __init__(self, adb, serial):
        self.base = [str(adb), "-s", serial]
        self.serial = serial

    def call(self, *args, data=None, optional=False):
        result = subprocess.run(self.base + list(args), input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                timeout=12, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        if result.returncode and optional: return None
        require(result.returncode == 0, "ADB_FAILED")
        return result.stdout

    def private(self, *args, **kwargs):
        return self.call("shell", "-T", "run-as", "com.aimeta.gamegen", *args, **kwargs)

    def read(self, path, cap):
        data = self.private("head", "-c", str(cap + 1), path, optional=True)
        if data is None or data == b"": return None
        require(len(data) <= cap, "INPUT_SIZE")
        return data

    def publish(self, path, value):
        temp = path + "." + uuid.uuid4().hex + ".tmp"
        self.private("tee", temp, data=canonical(value))
        self.private("chmod", "600", temp)
        self.private("mv", temp, path)

    def time_ms(self):
        result = self.call("shell", "date", "+%s").decode("ascii").strip()
        require(result.isdecimal(), "DEVICE_CLOCK")
        return int(result) * 1000


def reconcile(ledger, adb):
    # 仅重送已入账回执；已认领且无终态的旧调用不重试。
    for offer in ledger.offers():
        path = "files/dialogue-" + offer["offerId"]
        raw = adb.read(path + "/start.json", 65536)
        if not raw: continue
        start = parse(raw)
        receipt = ledger.lookup(start)
        if receipt is None: continue
        if receipt["status"] == "accepted":
            receipt["status"] = "unknown"
            ledger.finish(receipt)
        adb.publish(path + "/receipt.json", receipt)


def execute(ledger, adb, offer, task, start, raw, api, key):
    prompt = validate_start(start, offer, task, adb.time_ms())
    require(start["expiresAtUnixMs"] - adb.time_ms() >= 82000, "EXPIRED")
    job = "files/dialogue-" + offer["offerId"]
    require(adb.read("files/dialogue.offer", 4096) == canonical(offer)
            and adb.read(job + "/start.json", 65536) == raw, "SCOPE_CHANGED")
    fresh, receipt = ledger.claim(start, offer)
    if not fresh:
        adb.publish(job + "/receipt.json", receipt)
        return receipt
    # 原号 durable 后先回受理凭据；任何后续 I/O 失败都不重复发起。
    adb.publish(job + "/receipt.json", receipt)
    try:
        require(adb.read("files/dialogue.offer", 4096) == canonical(offer)
                and adb.read(job + "/start.json", 65536) == raw
                and adb.time_ms() < start["expiresAtUnixMs"], "SCOPE_CHANGED")
    except (Refusal, OSError, subprocess.SubprocessError):
        receipt["status"] = "failed"
        ledger.finish(receipt)
        adb.publish(job + "/receipt.json", receipt)
        return receipt
    step = "client"
    try:
        with tempfile.TemporaryDirectory(prefix="gg-dialogue-cli-") as tmp:
            events = api.run_once(Path(tmp), key, prompt)
            step = "usage"
            result = events.result(receipt["taskId"], key)
            step = "cleanup"
        step = "reply"
        # 来源已完成且用量明确，即使交付格式不合规，也必须结算原请求并允许用户另行决定。
        receipt.update(providerId=result["providerId"], inputTokens=result["inputTokens"],
                       outputTokens=result["outputTokens"])
        try:
            reply = reply_text(result["proposalJson"])
        except Refusal as exc:
            receipt["status"] = "failed"
            raw_text = result["proposalJson"].strip()
            # 仅报告预定义字段的存在性，不能把模型创建的键、消息、路径或凭据写进诊断。
            flags = tuple(k for k in ("schema", "kind", "text", "questions", "stages", "clarification",
                                      "plan", "discussion", "gg-project-dialogue-reply/1", "suggestedChoice",
                                      "blockedStages", "allowFree", "dependsOn") if '"'+k+'"' in raw_text)
            trace = exc.__traceback__
            while trace.tb_next and trace.tb_next.tb_next:
                trace = trace.tb_next
            print("DIALOGUE_INVALID", str(exc), trace.tb_lineno, len(raw_text), flags, flush=True)
        else:
            receipt.update(status="succeeded", reply=reply, resultHash=digest(reply.encode("utf-8")))
    except Exception as exc:
        # 不输出提示词、异常原文、路径、密钥或未核验正文。CLI 可能已被受理，不能自动重试。
        code = str(exc) if isinstance(exc, (Refusal, getattr(api, "Refusal", Refusal))) else type(exc).__name__
        if not re.fullmatch(r"[A-Za-z_]{1,64}", code): code = "REJECTED"
        print("DIALOGUE_DIAGNOSTIC", step, code, flush=True)
        receipt["status"] = "unknown"
    ledger.finish(receipt)
    adb.publish(job + "/receipt.json", receipt)
    return receipt


def wait_start(adb, job, expires, deadline, stop):
    # 端上进入最后 95 秒后已拒绝生成新授权，85 秒后不能再发布。
    # 留出发布窗口，先读旧号再更换空闲邀请。换代不占用模型次数。
    while True:
        now = adb.time_ms()
        raw = adb.read(job + "/start.json", 65536)
        if raw:
            return raw
        if now >= expires - 85000 or time.monotonic() >= deadline or stop.exists():
            return None
        time.sleep(0.5)


def main():
    p = argparse.ArgumentParser(description="GameGen 连续对话配对端")
    p.add_argument("--adb", type=Path, required=True)
    p.add_argument("--serial", required=True)
    p.add_argument("--config", type=Path, required=True)
    p.add_argument("--ledger", type=Path, required=True)
    p.add_argument("--turns", type=int, required=True)
    p.add_argument("--confirm-512", action="store_true",
                   help="明确允许原 128 配置在本次配对时使用每轮最多 512 个输出 token")
    p.add_argument("--wait-seconds", type=int, default=900)
    args = p.parse_args()
    require(args.turns >= 1 and 1 <= args.wait_seconds <= 3600
            and re.fullmatch(r"[A-Za-z0-9._:-]{1,128}", args.serial) is not None, "INVALID_ARGUMENT")
    require(args.adb.is_absolute() and args.config.is_absolute() and args.ledger.is_absolute(), "ABSOLUTE_PATH_REQUIRED")
    require(TASK.is_file() and args.adb.is_file(), "TOOLS_MISSING")
    task = TASK.read_bytes()
    require(0 < len(task) <= 16384, "INVALID_TASK")
    task.decode("utf-8")
    api = range_module()
    key, source_hash = verify_provider(api, args.config, args.confirm_512)
    adb = Adb(args.adb, args.serial)
    require(adb.call("get-serialno").decode("ascii").strip() == args.serial, "WRONG_DEVICE")
    args.ledger.mkdir(parents=True, exist_ok=True)
    # 单写者占用持久目录；不同进程不得同时处理同一设备上的新授权。
    import msvcrt
    with (args.ledger / "dialogue.lock").open("a+b") as lock:
        lock.seek(0, 2)
        if lock.tell() == 0: lock.write(b"0"); lock.flush()
        lock.seek(0)
        try:
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        except OSError:
            raise Refusal("LEDGER_BUSY") from None
        ledger = Ledger(args.ledger)
        try:
            peer = ledger.peer()
            reconcile(ledger, adb)
            for _ in range(args.turns):
                deadline = time.monotonic() + args.wait_seconds
                completed = False
                while time.monotonic() < deadline and not completed:
                    now = adb.time_ms()
                    old = adb.read("files/dialogue.offer", 4096)
                    if old:
                        old_offer = parse(old, 4096)
                        require(type(old_offer) is dict and type(old_offer.get("expiresAtUnixMs")) is int
                                and old_offer["expiresAtUnixMs"] <= now, "OFFER_BUSY")
                    offer = {"schema": SCHEMA, "offerId": str(uuid.uuid4()), "challenge": str(uuid.uuid4()),
                             "peerId": peer, "model": MODEL, "taskHash": digest(task), "replySchemaHash": REPLY_HASH,
                             "expiresAtUnixMs": now + 480000}
                    ledger.save_offer(offer)
                    adb.publish("files/dialogue.offer", offer)
                    print("DIALOGUE_OFFER", offer["offerId"], flush=True)
                    job = "files/dialogue-" + offer["offerId"]
                    try:
                        raw = wait_start(adb, job, offer["expiresAtUnixMs"], deadline, args.ledger / "stop.waiting")
                        if raw is None and (args.ledger / "stop.waiting").exists():
                            return
                        if raw:
                            # 等待期间组件和套餐配置可能改变；重新核对后才认领原号。
                            verify_cli(api)
                            require(digest(canonical(api.read(args.config, 32768))) == source_hash, "SOURCE_CHANGED")
                            result = execute(ledger, adb, offer, task, parse(raw), raw, api, key)
                            print("DIALOGUE_RECEIPT", result["startRequestId"], result["status"], flush=True)
                            completed = True
                    finally:
                        if adb.read("files/dialogue.offer", 4096) == canonical(offer):
                            adb.private("unlink", "files/dialogue.offer", optional=True)
                require(completed, "DEVICE_TIMEOUT")
        finally:
            ledger.close()
            lock.seek(0)
            msvcrt.locking(lock.fileno(), msvcrt.LK_UNLCK, 1)


if __name__ == "__main__":
    try:
        main()
    except Refusal as exc:
        print("DIALOGUE_REFUSED", str(exc))
        sys.exit(2)
    except Exception as exc:
        print("DIALOGUE_FAILED", type(exc).__name__)
        sys.exit(3)
