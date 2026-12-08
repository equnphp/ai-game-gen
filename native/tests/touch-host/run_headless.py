#!/usr/bin/env python3
"""在独立 Chrome 配置中执行本地触控逻辑自测并保存证据。"""

import argparse
import datetime
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import uuid
from html.parser import HTMLParser


class ReportParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.inside = False
        self.parts = []

    def handle_starttag(self, tag, attrs):
        if tag == "pre" and dict(attrs).get("id") == "report":
            self.inside = True

    def handle_endtag(self, tag):
        if tag == "pre" and self.inside:
            self.inside = False

    def handle_data(self, data):
        if self.inside:
            self.parts.append(data)


def digest(path):
    raw = path.read_bytes()
    return {"bytes": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}


def write_json(path, value):
    path.write_text(json.dumps(value, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--chrome", default=r"C:\Program Files\Google\Chrome\Application\chrome.exe")
    parser.add_argument("--timeout", type=int, default=60)
    parser.add_argument("--page", choices=("self-test.html", "host-self-test.html"), default="self-test.html")
    args = parser.parse_args()
    here = Path(__file__).resolve().parent
    native = here.parents[1]
    core = native / "artifact/h5/touch-host.template/touch-host.core.js"
    chrome = Path(args.chrome).resolve()
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    run = here / "evidence" / (stamp + "-" + uuid.uuid4().hex[:8])
    run.mkdir(parents=True, exist_ok=False)
    (run / "tmp").mkdir()
    # 独立用户配置与临时目录，避免复用用户浏览器会话。
    command = [str(chrome), "--headless=new", "--disable-gpu", "--disable-extensions",
               "--disable-background-networking", "--no-first-run", "--no-default-browser-check",
               "--disable-breakpad", "--disable-crash-reporter", "--allow-file-access-from-files",
               "--user-data-dir=" + str(run / "profile"), "--virtual-time-budget=10000",
               "--dump-dom", (here / args.page).as_uri()]
    env = os.environ.copy()
    env["TEMP"] = env["TMP"] = str(run / "tmp")
    stdout, stderr, browser_exit, error = "", "", None, None
    try:
        if not chrome.is_file() or not core.is_file():
            raise FileNotFoundError("Chrome 或触控核心脚本不存在")
        result = subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                timeout=args.timeout, env=env,
                                creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
        stdout = result.stdout.decode("utf-8", errors="replace")
        stderr = result.stderr.decode("utf-8", errors="replace")
        browser_exit = result.returncode
    except (OSError, subprocess.TimeoutExpired) as exc:
        error = str(exc)
    (run / "stdout-dom.html").write_text(stdout, encoding="utf-8")
    (run / "stderr.log").write_text(stderr, encoding="utf-8")
    report_parser = ReportParser()
    report_parser.feed(stdout)
    try:
        report = json.loads("".join(report_parser.parts))
        cases = report["cases"]
        expected_ids = ({f"T{i:02d}" for i in range(1, 13)} if args.page == "self-test.html"
                        else {f"P{i:02d}" for i in range(1, 11)})
        if not isinstance(cases, list) or len(cases) != len(expected_ids):
            raise ValueError("自测数量不正确")
        if {case["id"] for case in cases} != expected_ids:
            raise ValueError("自测编号不完整")
        passed = browser_exit == 0 and all(case.get("passed") is True for case in cases)
    except (ValueError, TypeError, KeyError) as exc:
        report = {"passed": False, "cases": [], "error": error or str(exc)}
        cases, passed = [], False
    write_json(run / "report.json", report)
    # 证据清单绑定实际运行源码和输出；不把伪桥自测称作设备或 WASM 验证。
    files = [here / args.page, here / ("self-test.js" if args.page == "self-test.html" else "host-self-test.js"),
             here / "run_headless.py", core, native / "artifact/apk_touch_host.template/apk-touch-host.js",
             run / "report.json", run / "stdout-dom.html", run / "stderr.log"]
    manifest = {"format": "gamegen-touch-host-evidence/1", "command": command,
                "browserExitCode": browser_exit, "passed": passed, "device": "not_run",
                "wasm": "not_run", "error": error,
                "files": {str(path): digest(path) for path in files if path.is_file()}}
    if chrome.is_file():
        manifest["chrome"] = {"path": str(chrome), **digest(chrome)}
    write_json(run / "manifest.json", manifest)
    print(json.dumps({"evidence": str(run), "passed": passed,
                      "casesPassed": sum(c.get("passed") is True for c in cases),
                      "casesTotal": len(cases), "browserExitCode": browser_exit}, ensure_ascii=False))
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
