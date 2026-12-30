"""真实 Java transport 到本机 TLS 社交服务的集成回归。"""
import base64
import json
import os
from pathlib import Path
import re
import sqlite3
from contextlib import closing
import ssl
import subprocess
import tempfile
import threading
import unittest

import service


# 测试专用 JKS 仅存在于临时目录；密钥口令和用户凭证不进入命令参数。
HARNESS = r"""
package com.aimeta.gamegen;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.nio.file.*;
import java.security.*;
import java.security.cert.CertificateFactory;
import java.util.Base64;
import javax.net.ssl.*;

public final class SocialTransportHarness {
    private static String decode(String s) {
        return new String(Base64.getDecoder().decode(s), StandardCharsets.UTF_8);
    }
    public static void main(String[] args) throws Exception {
        char[] password = "temporary-test-only".toCharArray();
        KeyStore store = KeyStore.getInstance("JKS");
        store.load(null, password);
        try (InputStream in = Files.newInputStream(Path.of(args[0]))) {
            store.setCertificateEntry("localhost", CertificateFactory.getInstance("X.509").generateCertificate(in));
        }
        Path jks = Path.of(args[1]);
        try (OutputStream out = Files.newOutputStream(jks)) { store.store(out, password); }
        KeyStore loaded = KeyStore.getInstance("JKS");
        try (InputStream in = Files.newInputStream(jks)) { loaded.load(in, password); }
        TrustManagerFactory trust = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm());
        trust.init(loaded);
        SSLContext tls = SSLContext.getInstance("TLS");
        tls.init(null, trust.getTrustManagers(), null);
        HttpsURLConnection.setDefaultSSLSocketFactory(tls.getSocketFactory());
        BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8));
        PrintWriter out = new PrintWriter(new OutputStreamWriter(System.out, StandardCharsets.UTF_8), true);
        String line;
        while ((line = in.readLine()) != null) {
            try {
                String[] part = line.split("\\t", -1);
                if (part.length != 3) { out.println("ERROR"); continue; }
                String result = PlayerSocialTransport.post(decode(part[0]), decode(part[1]), decode(part[2]));
                out.println(Base64.getEncoder().encodeToString(result.getBytes(StandardCharsets.UTF_8)));
            } catch (Exception ignored) { out.println("ERROR"); }
        }
    }
}
"""


class JavaTlsTransportTest(unittest.TestCase):
    def setUp(self):
        java_home = os.environ.get("JAVA_HOME")
        openssl = os.environ.get("OPENSSL_EXE")
        if not java_home or not openssl:
            self.skipTest("需要设置 JAVA_HOME 和 OPENSSL_EXE")
        suffix = ".exe" if os.name == "nt" else ""
        java = Path(java_home) / "bin" / ("java" + suffix)
        javac = Path(java_home) / "bin" / ("javac" + suffix)
        if not java.is_file() or not javac.is_file() or not Path(openssl).is_file():
            self.skipTest("JAVA_HOME 或 OPENSSL_EXE 未指向可执行文件")
        version = subprocess.run([str(java), "-version"], stdout=subprocess.PIPE,
                                 stderr=subprocess.STDOUT, timeout=15, check=True).stdout.decode("utf-8", "replace")
        if not re.search(r'version\s+"21(?:[.\"+_-]|$)', version):
            self.skipTest("此集成用例需要 JDK 21")

        self.tmp = tempfile.TemporaryDirectory(prefix="gamegen-social-tls-")
        self.addCleanup(self.tmp.cleanup)
        root = Path(self.tmp.name)
        cert, key = root / "localhost.crt", root / "localhost.key"
        self.run_tool([openssl, "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
                       "-subj", "/CN=localhost", "-addext", "subjectAltName=DNS:localhost",
                       "-keyout", str(key), "-out", str(cert)])
        source = root / "SocialTransportHarness.java"
        source.write_text(HARNESS, encoding="utf-8")
        production = (Path(__file__).resolve().parents[3] / "editor-native" / "android" / "src" /
                      "main" / "java" / "com" / "aimeta" / "gamegen" / "PlayerSocialTransport.java")
        self.run_tool([str(javac), "-encoding", "UTF-8", "-d", str(root), str(production), str(source)])

        self.db = str(root / "social.sqlite")
        self.game = "a" * 64
        service.initialize(self.db, self.game)
        self.tokens = {name: service.issue(self.db, name) for name in ("alice", "bob", "carol")}
        self.serial = 0
        server = service.SocialHTTPServer(("127.0.0.1", 0), service.Handler)
        self.server = server
        self.addCleanup(server.server_close)
        server.database = self.db
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(cert, key)
        server.tls_context = context
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(self.close_server, server, thread)
        self.endpoint = f"https://localhost:{server.server_address[1]}/v1/social"
        self.proc = subprocess.Popen(
            [str(java), "-cp", str(root), "com.aimeta.gamegen.SocialTransportHarness",
             str(cert), str(root / "trust.jks")],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
            text=True, encoding="ascii", bufsize=1)
        self.addCleanup(self.close_java)

    @staticmethod
    def run_tool(args):
        # 工具错误只报告固定信息，避免外部工具输出携带临时材料。
        try:
            subprocess.run(args, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                           check=True, timeout=60)
        except (OSError, subprocess.SubprocessError):
            raise AssertionError("准备本地 TLS 或 Java 测试程序失败") from None

    @staticmethod
    def close_server(server, thread):
        server.shutdown()
        thread.join(timeout=10)

    def close_java(self):
        if self.proc.stdin:
            self.proc.stdin.close()
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait(timeout=10)
        if self.proc.stdout:
            self.proc.stdout.close()

    def call(self, user, op, target=None, text=None, rid=None):
        self.serial += 1
        body = {"game": self.game, "id": rid or f"{self.serial:032x}", "op": op}
        if target is not None:
            body["target"] = target
        if text is not None:
            body["text"] = text
        raw = json.dumps(body, ensure_ascii=True, separators=(",", ":"))
        parts = (self.endpoint, self.tokens[user], raw)
        line = "\t".join(base64.b64encode(p.encode("utf-8")).decode("ascii") for p in parts)
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()
        result = self.proc.stdout.readline().strip()
        if not result or result == "ERROR":
            self.fail("Java 测试程序未返回有效响应")
        try:
            return json.loads(base64.b64decode(result, validate=True).decode("utf-8"))
        except (ValueError, UnicodeError):
            self.fail("Java transport 返回无效响应")

    def ok(self, user, op, target=None, text=None, rid=None):
        reply = self.call(user, op, target, text, rid)
        self.assertTrue(reply.get("ok"), f"{op} 应成功，错误码 {reply.get('code')}")
        return reply

    def friends(self, a, b):
        self.ok(a, "request", b)
        self.ok(b, "accept", a)

    def test_three_players_friend_party_privacy_and_idempotency_over_tls(self):
        # 三名玩家由服务本地签发，各请求均经过真实 Java HTTPS 实现。
        denied = self.call("carol", "direct", "bob", "未授权消息")
        self.assertEqual((denied.get("ok"), denied.get("code")), (False, "NOT_FRIENDS"))
        for a, b in (("alice", "bob"), ("alice", "carol"), ("bob", "carol")):
            self.friends(a, b)
        rid = "e" * 32
        direct = self.ok("alice", "direct", "bob", "只给鲍勃", rid=rid)
        duplicate = self.ok("alice", "direct", "bob", "只给鲍勃", rid=rid)
        self.assertEqual(direct, duplicate)
        self.assertEqual(self.call("alice", "direct", "bob", "不同正文", rid=rid).get("code"), "ID_CONFLICT")
        self.assertIn("只给鲍勃", [m["text"] for m in self.ok("bob", "sync")["messages"]])
        self.assertNotIn("只给鲍勃", [m["text"] for m in self.ok("carol", "sync")["messages"]])

        self.ok("alice", "invite", "bob")
        self.ok("bob", "join", "alice")
        self.ok("alice", "party", text="加入之前")
        self.ok("alice", "invite", "carol")
        joined = self.ok("carol", "join", "alice")
        self.assertEqual(joined["party"], ["alice", "bob", "carol"])
        self.assertNotIn("加入之前", [m["text"] for m in joined["messages"]])
        party_id = "d" * 32
        first = self.ok("bob", "party", text="队伍消息", rid=party_id)
        self.assertEqual(first, self.ok("bob", "party", text="队伍消息", rid=party_id))
        self.assertIn("队伍消息", [m["text"] for m in self.ok("carol", "sync")["messages"]])
        self.ok("carol", "leave")
        self.ok("bob", "party", text="退出之后")
        after = self.ok("carol", "sync")
        self.assertEqual(after["party"], [])
        self.assertNotIn("队伍消息", [m["text"] for m in after["messages"]])
        self.assertNotIn("退出之后", [m["text"] for m in after["messages"]])
        self.assertEqual(self.call("carol", "party", text="越权消息").get("code"), "NOT_IN_PARTY")
        with closing(sqlite3.connect(self.db)) as db:
            for message in ("只给鲍勃", "队伍消息"):
                self.assertEqual(db.execute("SELECT count(*) FROM messages WHERE text=?", (message,)).fetchone()[0], 1)


if __name__ == "__main__":
    unittest.main()
