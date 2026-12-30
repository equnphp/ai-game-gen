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
import time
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


class TlsFixture(unittest.TestCase):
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
        spec = getattr(self,"spec",b'{"title":"Bridge","genre":5,"view":"Side","seed":0,"difficulty":1,"length":2,"parameters":{"platformGap":400,"pickups":2}}')
        self.game = service.hashlib.sha256(spec).hexdigest()
        service.initialize(self.db, self.game)
        service.bind(self.db, spec)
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
        self.clients = {}
        def start(user):
            # 各进程各自建立 HTTPS 会话与信任库，只有服务端数据库共享。
            proc = subprocess.Popen(
                [str(java), "-cp", str(root), "com.aimeta.gamegen.SocialTransportHarness",
                 str(cert), str(root / (user + ".jks"))],
                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                text=True, encoding="ascii", bufsize=1)
            self.addCleanup(self.close_java, proc)
            self.clients[user] = proc
        self.start_client = start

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

    @staticmethod
    def close_java(proc):
        if proc.stdin:
            proc.stdin.close()
        try:
            proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=10)
        if proc.stdout:
            proc.stdout.close()

    def call(self, user, op, target=None, text=None, rid=None, **extra):
        self.serial += 1
        body = {"game": self.game, "id": rid or f"{self.serial:032x}", "op": op}
        if target is not None:
            body["target"] = target
        if text is not None:
            body["text"] = text
        body.update(extra)
        raw = json.dumps(body, ensure_ascii=True, separators=(",", ":"))
        parts = (self.endpoint, self.tokens[user], raw)
        line = "\t".join(base64.b64encode(p.encode("utf-8")).decode("ascii") for p in parts)
        if user not in self.clients:
            self.start_client(user)
        proc = self.clients[user]
        proc.stdin.write(line + "\n")
        proc.stdin.flush()
        result = proc.stdout.readline().strip()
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



class JavaTlsTransportTest(TlsFixture):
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
        # 通过产品 Java 传输创建房间，验证真实 TLS 回执、发令和越权拒绝。
        levels = [[2, 0, 400, 0, 186, 2, 0, 6]]
        rooms = [self.call(name, "world_enter", levels=levels) for name in ("alice","bob","carol")]
        self.assertEqual(len({w["room"] for w in rooms}), 1)
        self.assertEqual(len({w["lease"] for w in rooms}), 3)
        inputs = dict(room=rooms[0]["room"], lease=rooms[0]["lease"], seq=1, level=0, axis=1, jump=True)
        motion = self.call("alice", "world_step", **inputs)
        self.assertEqual(motion["seq"], 1)
        self.assertTrue(all(p["online"] for p in motion["players"]))
        self.assertEqual(self.call("bob", "world_step", **inputs)["code"], "ROOM_CHANGED")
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


class ExploreTransportTest(TlsFixture):
    # 与原生 Spec 的规范序列化相同，不预先写入房间或玩家坐标。
    spec = b'{"format":"gg-world-player/1","mode":"explore","world":{"goal":8,"name":"Port","radius":512,"seed":5,"view":"3d"}}'

    def test_two_processes_move_rejoin_and_invalidate_previous_lease(self):
        self.friends("alice", "bob")
        self.ok("alice", "invite", "bob")
        self.ok("bob", "join", "alice")
        self.assertNotEqual(self.clients["alice"].pid, self.clients["bob"].pid)
        def enter(who):
            reply = self.call(who, "explore_enter", map=[5, 512, 8])
            self.assertTrue(reply.get("ok"), reply.get("code"))
            return reply
        def step(who, frame, x=0):
            return self.call(who, "explore_step", room=frame["room"], lease=frame["lease"],
                             seq=frame["seq"]+1, dx=x, dz=0)
        a, b = enter("alice"), enter("bob")
        self.assertEqual(a["room"], b["room"])
        self.assertNotEqual(a["lease"], b["lease"])
        first = step("alice", a, 1000)
        time.sleep(0.1)
        observed = step("bob", b)
        self.assertGreater(observed["tick"], first["tick"])
        self.assertGreater(observed["players"][0]["x"], 0)
        self.assertEqual(observed["players"][1]["x"], 0)
        stopped = step("alice", first)
        self.assertEqual(step("bob", observed)["players"][0]["x"], stopped["players"][0]["x"])
        # 同一玩家重新连入只替换租约，旧进程在途输入不再有写入权。
        self.start_client("alice")
        renewed = enter("alice")
        self.assertEqual(renewed["room"], a["room"])
        self.assertEqual(renewed["players"][0]["x"], stopped["players"][0]["x"])
        self.assertNotEqual(renewed["lease"], a["lease"])
        self.assertEqual(step("alice", stopped, 1000).get("code"), "ROOM_CHANGED")
        self.assertTrue(step("alice", renewed).get("ok"))


if __name__ == "__main__":
    unittest.main()
