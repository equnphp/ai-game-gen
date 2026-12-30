import concurrent.futures
from contextlib import closing
import json
import pathlib
import re
import sqlite3
import tempfile
import threading
import unittest
from unittest import mock

import service


class SocialTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.db = str(pathlib.Path(self.temp.name) / "social.db")
        self.game = "a" * 64
        service.initialize(self.db, self.game)
        self.tokens = {name: service.issue(self.db, name) for name in ("alice", "bob", "carol", "dave")}
        self.serial = 0

    def call(self, user, op, target=None, text=None, *, rid=None, game=None, now=1000):
        self.serial += 1
        body = {"game": self.game if game is None else game, "id": rid or f"{self.serial:032x}", "op": op}
        if target is not None:
            body["target"] = target
        if text is not None:
            body["text"] = text
        code, raw = service.process(self.db, self.tokens[user], json.dumps(body, ensure_ascii=False).encode(), now)
        return code, json.loads(raw)

    def friends(self, a, b):
        self.assertEqual(self.call(a, "request", b)[0], 200)
        self.assertEqual(self.call(b, "accept", a)[0], 200)

    def test_game_and_credentials_are_bound_and_only_digest_is_stored(self):
        token = self.tokens["alice"]
        self.assertIsNotNone(re.fullmatch(r"[A-Za-z0-9_-]{43}", token))
        with closing(sqlite3.connect(self.db)) as db:
            stored = db.execute("SELECT token_hash FROM users WHERE player='alice'").fetchone()[0]
        self.assertEqual(len(stored), 32)
        self.assertNotIn(token.encode(), stored)
        with self.assertRaises(ValueError):
            service.issue(self.db, "alice")
        code, response = self.call("alice", "sync", game="b" * 64)
        self.assertEqual((code, response["code"]), (403, "GAME_MISMATCH"))
        body = json.dumps({"game": self.game, "id": "f" * 32, "op": "sync"}).encode()
        self.assertEqual(service.process(self.db, "wrong", body, 1000)[0], 401)

    def test_friend_requests_direct_messages_and_block(self):
        self.assertEqual(self.call("alice", "direct", "bob", "你好")[0], 403)
        self.assertEqual(self.call("alice", "request", "bob")[0], 200)
        self.assertEqual(self.call("bob", "sync")[1]["requests"], ["alice"])
        self.assertEqual(self.call("bob", "accept", "alice")[1]["friends"], ["alice"])
        sent = self.call("alice", "direct", "bob", "你好")[1]["messages"]
        self.assertEqual((sent[-1]["from"], sent[-1]["to"], sent[-1]["text"]), ("alice", "bob", "你好"))
        self.assertEqual(self.call("bob", "sync")[1]["messages"][-1]["text"], "你好")
        self.assertEqual(self.call("bob", "block", "alice")[0], 200)
        self.assertEqual(self.call("alice", "sync")[1]["friends"], [])
        self.assertEqual(self.call("bob", "sync")[1]["messages"], [])
        self.assertEqual(self.call("alice", "direct", "bob", "还能发吗")[0], 403)
        self.assertEqual(self.call("bob", "unblock", "alice")[0], 200)
        self.assertEqual(self.call("alice", "direct", "bob", "还不是好友")[0], 403)

    def test_party_history_starts_at_join_and_leader_leave_disbands(self):
        self.friends("alice", "bob")
        self.friends("alice", "carol")
        self.assertEqual(self.call("alice", "invite", "bob")[0], 200)
        self.assertEqual(self.call("bob", "join", "alice")[1]["party"], ["alice", "bob"])
        self.assertEqual(self.call("alice", "party", text="旧消息")[0], 200)
        self.assertEqual(self.call("alice", "invite", "carol")[0], 200)
        joined = self.call("carol", "join", "alice")[1]
        self.assertNotIn("旧消息", [m["text"] for m in joined["messages"]])
        self.assertEqual(self.call("alice", "party", text="新消息")[0], 200)
        self.assertEqual(self.call("carol", "sync")[1]["messages"][-1]["text"], "新消息")
        self.assertEqual(self.call("alice", "leave")[1]["party"], [])
        self.assertEqual(self.call("bob", "sync")[1]["party"], [])
        self.assertEqual(self.call("carol", "party", text="不能发送")[1]["code"], "NOT_IN_PARTY")

    def test_block_removes_same_party_and_prevents_join(self):
        self.friends("alice", "bob")
        self.assertEqual(self.call("alice", "invite", "bob")[0], 200)
        self.assertEqual(self.call("bob", "join", "alice")[0], 200)
        self.assertEqual(self.call("bob", "block", "alice")[1]["party"], [])
        self.assertEqual(self.call("alice", "sync")[1]["party"], ["alice"])
        self.assertEqual(self.call("bob", "join", "alice")[0], 403)

    def test_idempotency_collision_and_atomic_failure(self):
        request_id = "e" * 32
        a = self.call("alice", "request", "bob", rid=request_id)
        b = self.call("alice", "request", "bob", rid=request_id)
        self.assertEqual(a, b)
        self.assertEqual(self.call("alice", "request", "carol", rid=request_id)[1]["code"], "ID_CONFLICT")
        # 邀请失败时不留下新建队伍。
        self.assertEqual(self.call("alice", "invite", "bob")[0], 403)
        self.assertEqual(self.call("alice", "sync")[1]["party"], [])

    def test_concurrent_duplicate_requests_produce_one_receipt(self):
        body = json.dumps({"game": self.game, "id": "e" * 32, "op": "request", "target": "bob"}).encode()
        def invoke(_):
            return service.process(self.db, self.tokens["alice"], body, 1000)
        with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
            results = list(pool.map(invoke, range(4)))
        self.assertTrue(all(result == results[0] for result in results))
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM receipts").fetchone()[0], 1)
            self.assertEqual(db.execute("SELECT count(*) FROM requests").fetchone()[0], 1)

    def test_sync_uses_no_receipt_and_reused_id_reads_current_state(self):
        rid = "a" * 32
        before = self.call("alice", "sync", rid=rid)[1]
        self.assertEqual(before["friends"], [])
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM receipts").fetchone()[0], 0)
        self.friends("alice", "bob")
        after = self.call("alice", "sync", rid=rid)[1]
        self.assertEqual(after["friends"], ["bob"])
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM receipts WHERE player=? AND id=?", ("alice", rid)).fetchone()[0], 0)

    def test_replay_returns_current_authorized_view_without_private_receipt(self):
        self.friends("alice", "bob")
        rid = "e" * 32
        text = "仅本次私聊可见"
        first = self.call("alice", "direct", "bob", text, rid=rid)[1]
        self.assertTrue(any(m["text"] == text for m in first["messages"]))
        self.call("bob", "block", "alice")
        replay = self.call("alice", "direct", "bob", text, rid=rid)
        self.assertEqual(replay[0], 200)
        self.assertEqual(replay[1]["messages"], [])
        with closing(sqlite3.connect(self.db)) as db:
            rows = db.execute("SELECT response FROM receipts").fetchall()
            self.assertTrue(all(len(row[0]) == service.RECEIPT_BYTES for row in rows))
            self.assertTrue(all(text.encode() not in row[0] for row in rows))
            self.assertEqual(db.execute("SELECT count(*) FROM messages WHERE text=?", (text,)).fetchone()[0], 1)

    def test_failed_write_keeps_fixed_error_without_reexecution(self):
        rid = "e" * 32
        first = self.call("alice", "direct", "bob", "hello", rid=rid)
        self.assertEqual(first[1]["code"], "NOT_FRIENDS")
        self.friends("alice", "bob")
        self.assertEqual(self.call("alice", "direct", "bob", "hello", rid=rid), first)
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT count(*) FROM messages").fetchone()[0], 0)
            receipt = db.execute("SELECT response FROM receipts WHERE player=? AND id=?", ("alice", rid)).fetchone()[0]
            self.assertEqual(len(receipt), service.RECEIPT_BYTES)
            self.assertNotIn(b"hello", receipt)

    def test_refuses_legacy_receipt_format_without_modifying_it(self):
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("UPDATE metadata SET version=1")
            db.commit()
        self.assertEqual(self.call("alice", "sync")[0], 429)
        with self.assertRaises(ValueError):
            service.issue(self.db, "newplayer")
        with closing(sqlite3.connect(self.db)) as db:
            self.assertEqual(db.execute("SELECT version FROM metadata").fetchone()[0], 1)

    def test_fake_tls_handshake_has_timeout_and_no_listener_handshake(self):
        server = service.SocialHTTPServer.__new__(service.SocialHTTPServer)
        server.slots = threading.BoundedSemaphore(1)
        self.assertTrue(server.slots.acquire(blocking=False))
        server.tls_context = mock.Mock()
        raw = mock.Mock()
        wrapped = server.tls_context.wrap_socket.return_value
        with mock.patch.object(service.ThreadingHTTPServer, "process_request_thread") as dispatch:
            server.process_request_thread(raw, ("127.0.0.1", 1))
        raw.settimeout.assert_called_once_with(10)
        server.tls_context.wrap_socket.assert_called_once_with(raw, server_side=True, do_handshake_on_connect=False)
        wrapped.do_handshake.assert_called_once_with()
        dispatch.assert_called_once_with(wrapped, ("127.0.0.1", 1))
        self.assertTrue(server.slots.acquire(blocking=False))
        server.slots.release()

    def test_invalid_control_surrogate_and_bidi_text_are_rejected(self):
        for invalid in ["a\x00b", "a\u007fb", "a\u0085b", "a\u202eb", "a\u2066b", "a\ud800b", "a\udfffb", " a", "a\u3000"]:
            body = {"game": self.game, "id": "f" * 32, "op": "direct", "target": "bob", "text": invalid}
            # ASCII 转义可真实覆盖 JSON 中的孤立代理，不依赖终端编码。
            status, raw = service.process(self.db, self.tokens["alice"], json.dumps(body).encode("ascii"), 1000)
            self.assertEqual(status, 400)
            self.assertEqual(json.loads(raw)["code"], "INVALID_TEXT")

    def test_strict_body_limits_and_rate_limit(self):
        for raw in [b'{"game":"x","game":"y"}', b"[]", b"\xff", b"x" * (service.MAX_BODY + 1),
                    json.dumps({"game": self.game, "id": "a" * 32, "op": "sync", "target": "bob"}).encode(),
                    json.dumps({"game": self.game, "id": "a" * 32, "op": "sync", "me": "alice"}).encode()]:
            self.assertGreaterEqual(service.process(self.db, self.tokens["alice"], raw, 1000)[0], 400)
        self.friends("alice", "bob")
        self.assertEqual(self.call("alice", "direct", "bob", "x" * 161)[0], 400)
        for _ in range(12):
            self.assertEqual(self.call("alice", "direct", "bob", "x")[0], 200)
        self.assertEqual(self.call("alice", "direct", "bob", "x")[1]["code"], "RATE_LIMIT")
        self.assertEqual(self.call("alice", "direct", "bob", "x", now=1060)[0], 200)

    def test_recent_messages_are_bounded_and_unicode_response_fits(self):
        self.friends("alice", "bob")
        for i in range(55):
            self.assertEqual(self.call("alice", "direct", "bob", "🌲" * 160, now=1000 + i * 60)[0], 200)
        code, result = self.call("bob", "sync", now=5000)
        self.assertEqual(code, 200)
        self.assertEqual(len(result["messages"]), 50)
        self.assertLessEqual(len(service.encode(result)), service.MAX_RESPONSE)


if __name__ == "__main__":
    unittest.main()
