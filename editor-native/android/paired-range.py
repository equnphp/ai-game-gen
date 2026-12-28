"""仅用于本机已获批准的单条游戏编程任务。只调用固定版官方 OpenCode CLI。

每个 taskId 只启动一次 run，失败不重发。CLI 1.17.13 会话层有内建重试，
脚本观察错误/重复信号后中止，不能据此证明供应商只收过一次请求或费用已结算。
调用方若必须在传输层保证最多一次，须先在上游落实该上限。
"""
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
import uuid
from pathlib import Path


CLI = Path.home() / ".opencode" / "bin" / "opencode.exe"
# 限定到本机指定的 1.17.13 实物。不从 PATH 寻找，不在摘要不符时回退或更新。
CLI_SHA256 = "f8c45bae73a8f1e2088023fdd34dc2fe0a7f93f505f073e0703e4e1a19afe8ff"
BASE = "https://open.bigmodel.cn/api/coding/paas/v4"
PROVIDER = "zhipuai-coding-plan"
MODEL = "glm-5.3-flash"
MODEL_ID = PROVIDER + "/" + MODEL
TITLE = "GameGen single game programming task"
AUTH_ENV = "GAMEGEN_CODING_PLAN_CALL_KEY"
# 每次配对只允许一次 CLI 运行，生成上限 512。
OUTPUT_LIMIT = 512
RUN_TIMEOUT = 82



class Refusal(Exception):
    """只允许开发者给出的固定错误代号出现在终端和任务回执中。"""


def require(condition, code):
    if not condition:
        raise Refusal(code)


def unique(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "DUPLICATE_FIELD")
        result[key] = value
    return result


def reject_number(_):
    raise Refusal("INVALID_NUMBER")


def parse(raw):
    value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique, parse_constant=reject_number)
    require(type(value) is dict, "INVALID_OBJECT")
    return value


def read(path, bound):
    require(path.is_file(), "INPUT_MISSING")
    with path.open("rb") as source:
        raw = source.read(bound + 1)
    require(0 < len(raw) <= bound, "INPUT_SIZE")
    return parse(raw)


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode("utf-8")


def coding_key(path):
    value = read(path, 32768)
    require(value.get("endpoint") in (BASE, BASE + "/", BASE + "/chat/completions")
            and value.get("model") == MODEL, "NOT_CODING_PLAN")
    require(type(value.get("maxCalls")) is int and value["maxCalls"] == 1
            and type(value.get("maxOutputTokens")) is int
            and value["maxOutputTokens"] in (128, OUTPUT_LIMIT), "INVALID_GRANT")
    key = value.get("apiKey")
    require(type(key) is str and 1 <= len(key) <= 8192 and key.isascii()
            and key.isprintable() and " " not in key, "INVALID_CREDENTIAL")
    return key


def cli_config():
    # 由官方 provider 通过唯一环境变量取凭据，配置文本本身没有密钥。
    # 指定标题并禁用辅助代理，避免首次会话生成标题及附加模型任务。
    deny = {"*": "deny"}
    agents = {name: {"disable": True} for name in
              ("title", "summary", "compaction", "explore", "general", "plan")}
    agents["build"] = {"mode": "primary", "permission": deny,
                       "options": {"thinking": {"type": "disabled"}}}
    return {
        "model": MODEL_ID, "enabled_providers": [PROVIDER], "default_agent": "build",
        "share": "disabled", "autoupdate": False, "snapshot": False,
        "plugin": [], "mcp": {}, "instructions": [], "lsp": False, "formatter": False,
        "permission": deny, "agent": agents, "compaction": {"auto": False, "prune": False},
        "provider": {PROVIDER: {
            "env": [AUTH_ENV], "whitelist": [MODEL],
            "options": {"baseURL": BASE, "includeUsage": True, "timeout": 60000},
            "models": {MODEL: {
                "id": MODEL, "tool_call": False, "reasoning": False, "attachment": False,
                "limit": {"context": 32768, "output": OUTPUT_LIMIT},
                "options": {"thinking": {"type": "disabled"}},
            }},
        }},
    }


def isolated_environment(root, key):
    # 白名单重建环境，不继承其他模型配置、代理、用户插件、登录状态或工具钩子。
    system = Path(os.environ["SystemRoot"])
    env = {"SystemRoot": str(system), "WINDIR": str(system), "PATH": str(system / "System32"),
           "NO_COLOR": "1", "TERM": "dumb", "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": "NUL",
           "GIT_TERMINAL_PROMPT": "0", "DO_NOT_TRACK": "1", "BUN_CONFIG_NO_INSTALL": "1",
           "OPENCODE_PURE": "1", "OPENCODE_AUTO_SHARE": "0",
           "OPENCODE_EXPERIMENTAL_OUTPUT_TOKEN_MAX": str(OUTPUT_LIMIT),
           "OPENCODE_EXPERIMENTAL_DISABLE_FILEWATCHER": "1",
           "OPENCODE_EXPERIMENTAL_NATIVE_LLM": "0", "OPENCODE_EXPERIMENTAL_BACKGROUND_SUBAGENTS": "0",
           "OPENCODE_CONFIG_CONTENT": canonical(cli_config()).decode("utf-8"), AUTH_ENV: key}
    for name in ("AUTOUPDATE", "AUTOCOMPACT", "PRUNE", "MODELS_FETCH", "PROJECT_CONFIG",
                 "DEFAULT_PLUGINS", "EXTERNAL_SKILLS", "CLAUDE_CODE", "LSP_DOWNLOAD", "FFF"):
        env["OPENCODE_DISABLE_" + name] = "1"
    for name in ("HOME", "APPDATA", "LOCALAPPDATA", "ProgramData", "TEMP", "XDG_CONFIG_HOME",
                 "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "XDG_RUNTIME_DIR"):
        path = root / name.lower()
        path.mkdir(mode=0o700)
        env[name] = str(path)
    env["USERPROFILE"] = env["HOME"]
    env["TMP"] = env["TEMP"]
    env["HOMEDRIVE"], env["HOMEPATH"] = os.path.splitdrive(env["HOME"])
    return env

def count(value):
    require(type(value) is int and 0 <= value <= 2**53 - 1, "BAD_USAGE")
    return value


class Events:
    """只接收同一会话、同一助手消息的一次开始、一段原文与一次正常完成。"""

    def __init__(self):
        self.session = None
        self.message = None
        self.text = None
        self.usage = None
        self.parts = set()
        self.finish = None

    def accept(self, raw):
        event = parse(raw)
        part = event.get("part")
        require(type(part) is dict, "UNEXPECTED_EVENT")
        sequence = ("step_start", "text", "step_finish")
        position = len(self.parts)
        require(position < len(sequence) and event.get("type") == sequence[position]
                and part.get("type") == sequence[position].replace("_", "-"), "UNEXPECTED_STEP")
        session, message, part_id = event.get("sessionID"), part.get("messageID"), part.get("id")
        for prefix, field in (("ses", session), ("msg", message), ("prt", part_id)):
            require(type(field) is str and re.fullmatch(prefix + r"_[a-zA-Z0-9_-]{1,240}", field), "BAD_ID")
        require(part.get("sessionID") == session and part_id not in self.parts, "BAD_BINDING")
        if position == 0:
            self.session, self.message = session, message
        require(self.session == session and self.message == message, "BAD_BINDING")
        self.parts.add(part_id)
        if position == 1:
            text = part.get("text")
            require(type(text) is str and text.strip() and "\0" not in text
                    and len(text.encode("utf-8")) <= 16384 and not part.get("synthetic")
                    and not part.get("ignored"), "BAD_CONTENT")
            self.text = text
        elif position == 2:
            self.finish={ "reason":part.get("reason") if part.get("reason") in ("length","stop","tool-calls","error","unknown","content-filter","other") else "unrecognized", "usageAvailable":type(part.get("tokens")) is dict }
            tokens = part.get("tokens") or {}
            if type(tokens) is dict:
                for k in ("input", "output","reasoning","total"):
                    if type(tokens.get(k)) is int: self.finish[k]=tokens[k]
            require(part.get("reason") == "stop" and type(part.get("tokens")) is dict, "BAD_FINISH")
            tokens = part["tokens"]
            # OpenCode 的公开用量事件可能分列 reasoning，按实际总生成量核对 512 上限。
            reasoning_tokens = count(tokens.get("reasoning",0))
            cache = tokens.get("cache")
            require(type(cache) is dict, "BAD_USAGE")
            input_tokens = count(tokens.get("input")) + count(cache.get("read")) + count(cache.get("write"))
            output_tokens = count(tokens.get("output"))
            if reasoning_tokens:
                total = count(tokens.get("total"))
                if total == input_tokens + output_tokens + reasoning_tokens:
                    output_tokens += reasoning_tokens
                else:
                    require(total == input_tokens + output_tokens and output_tokens >= reasoning_tokens, "BAD_USAGE")
            require(0 < input_tokens <= 32768 and 0 < output_tokens <= OUTPUT_LIMIT, "USAGE_LIMIT")
            if tokens.get("total") is not None:
                require(count(tokens["total"]) == input_tokens + output_tokens, "BAD_USAGE")
            self.usage = (input_tokens, output_tokens)

    def result(self, task, key):
        require(len(self.parts) == 3 and self.usage is not None, "INCOMPLETE")
        require(all(key not in field for field in (self.session, self.message, self.text)), "PRIVATE_OUTPUT")
        return {"taskId": task, "providerId": self.message, "proposalJson": self.text,
                "inputTokens": self.usage[0], "outputTokens": self.usage[1]}


def run_once(work, key, text):
    events = Events()
    flags = ["--pure", "--print-logs", "--log-level", "INFO", "run", "--format", "json",
             "--model", MODEL_ID, "--agent", "build", "--title", TITLE]
    # 只用 stdin 提交用户文字，参数与环境不含 taskId 或路径引用。
    env = isolated_environment(work, key)
    cwd = work / "work"
    cwd.mkdir(mode=0o700)
    failure = []
    deadline = time.monotonic() + RUN_TIMEOUT
    with subprocess.Popen([str(CLI), *flags], cwd=cwd, env=env, shell=False, close_fds=True,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                          creationflags=subprocess.CREATE_NO_WINDOW) as process:
        env.pop(AUTH_ENV, None)

        def abort(code):
            failure.append(code)
            if process.poll() is None:
                process.kill()

        def drain(pipe, stdout):
            # 原始 stderr 只在此检查，绝不打印或保存。发现第二次推理或内建重试立即放弃本次。
            consumed = streams = 0
            try:
                while line := pipe.readline(65537):
                    consumed += len(line)
                    require(len(line) <= 65536 and consumed <= (131072 if stdout else 4194304),
                            "CLI_STREAM_LIMIT")
                    if stdout:
                        events.accept(line)
                        continue
                    lower = line.lower()
                    if b"llm runtime selected" in lower:
                        streams += 1
                    require(streams <= 1 and not any(marker in lower for marker in
                            (b"stream error", b"type=retry", b'"type":"retry"', b"retrying")),
                            "CLI_RETRY_OR_ERROR")
            except Refusal as exc:
                abort(str(exc))
            except Exception:
                abort("INVALID_CLI_FORMAT")

        readers = [threading.Thread(target=drain, args=(pipe, mode), daemon=True)
                   for pipe, mode in ((process.stdout, True), (process.stderr, False))]
        try:
            for reader in readers:
                reader.start()
            process.stdin.write(text.encode("utf-8"))
            process.stdin.close()
            status = process.wait(timeout=max(0, deadline - time.monotonic()))
            for reader in readers:
                reader.join(timeout=max(0, deadline - time.monotonic()))
                require(not reader.is_alive(), "CLI_TIMEOUT")
            if failure:
                raise Refusal(failure[0])
            require(status == 0, "CLI_REFUSED")
        except subprocess.TimeoutExpired:
            raise Refusal("CLI_TIMEOUT") from None
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()
    return events


# 与手机 include_str! 共用完全相同的 UTF-8 字节。不能修剪或拼入本地默认布局。
INSTRUCTIONS = (Path(__file__).resolve().parents[1] / "src" / "opencode_session" / "range_task.txt").read_bytes().decode("utf-8")

def paired_range():
    import argparse
    parser=argparse.ArgumentParser(description="为 GameGen 调试版的一条指定聊天请求配对官方 OpenCode。")
    parser.add_argument("--serial",required=True)
    parser.add_argument("--adb",type=Path,required=True)
    parser.add_argument("--config",type=Path,required=True)
    parser.add_argument("--project",type=uuid.UUID,required=True)
    parser.add_argument("--prompt",required=True)
    parser.add_argument("--task", choices=["range", "model3d", "rpg", "ops"], default="range")
    args=parser.parse_args()
    require(os.name=="nt" and CLI.is_file() and args.adb.is_absolute() and args.adb.is_file(), "TOOLS_MISSING")
    with CLI.open("rb") as binary:
        require(hashlib.file_digest(binary,"sha256").hexdigest()==CLI_SHA256,"CLI_CHANGED")
    key=coding_key(args.config)
    adb=[str(args.adb),"-s",args.serial]
    package="com.aimeta.gamegen"
    project=str(args.project)
    task=str(uuid.uuid4())
    def call(*cmd, data=None, optional=False):
        result=subprocess.run(adb+list(cmd),input=data,capture_output=True,timeout=10)
        if optional and result.returncode:
            return None
        require(not result.returncode,"ADB_FAILED")
        return result.stdout
    def private(*cmd,**opts):
        return call("shell","-T","run-as",package,*cmd,**opts)
    def publish(name,value):
        # 数据只经 stdin 传送，完成后原子改名。调试机没有通用指令或文件读取接口。
        temp="files/range-"+task+".tmp"
        private("tee",temp,data=canonical(value))
        private("mv",temp,name)
    require(call("get-serialno").decode().strip()==args.serial,"WRONG_DEVICE")
    require(private("test","-d","files/projects/"+project+".ggproject",optional=True) is not None,"WRONG_PROJECT")
    # 模型与靶场各自需要独立配对。授权摘要包含原始输入和完整任务指令。
    model = any(args.prompt.startswith(p) and args.prompt[len(p):].strip()
                for p in ("3D:", "3D：", "模型:", "模型："))
    require(model == (args.task == "model3d"), "TASK_MISMATCH")
    instructions = ((Path(__file__).resolve().parents[1] / "src" / "asset3d" / "task.txt")
                    .read_bytes().decode("utf-8") if model else INSTRUCTIONS)
    # 配对时锁定玩法指令与原文。不能把同一工程的一次授权复用到另一类创作。
    rpg=any(args.prompt.startswith(p) and args.prompt[len(p):].strip()
            for p in ("RPG:", "RPG：", "rpg:", "rpg：", "冒险:", "冒险："))
    require(rpg == (args.task == "rpg"), "TASK_MISMATCH")
    if rpg:
        instructions=(Path(__file__).resolve().parents[1]/"src"/"motion"/"adventure_task.txt").read_bytes().decode("utf-8")
    # 玩法合同与手机内置的逐字节一致，普通靶场不能消费拆弹请求。
    ops=not model and not rpg and (args.prompt.lower().startswith("ops:") or "defuse" in args.prompt.lower()
            or any(t in args.prompt for t in ("拆弹","拆炸弹","拆彈","拆炸彈")))
    require(ops == (args.task == "ops"), "TASK_MISMATCH")
    if ops:
        instructions=(Path(__file__).resolve().parents[1]/"src"/"opencode_session"/"ops_task.txt").read_bytes().decode("utf-8")
    expected=args.prompt+"。"+instructions
    require(args.prompt.strip()==args.prompt and args.prompt and len(expected.encode())<=1024
            and expected.isprintable() and expected[0] not in "/!-" and "@" not in expected
            and "://" not in expected and "{file:" not in expected and "{env:" not in expected,"TASK_TEXT")
    job="files/range-"+task
    offer="files/range-"+project+".offer"
    hash_of=lambda b:"sha256:"+hashlib.sha256(b).hexdigest()
    expires=int(call("shell","date","+%s"))*1000+480000
    binding=hash_of(expected.encode())
    if ops:
        schema_hash=hash_of(("ops/1\n"+instructions).encode())
        binding=hash_of((schema_hash+"\n"+binding).encode())
    if rpg:
        schema_hash=hash_of(("gg-adventure-recipe/1\n"+instructions).encode())
        binding=hash_of((schema_hash+"\n"+binding).encode())
    if model:
        schema=(Path(__file__).resolve().parents[1]/"src"/"asset3d"/"schema.json").read_bytes()
        binding=hash_of("\n".join(("gg-model-assembly/1",hash_of(schema),
                                 hash_of(instructions.encode()),binding)).encode())
    grant={"id":task,"project":project,"expires":expires,"promptHash":binding,"model":MODEL_ID}
    old=private("cat",offer,optional=True)
    require(not old or parse(old)["expires"]<=expires-480000,"OFFER_EXISTS")
    publish(offer,grant)
    print("PAIRED",task,flush=True)
    handed=False
    try:
        deadline=time.monotonic()+370
        while time.monotonic()<deadline:
            raw=private("cat",job+"/request.json",optional=True)
            if raw: break
            time.sleep(0.65)
        else:
            raise Refusal("DEVICE_TIMEOUT")
        request=parse(raw)
        require(set(request)=={"taskId","project","planHash","start","userText"}
            and request["taskId"]==task and request["project"]==project and request["userText"]==expected
            and str(uuid.UUID(request["start"]))==request["start"] and re.fullmatch(r"sha256:[0-9a-f]{64}",request["planHash"]),
            "SCOPE_MISMATCH")
        require(private("cat",offer)==canonical(grant) and int(call("shell","date","+%s"))*1000<expires-85000,
                "GRANT_CHANGED")
        # 一个进程仅认领一次，发送前收回配对。失败绝不自动重发。
        private("unlink",offer)
        print("APP_REQUEST",request["start"],flush=True)
        with tempfile.TemporaryDirectory(prefix="gg-cli-") as tmp:
            events=run_once(Path(tmp),key,expected)
            reply=events.result(task,key)
        reply["requestHash"]=hash_of(raw)
        publish(job+"/reply.json",reply)
        handed=True
        print("CLI_COMPLETED",events.session,events.message,events.usage,hash_of(reply["proposalJson"].encode()),flush=True)
    finally:
        if private("cat",offer,optional=True)==canonical(grant):
            private("unlink",offer,optional=True)
        if not handed and private("test","-d",job,optional=True) is not None:
            publish(job+"/abort",{})


if __name__=="__main__":
    try:
        paired_range()
    except Refusal as error:
        print("RANGE_REFUSED",error)
        sys.exit(2)
    except Exception as error:
        print("RANGE_FAILED",type(error).__name__)
        sys.exit(3)
