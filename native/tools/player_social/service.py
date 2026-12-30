#!/usr/bin/env python3
"""独立作品社交开发服务；账号只能由本机操作者签发。"""
import argparse
import hashlib
import hmac
import ipaddress
import json
import pathlib
import re
import secrets
import socket
import sqlite3
import ssl
import sys
import threading
import time
import unicodedata

if __package__:
    from . import live_world, live_explore
else:
    import live_world, live_explore
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

GAME = re.compile(r"[0-9a-f]{64}\Z")
REQUEST = re.compile(r"[0-9a-f]{32}\Z")
PLAYER = re.compile(r"[A-Za-z0-9_-]{1,24}\Z")
TOKEN = re.compile(r"[A-Za-z0-9_-]{43}\Z")
MAX_BODY = 8192
MAX_RESPONSE = 65536
MAX_FRIENDS = 128
MAX_PENDING = 64
MAX_PARTY = 8
MAX_RECEIPTS = 100000
MAX_MESSAGES = 100000
RECEIPT_BYTES = 32
FORMAT_VERSION = 2
OPS = {"world_enter", "world_step", "explore_enter", "explore_step", "sync", "request", "accept", "decline", "remove", "invite", "join", "leave", "direct", "party", "block", "unblock"}
WITH_TARGET = {"request", "accept", "decline", "remove", "invite", "join", "direct", "block", "unblock"}
WITH_TEXT = {"direct", "party"}

SCHEMA = """
CREATE TABLE metadata (game TEXT NOT NULL, version INTEGER NOT NULL);
CREATE TABLE users (player TEXT PRIMARY KEY, token_hash BLOB NOT NULL UNIQUE);
CREATE TABLE requests (sender TEXT NOT NULL, recipient TEXT NOT NULL, PRIMARY KEY(sender, recipient));
CREATE TABLE friends (a TEXT NOT NULL, b TEXT NOT NULL, PRIMARY KEY(a, b));
CREATE TABLE blocks (owner TEXT NOT NULL, target TEXT NOT NULL, PRIMARY KEY(owner, target));
CREATE TABLE teams (team INTEGER PRIMARY KEY AUTOINCREMENT, leader TEXT NOT NULL UNIQUE);
CREATE TABLE members (player TEXT PRIMARY KEY, team INTEGER NOT NULL, joined_seq INTEGER NOT NULL);
CREATE TABLE invites (leader TEXT NOT NULL, target TEXT NOT NULL, PRIMARY KEY(leader, target));
CREATE TABLE messages (seq INTEGER PRIMARY KEY AUTOINCREMENT, sender TEXT NOT NULL,
 recipient TEXT, team INTEGER, text TEXT NOT NULL);
CREATE TABLE receipts (player TEXT NOT NULL, id TEXT NOT NULL, body_hash BLOB NOT NULL,
 status INTEGER NOT NULL, response BLOB NOT NULL, PRIMARY KEY(player, id));
CREATE TABLE limits (player TEXT PRIMARY KEY, window INTEGER NOT NULL, calls INTEGER NOT NULL,
 messages INTEGER NOT NULL);
CREATE INDEX messages_recipient ON messages(recipient, seq);
CREATE INDEX messages_sender ON messages(sender, seq);
CREATE INDEX messages_team ON messages(team, seq);
CREATE INDEX members_team ON members(team);
"""


class Refused(Exception):
    def __init__(self, code, status=400):
        self.code, self.status = code, status
        super().__init__(code)


def connect(path):
    db = sqlite3.connect(path, timeout=5, isolation_level=None)
    db.execute("PRAGMA busy_timeout=5000")
    return db


def initialize(path, game):
    if not GAME.fullmatch(game):
        raise ValueError("INVALID_GAME")
    # 排他创建，避免把错误配置写入已有数据库。
    with open(path, "xb"):
        pass
    db = connect(path)
    try:
        db.executescript("BEGIN IMMEDIATE;\n" + SCHEMA)
        db.execute("INSERT INTO metadata(game,version) VALUES (?,?)", (game, FORMAT_VERSION))
        db.commit()
    finally:
        db.close()


def bind(path, raw):
    # 仅由本机管理者提供原作品的确切序列化字节。数据库仅持有数值投影。
    if not 1 <= len(raw) <= 262144:
        raise ValueError("INVALID_SPEC")
    spec = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique)
    if spec.get("mode") == "explore":
        world = spec["world"]
        profile = dict(map=[world["seed"], world["radius"], world["goal"]])
        if not live_explore.valid(profile["map"]):
            raise ValueError("INVALID_MAP")
    else:
        profile = live_world.course(spec)
    db = connect_existing(path)
    try:
        db.execute("BEGIN IMMEDIATE")
        if _database_game(db) != hashlib.sha256(raw).hexdigest():
            raise ValueError("GAME_MISMATCH")
        db.execute("CREATE TABLE IF NOT EXISTS live_pin(game TEXT PRIMARY KEY, profile TEXT)")
        db.execute("INSERT OR REPLACE INTO live_pin VALUES (?,?)", (_database_game(db), json.dumps(profile)))
        db.commit()
    finally:
        db.close()


def issue(path, player):
    if not PLAYER.fullmatch(player):
        raise ValueError("INVALID_PLAYER")
    db = connect_existing(path)
    try:
        db.execute("BEGIN IMMEDIATE")
        _database_game(db)
        if db.execute("SELECT 1 FROM users WHERE player=?", (player,)).fetchone():
            raise ValueError("PLAYER_EXISTS")
        token = secrets.token_urlsafe(32)
        digest = hashlib.sha256(token.encode("ascii")).digest()
        db.execute("INSERT INTO users(player,token_hash) VALUES (?,?)", (player, digest))
        db.commit()
        return token
    except Exception:
        db.rollback()
        raise
    finally:
        db.close()


def connect_existing(path):
    # 运行和签发必须打开现有文件，避免路径错误时静默新建数据库。
    uri = pathlib.Path(path).resolve().as_uri() + "?mode=rw"
    db = sqlite3.connect(uri, uri=True, timeout=5, isolation_level=None)
    db.execute("PRAGMA busy_timeout=5000")
    return db


def _database_game(db):
    # 旧版收据可能含历史聊天快照，不能当成新版固定长度确认继续使用。
    row = db.execute("SELECT game,version FROM metadata").fetchone()
    if not row or row[1] != FORMAT_VERSION or not isinstance(row[0], str) or not GAME.fullmatch(row[0]):
        raise ValueError("DATABASE_VERSION")
    return row[0]


def _receipt(code=""):
    data = code.encode("ascii")
    if len(data) > RECEIPT_BYTES or (code and not re.fullmatch(r"[A-Z_]+", code)):
        raise ValueError("INVALID_RECEIPT")
    return data.ljust(RECEIPT_BYTES, b"\0")


def _unique(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError("duplicate key")
        obj[key] = value
    return obj


def parse_body(raw):
    if not isinstance(raw, bytes) or not 1 <= len(raw) <= MAX_BODY:
        raise Refused("BODY_SIZE", 413)
    try:
        body = json.loads(raw.decode("utf-8"), object_pairs_hook=_unique,
                          parse_constant=lambda _: (_ for _ in ()).throw(ValueError()))
    except (UnicodeDecodeError, ValueError, RecursionError):
        raise Refused("INVALID_JSON") from None
    if not isinstance(body, dict) or not {"game", "id", "op"}.issubset(body):
        raise Refused("INVALID_BODY")
    game, rid, op = body["game"], body["id"], body["op"]
    if not isinstance(game, str) or not GAME.fullmatch(game) or not isinstance(rid, str) or not REQUEST.fullmatch(rid) or not isinstance(op, str) or op not in OPS:
        raise Refused("INVALID_BODY")
    if op in {"world_enter", "world_step", "explore_enter", "explore_step"}:
        _world_input(body)
        return body
    required = {"game", "id", "op"} | ({"target"} if op in WITH_TARGET else set()) | ({"text"} if op in WITH_TEXT else set())
    if set(body) != required:
        raise Refused("INVALID_FIELDS")
    if op in WITH_TARGET and (not isinstance(body["target"], str) or not PLAYER.fullmatch(body["target"])):
        raise Refused("INVALID_TARGET")
    if op in WITH_TEXT:
        text = body["text"]
        if not isinstance(text, str) or not 1 <= len(text) <= 160 or not all(_safe_character(c) for c in text) or not text.strip() or text != text.strip():
            raise Refused("INVALID_TEXT")
    return body


def _safe_character(char):
    code = ord(char)
    # 显式拒绝控制字符、孤立代理和双向控制，避免依赖字体或终端呈现方式。
    return (char.isprintable() and unicodedata.category(char) not in {"Cc", "Cs"}
            and code not in {0x061C, 0x200E, 0x200F}
            and not 0x202A <= code <= 0x202E
            and not 0x2066 <= code <= 0x2069)


def encode(value):
    raw = json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False).encode("utf-8")
    if len(raw) > MAX_RESPONSE:
        raise Refused("RESPONSE_SIZE", 409)
    return raw


def _blocked(db, a, b):
    return db.execute("SELECT 1 FROM blocks WHERE (owner=? AND target=?) OR (owner=? AND target=?)", (a, b, b, a)).fetchone() is not None


def _friends(db, a, b):
    a, b = sorted((a, b))
    return db.execute("SELECT 1 FROM friends WHERE a=? AND b=?", (a, b)).fetchone() is not None


def _world_input(body):
    """同一端点下的实时通道有独立的序号、节流和幂等域。"""
    op = body["op"]
    expected = {"game", "id", "op"}
    if op == "explore_enter":
        if set(body) != expected | {"map"} or not live_explore.valid(body["map"]):
            raise Refused("INVALID_MAP")
    elif op == "explore_step":
        if (set(body) != expected | {"room", "lease", "seq", "dx", "dz"}
                or any(not isinstance(body[k], str) or not REQUEST.fullmatch(body[k]) for k in ("room", "lease"))
                or any(type(body[k]) is not int for k in ("dx", "dz", "seq"))
                or not 1 <= body["seq"] <= 2**31 - 1 or max(abs(body["dx"]), abs(body["dz"])) > 1000):
            raise Refused("INVALID_INPUT")
    elif op == "world_enter":
        if set(body) - {"routes"} != expected | {"levels"} or not live_world.profiles(body["levels"]):
            raise Refused("INVALID_LEVELS")
        body.setdefault("routes", [[] for _ in body["levels"]])
        if not live_world.valid_routes(body["routes"], len(body["levels"])):
            raise Refused("INVALID_ROUTES")
    elif (set(body) - {"choice"} != expected | {"room", "lease", "seq", "level", "axis", "jump"}
          or type(body.get("choice", 0)) is not int or not 0 <= body.get("choice", 0) <= 2
          or any(not isinstance(body[k], str) or not REQUEST.fullmatch(body[k]) for k in ("room", "lease"))
          or any(type(body[k]) is not int for k in ("axis", "seq", "level"))
          or abs(body["axis"]) > 1 or not 1 <= body["seq"] <= 2**31 - 1
          or not 0 <= body["level"] < 32 or type(body["jump"]) is not bool):
        raise Refused("INVALID_INPUT")


def _world(db, me, body, now, digest):
    # 旧数据库首次联机时增量建表；不修改社交收据、不把逐帧输入写入聊天记录。
    db.execute("CREATE TABLE IF NOT EXISTS live_limits(player TEXT PRIMARY KEY, window INTEGER, calls INTEGER)")
    db.execute("CREATE TABLE IF NOT EXISTS live_rooms(team INTEGER PRIMARY KEY, state TEXT NOT NULL)")
    window = now // 1000
    used = _count(db, "SELECT COALESCE(MAX(calls),0) FROM live_limits WHERE player=? AND window=?", (me, window))
    if used >= 24:
        raise Refused("WORLD_RATE", 429)
    db.execute("INSERT OR REPLACE INTO live_limits VALUES (?,?,?)", (me, window, used + 1))
    row = db.execute("SELECT m.team,t.leader FROM members m JOIN teams t ON t.team=m.team WHERE m.player=?", (me,)).fetchone()
    if not row:
        raise Refused("NOT_IN_PARTY", 403)
    team, leader = row
    names = [leader] + [p for (p,) in db.execute("SELECT player FROM members WHERE team=? AND player<>? ORDER BY player", (team, leader))]
    if not 2 <= len(names) <= MAX_PARTY:
        raise Refused("NEED_TEAM", 409)
    saved = db.execute("SELECT state FROM live_rooms WHERE team=?", (team,)).fetchone()
    w = json.loads(saved[0]) if saved else None
    entering = body["op"].endswith("_enter")
    explore = body["op"].startswith("explore_")
    if entering:
        db.execute("CREATE TABLE IF NOT EXISTS live_pin(game TEXT PRIMARY KEY, profile TEXT)")
        pin = db.execute("SELECT profile FROM live_pin WHERE game=?", (body["game"],)).fetchone()
        if not pin:
            raise Refused("COURSE_UNBOUND", 409)
        profile = {k: body[k] for k in (("map",) if explore else ("levels", "routes"))}
        if json.loads(pin[0]) != profile:
            raise Refused("COURSE_MISMATCH", 409)
        db.execute("CREATE TABLE IF NOT EXISTS live_joins(player TEXT,id TEXT,PRIMARY KEY(player,id))")
        if db.execute("SELECT 1 FROM live_joins WHERE player=? AND id=?", (me, body["id"])).fetchone():
            if not w or w["players"].get(me, {}).get("rid") != body["id"]:
                raise Refused("ENTER_STALE", 409)
        else:
            if _count(db, "SELECT count(*) FROM live_joins WHERE player=?", (me,)) >= MAX_RECEIPTS:
                raise Refused("RECEIPT_LIMIT", 429)
            db.execute("INSERT INTO live_joins VALUES (?,?)", (me, body["id"]))
    if not w and not entering:
        raise Refused("ROOM_CHANGED", 409)
    if not w:
        w = dict(room=secrets.token_hex(16), tick=0, level=0, letters=0, choosing=False,
                 won=False, time=now, carry=0, players={}, **profile)
        if explore:
            w.update(goals=live_explore.targets(w["map"]), collected=[])
        for name in names:
            p = dict(seen=-5000, seq=0, lease="", rid="", last="")
            if explore:
                p.update(x=0, y=0, vx=0, vy=0, intent=0)
            else:
                live_world.spawn(p, live_world.deck(body["levels"][0], 0))
            w["players"][name] = p
    if names != list(w["players"]) or explore != ("map" in w) or "choosing" not in w:
        raise Refused("ROOM_CHANGED", 409)
    p = w["players"][me]
    now = max(now, w["time"])
    if entering:
        if any(w.get(k) != v for k, v in profile.items()):
            raise Refused("COURSE_MISMATCH", 409)
    elif w["room"] != body["room"] or p["lease"] != body["lease"]:
        raise Refused("ROOM_CHANGED", 409)
    # 每个分支选择是一次不可重复的队伍操作。即便后面的心跳已覆盖上次请求，也不允许
    # 用同一业务号另选一条路线或在下一关继续复用。房间仅有向前出口，最多 32 条。
    decision = w.get("decisions", {}).get(body["id"]) if me == leader else None
    if decision is not None and decision["digest"] != digest:
        raise Refused("ID_CONFLICT", 409)
    repeated = body["id"] == p["rid"]
    if repeated:
        if explore:
            live_explore.restore_zones(w)
        if digest != p["last"]:
            raise Refused("ID_CONFLICT", 409)
    else:
        if not entering and body["seq"] != p["seq"] + 1:
            raise Refused("INPUT_STALE", 409)
        # 不能把提前提交的未来关卡操作，借本次服务器推进套到刚刷新的出口上。
        if not entering and not explore and body["level"] > w["level"]:
            raise Refused("INPUT_STALE", 409)
        if body.get("choice") and not w["choosing"]:
            raise Refused("INVALID_CHOICE", 409)
        if explore:
            live_explore.advance(w, now)
        else:
            live_world.advance(w, now)
        if entering:
            p.update(lease=secrets.token_hex(16), seq=0, intent=0, buffer=0)
        else:
            p["seq"] += 1
            ready = all(now - player["seen"] <= 2500 for player in w["players"].values())
            choice = body.get("choice", 0)
            if choice:
                if (me != leader or not w["choosing"] or body["level"] != w["level"]
                        or choice > len(w["routes"][w["level"]])):
                    raise Refused("INVALID_CHOICE", 409)
                if not ready:
                    raise Refused("TEAM_PAUSED", 409)
                # 队长只能确认当前租约下已收到的选路窗口，不能根据另一成员的进度盲选。
                if p.get("branchAt") != w["level"]:
                    raise Refused("INVALID_CHOICE", 409)
                target = w["routes"][w["level"]][choice - 1]
                w.setdefault("decisions", {})[body["id"]] = dict(
                    digest=digest, source=w["level"]+1, target=target, tick=w["tick"], slot=0)
                live_world.transition(w, target)
            elif ready and not w["won"] and not w["choosing"]:
                if explore:
                    p.update(vx=body["dx"], vy=body["dz"], intent=15)
                elif body["level"] == w["level"]:
                    p.update(vx=body["axis"], intent=15)
                    if body["jump"]:
                        p["buffer"] = w["levels"][w["level"]][7] + 1
        p.update(seen=now, rid=body["id"], last=digest)
    # 重放可能拿到更新的权威快照，只登记这次实际发出的选路窗口，不续心跳、不再模拟。
    branch = w["level"] if w["choosing"] else None
    if not repeated or (not explore and p.get("branchAt") != branch):
        if not explore:
            p["branchAt"] = branch
        db.execute("INSERT OR REPLACE INTO live_rooms VALUES (?,?)", (team, json.dumps(w, separators=(",", ":"))))
    if explore:
        return encode(dict(ok=True, id=body["id"], me=me, game=body["game"], room=w["room"], lease=p["lease"],
                           seq=p["seq"], map=w["map"], tick=w["tick"], won=w["won"], collected=w["collected"],
                           players=[dict(id=name, x=q["x"], z=q["y"], online=now-q["seen"] <= 2500)
                                    for name, q in w["players"].items()]))
    players = [{"id": name, "x": q["x"], "y": q["y"], "online": now - q["seen"] <= 2500}
               for name, q in w["players"].items()]
    return encode(dict(ok=True, id=body["id"], me=me, game=body["game"], room=w["room"], lease=p["lease"],
                       seq=p["seq"], levels=w["levels"], level=w["level"], tick=w["tick"], won=w["won"],
                       letters=w["letters"], players=players, routes=w["routes"], choosing=w["choosing"]))


def _invalidate_room(db, team):
    # 组队成员变化或屏蔽使本轮立即失效，退队后再次加入也不能复用原租约。
    if db.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='live_rooms'").fetchone():
        db.execute("DELETE FROM live_rooms WHERE team=?", (team,))


def _leave(db, player):
    row = db.execute("SELECT team FROM members WHERE player=?", (player,)).fetchone()
    if not row:
        return
    team = row[0]
    _invalidate_room(db, team)
    leader = db.execute("SELECT leader FROM teams WHERE team=?", (team,)).fetchone()[0]
    if leader == player:
        # 队长离开时整体解散，旧队聊不会进入后来创建的队伍。
        db.execute("DELETE FROM invites WHERE leader=?", (leader,))
        db.execute("DELETE FROM members WHERE team=?", (team,))
        db.execute("DELETE FROM teams WHERE team=?", (team,))
    else:
        db.execute("DELETE FROM members WHERE player=?", (player,))


def _count(db, sql, args):
    return db.execute(sql, args).fetchone()[0]


def _mutate(db, me, body):
    op, target = body["op"], body.get("target")
    if target is not None:
        if target == me or not db.execute("SELECT 1 FROM users WHERE player=?", (target,)).fetchone():
            raise Refused("TARGET_UNAVAILABLE", 404)
        if op not in {"block", "unblock"} and _blocked(db, me, target):
            raise Refused("TARGET_UNAVAILABLE", 403)
    if op == "sync":
        return
    if op == "request":
        if _friends(db, me, target):
            raise Refused("ALREADY_FRIENDS", 409)
        if _count(db, "SELECT count(*) FROM requests WHERE sender=?", (me,)) >= MAX_PENDING or _count(db, "SELECT count(*) FROM requests WHERE recipient=?", (target,)) >= MAX_PENDING:
            raise Refused("REQUEST_LIMIT", 409)
        db.execute("INSERT OR IGNORE INTO requests VALUES (?,?)", (me, target))
    elif op in {"accept", "decline"}:
        if not db.execute("SELECT 1 FROM requests WHERE sender=? AND recipient=?", (target, me)).fetchone():
            raise Refused("REQUEST_MISSING", 409)
        if op == "accept":
            for p in (me, target):
                if _count(db, "SELECT count(*) FROM friends WHERE a=? OR b=?", (p, p)) >= MAX_FRIENDS:
                    raise Refused("FRIEND_LIMIT", 409)
            db.execute("INSERT OR IGNORE INTO friends VALUES (?,?)", tuple(sorted((me, target))))
        db.execute("DELETE FROM requests WHERE (sender=? AND recipient=?) OR (sender=? AND recipient=?)", (me, target, target, me))
    elif op == "remove":
        db.execute("DELETE FROM friends WHERE a=? AND b=?", tuple(sorted((me, target))))
        db.execute("DELETE FROM invites WHERE (leader=? AND target=?) OR (leader=? AND target=?)", (me, target, target, me))
    elif op == "invite":
        if not _friends(db, me, target):
            raise Refused("NOT_FRIENDS", 403)
        row = db.execute("SELECT team FROM members WHERE player=?", (me,)).fetchone()
        if row:
            team = row[0]
            if db.execute("SELECT leader FROM teams WHERE team=?", (team,)).fetchone()[0] != me:
                raise Refused("NOT_LEADER", 403)
        else:
            db.execute("INSERT INTO teams(leader) VALUES (?)", (me,))
            team = db.execute("SELECT last_insert_rowid()").fetchone()[0]
            seq = db.execute("SELECT COALESCE(MAX(seq),0) FROM messages").fetchone()[0]
            db.execute("INSERT INTO members VALUES (?,?,?)", (me, team, seq))
        if db.execute("SELECT 1 FROM members WHERE player=?", (target,)).fetchone():
            raise Refused("ALREADY_IN_PARTY", 409)
        if _count(db, "SELECT count(*) FROM members WHERE team=?", (team,)) >= MAX_PARTY or _count(db, "SELECT count(*) FROM invites WHERE target=?", (target,)) >= MAX_PENDING or _count(db, "SELECT count(*) FROM invites WHERE leader=?", (me,)) >= MAX_PENDING:
            raise Refused("PARTY_LIMIT", 409)
        db.execute("INSERT OR IGNORE INTO invites VALUES (?,?)", (me, target))
    elif op == "join":
        if not db.execute("SELECT 1 FROM invites WHERE leader=? AND target=?", (target, me)).fetchone() or not _friends(db, me, target):
            raise Refused("INVITE_MISSING", 409)
        if db.execute("SELECT 1 FROM members WHERE player=?", (me,)).fetchone():
            raise Refused("ALREADY_IN_PARTY", 409)
        row = db.execute("SELECT team FROM teams WHERE leader=?", (target,)).fetchone()
        if not row:
            raise Refused("INVITE_MISSING", 409)
        team = row[0]
        members = db.execute("SELECT player FROM members WHERE team=?", (team,)).fetchall()
        if len(members) >= MAX_PARTY:
            raise Refused("PARTY_LIMIT", 409)
        if any(_blocked(db, me, p[0]) for p in members):
            raise Refused("TARGET_UNAVAILABLE", 403)
        seq = db.execute("SELECT COALESCE(MAX(seq),0) FROM messages").fetchone()[0]
        _invalidate_room(db, team)
        db.execute("INSERT INTO members VALUES (?,?,?)", (me, team, seq))
        db.execute("DELETE FROM invites WHERE target=?", (me,))
    elif op == "leave":
        _leave(db, me)
    elif op in {"direct", "party"}:
        if op == "direct":
            if not _friends(db, me, target):
                raise Refused("NOT_FRIENDS", 403)
            db.execute("INSERT INTO messages(sender,recipient,team,text) VALUES (?,?,NULL,?)", (me, target, body["text"]))
        else:
            row = db.execute("SELECT team FROM members WHERE player=?", (me,)).fetchone()
            if not row:
                raise Refused("NOT_IN_PARTY", 409)
            db.execute("INSERT INTO messages(sender,recipient,team,text) VALUES (?,NULL,?,?)", (me, row[0], body["text"]))
        # 有界历史；保留的序号仍单调，加入时的可见边界不回退。
        db.execute("DELETE FROM messages WHERE seq <= (SELECT COALESCE(MAX(seq),0)-? FROM messages)", (MAX_MESSAGES,))
    elif op == "block":
        already = db.execute("SELECT 1 FROM blocks WHERE owner=? AND target=?", (me, target)).fetchone()
        if _count(db, "SELECT count(*) FROM blocks WHERE owner=?", (me,)) >= MAX_FRIENDS and not already:
            raise Refused("BLOCK_LIMIT", 409)
        db.execute("INSERT OR IGNORE INTO blocks VALUES (?,?)", (me, target))
        db.execute("DELETE FROM friends WHERE a=? AND b=?", tuple(sorted((me, target))))
        db.execute("DELETE FROM requests WHERE (sender=? AND recipient=?) OR (sender=? AND recipient=?)", (me, target, target, me))
        db.execute("DELETE FROM invites WHERE (leader=? AND target=?) OR (leader=? AND target=?)", (me, target, target, me))
        if db.execute("SELECT 1 FROM members a JOIN members b ON a.team=b.team WHERE a.player=? AND b.player=?", (me, target)).fetchone():
            _leave(db, me)
    elif op == "unblock":
        db.execute("DELETE FROM blocks WHERE owner=? AND target=?", (me, target))


def _snapshot(db, game, me, rid):
    friends = [b if a == me else a for a, b in db.execute("SELECT a,b FROM friends WHERE a=? OR b=? ORDER BY a,b", (me, me))]
    requests = [r[0] for r in db.execute("SELECT sender FROM requests WHERE recipient=? ORDER BY sender", (me,))]
    invites = [r[0] for r in db.execute("SELECT leader FROM invites WHERE target=? ORDER BY leader", (me,))]
    blocked = [r[0] for r in db.execute("SELECT target FROM blocks WHERE owner=? ORDER BY target", (me,))]
    row = db.execute("SELECT m.team,m.joined_seq,t.leader FROM members m JOIN teams t ON t.team=m.team WHERE m.player=?", (me,)).fetchone()
    team, joined, party = None, 0, []
    if row:
        team, joined, leader = row
        party = [leader] + [p[0] for p in db.execute("SELECT player FROM members WHERE team=? AND player<>? ORDER BY player", (team, leader))]
    # 两端任一方屏蔽时都不向当前用户展示历史消息。
    rows = db.execute("""SELECT seq,sender,COALESCE(recipient,''),text FROM messages m
      WHERE ((m.team IS NULL AND (m.sender=? OR m.recipient=?))
         OR (m.team=? AND m.seq>?))
      AND NOT EXISTS (SELECT 1 FROM blocks b WHERE
          (b.owner=? AND b.target=CASE WHEN m.sender=? THEN m.recipient ELSE m.sender END)
          OR (b.target=? AND b.owner=CASE WHEN m.sender=? THEN m.recipient ELSE m.sender END))
      ORDER BY seq DESC LIMIT 50""", (me, me, team, joined, me, me, me, me)).fetchall()
    messages = [{"seq": s, "from": f, "to": t, "text": text} for s, f, t, text in reversed(rows)]
    return {"ok": True, "id": rid, "game": game, "me": me, "friends": sorted(friends),
            "requests": requests, "invites": invites, "party": party, "blocked": blocked, "messages": messages}


def _rate(db, player, is_message, now):
    row = db.execute("SELECT window,calls,messages FROM limits WHERE player=?", (player,)).fetchone()
    window = now // 60
    calls, messages = (row[1], row[2]) if row and row[0] == window else (0, 0)
    if calls >= 120 or (is_message and messages >= 12):
        raise Refused("RATE_LIMIT", 429)
    db.execute("INSERT OR REPLACE INTO limits VALUES (?,?,?,?)", (player, window, calls + 1, messages + int(is_message)))


def process(path, token, raw, now=None):
    """返回 HTTP 状态和规范 JSON 字节；只从凭证取得当前玩家。"""
    try:
        if not isinstance(token, str) or not TOKEN.fullmatch(token):
            raise Refused("UNAUTHORIZED", 401)
        body = parse_body(raw)
        digest = hashlib.sha256(token.encode("ascii")).digest()
        body_hash = hashlib.sha256(json.dumps(body, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode("utf-8")).digest()
        db = connect_existing(path)
        try:
            db.execute("BEGIN IMMEDIATE")
            row = db.execute("SELECT player FROM users WHERE token_hash=?", (digest,)).fetchone()
            if not row:
                raise Refused("UNAUTHORIZED", 401)
            me = row[0]
            game = _database_game(db)
            if not hmac.compare_digest(game, body["game"]):
                raise Refused("GAME_MISMATCH", 403)
            if body["op"] in {"world_enter", "world_step", "explore_enter", "explore_step"}:
                millis = int((time.time() if now is None else now) * 1000)
                live = _world(db, me, body, millis, body_hash.hex())
                db.commit()
                return 200, live
            prior = db.execute("SELECT body_hash,status,response FROM receipts WHERE player=? AND id=?", (me, body["id"])).fetchone()
            if prior:
                if not hmac.compare_digest(prior[0], body_hash):
                    raise Refused("ID_CONFLICT", 409)
            _rate(db, me, body["op"] in WITH_TEXT, int(time.time()) if now is None else now)
            if prior:
                # 幂等只重放固定的执行结果；成功时以当前权限重新构造快照。
                stored = prior[2]
                if not isinstance(stored, bytes) or len(stored) != RECEIPT_BYTES:
                    raise ValueError("INVALID_RECEIPT")
                if prior[1] == 200:
                    if stored != _receipt():
                        raise ValueError("INVALID_RECEIPT")
                    response = encode(_snapshot(db, game, me, body["id"]))
                else:
                    code = stored.rstrip(b"\0").decode("ascii")
                    if not 400 <= prior[1] < 500 or _receipt(code) != stored or not code:
                        raise ValueError("INVALID_RECEIPT")
                    response = encode({"ok": False, "code": code})
                db.commit()
                return prior[1], response
            if body["op"] == "sync":
                # 只读同步不创建幂等收据，同一个 ID 也始终返回当前状态。
                response = encode(_snapshot(db, game, me, body["id"]))
                db.commit()
                return 200, response
            if _count(db, "SELECT count(*) FROM receipts WHERE player=?", (me,)) >= MAX_RECEIPTS:
                raise Refused("RECEIPT_LIMIT", 429)
            db.execute("SAVEPOINT operation")
            try:
                _mutate(db, me, body)
                response = encode(_snapshot(db, game, me, body["id"]))
                status = 200
                receipt = _receipt()
                db.execute("RELEASE operation")
            except Refused as exc:
                db.execute("ROLLBACK TO operation")
                db.execute("RELEASE operation")
                status, response = exc.status, encode({"ok": False, "code": exc.code})
                receipt = _receipt(exc.code)
            db.execute("INSERT INTO receipts VALUES (?,?,?,?,?)", (me, body["id"], body_hash, status, receipt))
            db.commit()
            return status, response
        except Exception:
            db.rollback()
            raise
        finally:
            db.close()
    except Refused as exc:
        return exc.status, encode({"ok": False, "code": exc.code})
    except (sqlite3.Error, OSError, ValueError, UnicodeError):
        return 429, encode({"ok": False, "code": "SERVICE_UNAVAILABLE"})


class Handler(BaseHTTPRequestHandler):
    server_version = "GameGenSocial"
    sys_version = ""

    def log_message(self, format, *args):
        # 不记录 Authorization、正文或请求路径。
        pass

    def setup(self):
        super().setup()
        # 限制客户端长时间占用连接；不改动服务端的系统网络配置。
        self.connection.settimeout(10)
        # 不仅限制空闲：即使客户端持续缓慢发送，也限制整次读取的墙钟时间。
        self.deadline = threading.Timer(20, self._expire)
        self.deadline.daemon = True
        self.deadline.start()

    def _expire(self):
        try:
            self.connection.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass

    def finish(self):
        self.deadline.cancel()
        super().finish()

    def _method_not_allowed(self):
        data = encode({"ok": False, "code": "METHOD_NOT_ALLOWED"})
        self.send_response(405)
        self.send_header("Allow", "POST")
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    do_GET = _method_not_allowed
    do_HEAD = _method_not_allowed
    do_PUT = _method_not_allowed
    do_PATCH = _method_not_allowed
    do_DELETE = _method_not_allowed

    def do_POST(self):
        try:
            if self.path != "/v1/social":
                raise Refused("NOT_FOUND", 404)
            if len(self.headers.get_all("Authorization", [])) != 1 or len(self.headers.get_all("Content-Length", [])) != 1 or self.headers.get("Transfer-Encoding") is not None:
                raise Refused("INVALID_HEADERS")
            authorization = self.headers["Authorization"]
            if not authorization.startswith("Bearer "):
                raise Refused("UNAUTHORIZED", 401)
            length = self.headers["Content-Length"]
            if not length.isascii() or not length.isdecimal() or len(length) > 5:
                raise Refused("BODY_SIZE", 413)
            size = int(length)
            if not 1 <= size <= MAX_BODY:
                raise Refused("BODY_SIZE", 413)
            if self.headers.get_content_type() != "application/json":
                raise Refused("CONTENT_TYPE", 415)
            raw = self.rfile.read(size)
            status, data = process(self.server.database, authorization[7:], raw)
        except Refused as exc:
            status, data = exc.status, encode({"ok": False, "code": exc.code})
        except (OSError, TimeoutError):
            self.close_connection = True
            return
        except Exception:
            # 不回显异常和输入，以免暴露授权头、私聊或请求正文。
            status, data = 429, encode({"ok": False, "code": "SERVICE_UNAVAILABLE"})
        self.send_response(status)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(data)


class SocialHTTPServer(ThreadingHTTPServer):
    def __init__(self, address, handler):
        super().__init__(address, handler)
        self.tls_context = None
        self.slots = threading.BoundedSemaphore(64)

    def handle_error(self, request, client_address):
        # socketserver 默认打印完整异常；这里不记录可能包含私密数据的内容。
        pass

    def process_request(self, request, client_address):
        if not self.slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, client_address)
        except Exception:
            self.slots.release()
            self.shutdown_request(request)

    def process_request_thread(self, request, client_address):
        try:
            if self.tls_context is not None:
                # 握手放在有上限的工作线程，不能阻塞主监听的 accept。
                request.settimeout(10)
                request = self.tls_context.wrap_socket(request, server_side=True, do_handshake_on_connect=False)
                request.do_handshake()
            super().process_request_thread(request, client_address)
        except Exception:
            self.shutdown_request(request)
        finally:
            self.slots.release()


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    init = sub.add_parser("init")
    init.add_argument("--db", required=True)
    init.add_argument("--game", required=True)
    pin = sub.add_parser("bind")
    pin.add_argument("--db", required=True)
    pin.add_argument("--spec", required=True)
    grant = sub.add_parser("issue")
    grant.add_argument("--db", required=True)
    grant.add_argument("--player", required=True)
    serve = sub.add_parser("serve")
    serve.add_argument("--db", required=True)
    serve.add_argument("--host", default="127.0.0.1")
    serve.add_argument("--port", type=int, default=8443)
    serve.add_argument("--cert")
    serve.add_argument("--key")
    args = parser.parse_args()
    try:
        if args.command == "init":
            initialize(args.db, args.game)
        elif args.command == "bind":
            with open(args.spec, "rb") as source:
                bind(args.db, source.read(262145))
        elif args.command == "issue":
            print(issue(args.db, args.player))
        else:
            if bool(args.cert) != bool(args.key) or not 1 <= args.port <= 65535:
                raise ValueError("INVALID_LISTENER")
            address = ipaddress.ip_address(args.host)
            if address.version != 4 or (not address.is_loopback and not args.cert):
                raise ValueError("TLS_REQUIRED")
            db = connect_existing(args.db)
            try:
                _database_game(db)
            finally:
                db.close()
            server = SocialHTTPServer((args.host, args.port), Handler)
            server.database = args.db
            if args.cert:
                context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
                context.load_cert_chain(args.cert, args.key)
                server.tls_context = context
            try:
                server.serve_forever()
            finally:
                server.server_close()
    except Exception as exc:
        # 不输出异常详情，避免泄露凭证或用户消息。
        print(type(exc).__name__ + ": operation failed", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
