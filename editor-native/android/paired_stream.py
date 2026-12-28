"""受管官方 OpenCode 本机服务；调用方负责事件归属、正文筛选和终态对账。"""
import base64
import hashlib
import http.client
import json
import math
import os
import queue
import re
import secrets
import socket
import subprocess
import threading
import time
from pathlib import Path

EXPECTED_MODEL = "zhipuai-coding-plan/glm-5.3-flash"
EXPECTED_CLI_SHA256 = "f8c45bae73a8f1e2088023fdd34dc2fe0a7f93f505f073e0703e4e1a19afe8ff"
MAX_EVENT = 262144


class StreamError(Exception):
    """只携带固定错误码，不含响应正文、路径、凭据或提示词。"""


def require(condition, code):
    if not condition:
        raise StreamError(code)


def parse_json(raw, limit):
    require(0 < len(raw) <= limit, "STREAM_SIZE")
    def unique(pairs):
        result = {}
        for key, value in pairs:
            require(key not in result, "STREAM_DUPLICATE")
            result[key] = value
        return result
    def invalid(_): raise StreamError("STREAM_NUMBER")
    try:
        result = json.loads(raw.decode("utf-8"), object_pairs_hook=unique, parse_constant=invalid)
    except (ValueError, UnicodeError, RecursionError):
        raise StreamError("STREAM_FORMAT") from None
    require(type(result) is dict, "STREAM_FORMAT")
    def validate(value, depth):
        require(depth <= 32, "STREAM_DEPTH")
        if type(value) is dict:
            for key, item in value.items():
                require("\0" not in key, "STREAM_FORMAT")
                validate(item, depth + 1)
        elif type(value) is list:
            for item in value: validate(item, depth + 1)
        elif type(value) is str:
            require("\0" not in value, "STREAM_FORMAT")
        elif type(value) is float:
            require(math.isfinite(value), "STREAM_NUMBER")
    validate(result, 0)
    return result


class Server:
    """一次实例最多创建一个新会话并提交一次 prompt；任何异常不得自动重试。"""
    def __init__(self, api, work, key):
        self.api = api
        self.work = Path(work)
        self.key = key
        self.process = None
        self.events = queue.Queue(maxsize=256)
        self.lines = queue.Queue(maxsize=64)
        self.threads = []
        self.lock = threading.Lock()
        self.failure = None
        self.stopping = threading.Event()
        self.ready = False
        self.created = False
        self.submitted = False
        self.session_id = None
        self.connection = None
        self.response = None
        self.port = None
        self.inferences = 0
        self.password = secrets.token_urlsafe(32)
        self.username = "gg-" + secrets.token_hex(12)
        self.auth = "Basic " + base64.b64encode((self.username + ":" + self.password).encode()).decode("ascii")

    def _fail(self, code):
        with self.lock:
            if self.failure is None:
                self.failure = code
        process = self.process
        if process is not None and process.poll() is None:
            try: process.kill()
            except OSError: pass

    def _check(self):
        with self.lock:
            failure = self.failure
        if failure is not None: raise StreamError(failure)
        require(self.process is not None and self.process.poll() is None, "SERVER_EXITED")

    def _logs(self, pipe):
        # 原始日志仅在内存检查，绝不落盘或打印；错误也只上报固定码。
        total = 0
        try:
            while not self.stopping.is_set():
                line = pipe.readline(65537)
                if not line: break
                total += len(line)
                require(len(line) <= 65536 and total <= 4194304, "SERVER_LOG_LIMIT")
                lower = line.lower()
                if b"llm runtime selected" in lower:
                    with self.lock:
                        self.inferences += 1
                        multiple = self.inferences > 1
                    require(not multiple, "SERVER_MULTIPLE_INFERENCES")
                require(not any(mark in lower for mark in
                    (b"stream error", b"type=retry", b'"type":"retry"', b"retrying")), "SERVER_RETRY")
                if not self.ready:
                    match = re.search(rb"http://127\.0\.0\.1:(\d{1,5})(?:\b|/)", line)
                    if match:
                        try: self.lines.put_nowait(int(match.group(1)))
                        except queue.Full: raise StreamError("SERVER_LOG_LIMIT")
        except Exception as error:
            if not self.stopping.is_set():
                self._fail(str(error) if isinstance(error, StreamError) else "SERVER_LOG_ERROR")

    def _request(self, method, path, value=None, limit=65536):
        self._check()
        body = None if value is None else json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8")
        headers = {"Authorization": self.auth, "Accept": "application/json"}
        if body is not None: headers["Content-Type"] = "application/json"
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        try:
            connection.request(method, path, body=body, headers=headers)
            response = connection.getresponse()
            raw = response.read(limit + 1)
            require(len(raw) <= limit, "SERVER_RESPONSE_LIMIT")
            require(response.status in (200, 204), "SERVER_RESPONSE")
            return response.status, raw
        except (OSError, http.client.HTTPException, TimeoutError):
            raise StreamError("SERVER_TRANSPORT") from None
        finally:
            connection.close()

    def _events(self):
        payload = []
        size = 0
        try:
            while not self.stopping.is_set():
                line = self.response.readline(MAX_EVENT + 1)
                if not line: raise StreamError("SSE_CLOSED")
                require(len(line) <= MAX_EVENT, "SSE_LIMIT")
                line = line.rstrip(b"\r\n")
                if not line:
                    if payload:
                        event = parse_json(b"\n".join(payload), MAX_EVENT)
                        # 服务端声明 retry 时立即停止本轮，不重发请求。
                        props = event.get("properties")
                        if event.get("type") == "session.status" and type(props) is dict:
                            status = props.get("status")
                            require(not (type(status) is dict and status.get("type") == "retry"), "SERVER_RETRY")
                        try: self.events.put_nowait(event)
                        except queue.Full: raise StreamError("SSE_OVERFLOW")
                    payload = []; size = 0
                elif line.startswith(b"data:"):
                    chunk = line[5:]
                    if chunk.startswith(b" "): chunk = chunk[1:]
                    size += len(chunk) + 1
                    require(size <= MAX_EVENT, "SSE_LIMIT")
                    payload.append(chunk)
        except Exception as error:
            if not self.stopping.is_set():
                self._fail(str(error) if isinstance(error, StreamError) else "SSE_ERROR")

    def __enter__(self):
        try:
            require(os.name == "nt" and self.api.MODEL_ID == EXPECTED_MODEL
                    and self.api.PROVIDER == "zhipuai-coding-plan" and self.api.MODEL == "glm-5.3-flash"
                    and self.api.BASE == "https://open.bigmodel.cn/api/coding/paas/v4"
                    and self.api.OUTPUT_LIMIT == 512 and self.api.CLI_SHA256 == EXPECTED_CLI_SHA256,
                    "SOURCE_MISMATCH")
            executable = Path(self.api.CLI)
            require(executable == Path.home() / ".opencode" / "bin" / "opencode.exe" and executable.is_file(), "CLI_MISSING")
            with executable.open("rb") as source:
                require(hashlib.file_digest(source, "sha256").hexdigest() == EXPECTED_CLI_SHA256, "CLI_CHANGED")
            # 沿用已有空 HOME、无插件、无工具和单一 provider 配置。
            require(self.work.is_dir() and not self.work.is_symlink() and not any(self.work.iterdir()), "WORK_NOT_EMPTY")
            environment = self.api.isolated_environment(self.work, self.key)
            config = parse_json(environment.get("OPENCODE_CONFIG_CONTENT", "").encode("utf-8"), 65536)
            agent = config.get("agent", {})
            provider = config.get("provider", {}).get("zhipuai-coding-plan", {})
            require(config.get("model") == EXPECTED_MODEL and config.get("enabled_providers") == ["zhipuai-coding-plan"]
                    and config.get("default_agent") == "build" and config.get("permission") == {"*": "deny"}
                    and config.get("plugin") == [] and config.get("mcp") == {} and config.get("instructions") == []
                    and config.get("share") == "disabled" and config.get("autoupdate") is False
                    and type(agent) is dict and agent.get("build", {}).get("permission") == {"*": "deny"}
                    and all(agent.get(name, {}).get("disable") is True for name in
                            ("title", "summary", "compaction", "explore", "general", "plan"))
                    and provider.get("whitelist") == ["glm-5.3-flash"]
                    and provider.get("options", {}).get("baseURL") == self.api.BASE
                    and provider.get("models", {}).get("glm-5.3-flash", {}).get("limit", {}).get("output") == 512
                    and all(environment.get("OPENCODE_DISABLE_" + name) == "1" for name in
                            ("PROJECT_CONFIG", "DEFAULT_PLUGINS", "EXTERNAL_SKILLS", "LSP_DOWNLOAD", "MODELS_FETCH")),
                    "ISOLATION_INVALID")
            environment["OPENCODE_SERVER_USERNAME"] = self.username
            environment["OPENCODE_SERVER_PASSWORD"] = self.password
            cwd = self.work / "work"
            cwd.mkdir(mode=0o700)
            self.process = subprocess.Popen([str(executable), "--pure", "--print-logs", "--log-level", "INFO", "serve",
                                             "--hostname", "127.0.0.1", "--port", "0"],
                cwd=cwd, env=environment, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                shell=False, close_fds=True, creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
            environment.pop(self.api.AUTH_ENV, None)
            self.key = None
            for pipe in (self.process.stdout, self.process.stderr):
                worker = threading.Thread(target=self._logs, args=(pipe,), daemon=True)
                worker.start(); self.threads.append(worker)
            deadline = time.monotonic() + 15
            while self.port is None and time.monotonic() < deadline:
                self._check()
                try: self.port = self.lines.get(timeout=0.2)
                except queue.Empty: pass
            require(self.port is not None and 1 <= self.port <= 65535, "SERVER_START_TIMEOUT")
            self.ready = True
            # 仅本地直连，不使用系统代理；SSE 在提交前订阅，避免遗漏最早事件。
            self.connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
            self.connection.request("GET", "/event", headers={"Authorization": self.auth, "Accept": "text/event-stream"})
            self.response = self.connection.getresponse()
            require(self.response.status == 200 and "text/event-stream" in self.response.getheader("Content-Type", "").lower(), "SSE_UNAVAILABLE")
            if self.connection.sock is not None: self.connection.sock.settimeout(None)
            worker = threading.Thread(target=self._events, daemon=True)
            worker.start(); self.threads.append(worker)
            return self
        except Exception:
            self.close()
            raise

    def session(self):
        self._check()
        if self.session_id is not None: return self.session_id
        require(not self.created, "SESSION_OUTCOME_UNKNOWN")
        self.created = True
        status, raw = self._request("POST", "/session", {"title": self.api.TITLE})
        require(status == 200, "SESSION_OUTCOME_UNKNOWN")
        value = parse_json(raw, 65536)
        sid = value.get("id")
        require(type(sid) is str and re.fullmatch(r"ses_[A-Za-z0-9_-]{1,240}", sid) is not None, "SESSION_INVALID")
        self.session_id = sid
        return sid

    def submit(self, session_id, prompt):
        self._check()
        require(self.session_id is not None and session_id == self.session_id and not self.submitted, "PROMPT_BINDING")
        require(type(prompt) is str and "\0" not in prompt and 0 < len(prompt.encode("utf-8")) <= 28000, "PROMPT_INVALID")
        # 在网络操作前消费提交权；连接失败也不得重发，外层应按原任务核对未知结果。
        self.submitted = True
        status, _ = self._request("POST", "/session/" + session_id + "/prompt_async", {
            "agent": "build", "model": {"providerID": self.api.PROVIDER, "modelID": self.api.MODEL},
            "tools": {}, "parts": [{"type": "text", "text": prompt}]})
        require(status == 204, "PROMPT_OUTCOME_UNKNOWN")

    def next_event(self, timeout=0.15):
        require(type(timeout) in (int, float) and 0 <= timeout <= 10, "WAIT_INVALID")
        self._check()
        try: event = self.events.get(timeout=timeout)
        except queue.Empty:
            self._check()
            return None
        self._check()
        return event

    def close(self):
        self.stopping.set()
        # 只停止本实例创建的进程和连接；不访问其他本地服务。
        if self.process is not None and self.process.poll() is None:
            try:
                self.process.terminate()
                self.process.wait(timeout=3)
            except (OSError, subprocess.TimeoutExpired):
                try: self.process.kill(); self.process.wait(timeout=3)
                except (OSError, subprocess.TimeoutExpired): pass
        if self.connection is not None:
            try:
                if self.connection.sock is not None: self.connection.sock.shutdown(socket.SHUT_RDWR)
            except OSError: pass
            self.connection.close()
        for worker in self.threads:
            if worker is not threading.current_thread(): worker.join(timeout=0.5)
        self.password = ""
        self.auth = ""
        self.key = None

    def __exit__(self, exc_type, exc, trace):
        self.close()
