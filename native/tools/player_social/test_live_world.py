"""通过真实社交协议驱动服务器固定步，测试时钟由调用方显式推进。"""
import json
import pathlib
from contextlib import closing
import tempfile
import unittest

import service


class TeamWorld(unittest.TestCase):
    levels = [[2, 0, 400, 0, 186, 2, 0, 6]]

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.path = pathlib.Path(tmp.name) / "players.db"
        spec = getattr(self,"spec",b'{"title":"Bridge","genre":5,"view":"Side","seed":0,"difficulty":1,"length":2,"parameters":{"platformGap":400,"pickups":2}}')
        self.game = service.hashlib.sha256(spec).hexdigest()
        service.initialize(self.path, self.game)
        service.bind(self.path, spec)
        self.tokens = {i: service.issue(self.path, i) for i in ("a", "b", "c")}
        self.n = 0
        self.millis = 1000000
        self.view = {}
        for player, op, target in [("a", "request", "b"), ("b", "accept", "a"),
                                   ("a", "invite", "b"), ("b", "join", "a")]:
            self.call(player, op, target=target)

    def call(self, who, op, *, status=200, **kv):
        self.n += 1
        payload = {"op": op, "id": f"{self.n:032x}", "game": self.game, **kv}
        code, raw = service.process(self.path, self.tokens[who], json.dumps(payload).encode(), self.millis / 1000)
        reply = json.loads(raw)
        self.assertEqual(code, status, reply.get("code"))
        if status == 200 and op.startswith("world_"):
            self.assertEqual(who, reply["me"])
            self.assertEqual(payload["id"], reply["id"])
            self.assertEqual(self.levels, reply["levels"])
            self.view[who] = reply
        return reply

    def enter(self):
        a, b = [self.call(who, "world_enter", levels=self.levels) for who in ("a", "b")]
        self.assertEqual(a["room"], b["room"])
        self.assertNotEqual(a["lease"], b["lease"])
        self.assertFalse(a["players"][1]["online"])

    def controls(self, who):
        v = self.view[who]
        return dict(room=v["room"], lease=v["lease"], level=v["level"], seq=v["seq"] + 1, axis=0, jump=False)

    def step(self, who, **overrides):
        return self.call(who, "world_step", **{**self.controls(who), **overrides})

    def drive(self, axis, jump=False):
        a, b = [self.step(who, axis=axis, jump=jump) for who in ("a", "b")]
        for key in ("tick", "level", "won", "players", "letters"):
            self.assertEqual(a[key], b[key])
        self.millis += 100
        return a

    def test_two_players_reach_goal_through_live_inputs_and_share_letters(self):
        self.enter()
        self.drive(1)
        self.drive(1)
        for j in range(3):
            for k in range(8):
                frame = self.drive(int(k < 4), k == 0)
            if j < 2:
                self.assertEqual(frame["letters"], (1 << (j + 1)) - 1)
                self.assertFalse(frame["won"])
        self.assertEqual(frame["letters"], 3)
        self.assertTrue(frame["won"])
        self.assertTrue(all(p["x"] >= 7650 for p in frame["players"]))
        self.assertEqual(frame["tick"], self.drive(1)["tick"])

    def test_authority_dedup_resync_party_boundaries(self):
        self.enter()
        for bad in [{"x": 100}, {"won": True}, {"axis": 2}, {"level": True}, {"seq": False}, {"jump": 1}]:
            self.step("a", status=400, **bad)
        self.call("c", "world_enter", levels=self.levels, status=403)
        self.call("c", "world_step", status=403, **self.controls("a"))
        self.step("a", game="8"*64, status=403)
        self.step("a", lease=self.view["b"]["lease"], status=409)
        self.step("a", seq=10, status=409)
        first = self.step("a", axis=1)
        self.assertEqual(first, self.step("a", seq=1, axis=1, id=first["id"]))
        self.step("a", seq=1, axis=-1, id=first["id"], status=409)
        self.millis += 100
        v = self.step("b")
        self.assertGreater(v["players"][0]["x"], v["players"][1]["x"])
        old = self.controls("a")
        self.millis += 3000
        waiting = self.step("b")
        self.assertEqual(waiting["tick"], v["tick"])
        self.assertFalse(waiting["players"][0]["online"])
        restored = self.call("a", "world_enter", levels=self.levels)
        self.assertEqual(restored["players"][0]["x"], v["players"][0]["x"])
        self.assertNotEqual(old["lease"], restored["lease"])
        self.call("a", "world_step", status=409, **old)
        self.call("b", "block", target="a")
        self.step("a", status=409)
        self.step("b", status=403)

    def authority(self):
        # 只读本用例临时库，确认两个客户端所见投影对应同一个已提交的房间。
        with closing(service.connect_existing(self.path)) as db:
            return json.loads(db.execute("SELECT state FROM live_rooms").fetchone()[0])

    def test_four_players_claim_each_letter_once_and_recover_after_timeout(self):
        self.tokens["d"] = service.issue(self.path, "d")
        for who in ("c", "d"):
            self.call("a", "request", target=who)
            self.call(who, "accept", target="a")
            self.call("a", "invite", target=who)
            self.call(who, "join", target="a")
        party = ("a", "b", "c", "d")
        for who in party:
            self.call(who, "world_enter", levels=self.levels)
        def batch(axis, jump=False):
            frames = [self.step(who, axis=axis, jump=jump) for who in party]
            for f in frames[1:]:
                for key in ("tick", "letters", "players", "level", "won", "room"):
                    self.assertEqual(f[key], frames[0][key])
            self.millis += 100
            return frames[0]
        batch(1)
        batch(1)
        for k in range(8):
            shared = batch(int(k < 4), k == 0)
        self.assertEqual(shared["letters"], 1)
        ledger = self.authority()["claims"]
        self.assertEqual(list(ledger), ["1/1"])
        self.assertEqual(ledger["1/1"]["slot"], 0)
        self.assertLessEqual(ledger["1/1"]["tick"], shared["tick"])
        self.assertNotIn("claims", shared)
        self.millis += 2900
        for who in party:
            expired = self.step(who, jump=True, axis=-1)
            self.assertEqual(expired["tick"], shared["tick"])
        self.assertTrue(all(p["online"] for p in expired["players"]))
        self.assertTrue(all(not p["buffer"] and not p["intent"] for p in self.authority()["players"].values()))
        for _ in range(2):
            for k in range(8):
                final = batch(int(k < 4), k == 0)
        self.assertTrue(final["won"])
        self.assertEqual(final["letters"], 3)
        self.assertEqual(len(self.authority()["claims"]), 2)
        self.assertEqual(ledger["1/1"], self.authority()["claims"]["1/1"])

    def test_opposite_region_pickups_and_lease_rejoin_are_one_snapshot(self):
        # 此配方的前两件目标在 (1,7)、(-1,-19)。双方全程只提交方向，不注入房间坐标。
        self.spec=b'{"format":"gg-world-player/1","mode":"explore","world":{"goal":4,"name":"A","radius":64,"seed":1562,"view":"3d"}}'
        self.setUp()
        frames = {who: self.call(who, "explore_enter", map=[1562, 64, 4]) for who in ("a", "b")}

        def step(who, dx, dz, old=None, **extra):
            f = old or frames[who]
            result = self.call(who, "explore_step", room=f["room"], lease=f["lease"],
                               seq=f["seq"]+1, dx=dx, dz=dz, **extra)
            if old is None:
                frames[who] = result
            return result

        def both(dx, dz):
            a = step("a", dx, dz)
            b = step("b", -dx, -dz)
            for key in ("room", "tick", "players", "collected", "won"):
                self.assertEqual(a[key], b[key])
            self.assertNotIn("zones", a)
            self.millis += 100

        for _ in range(2):
            both(1000, 0)
        for _ in range(36):
            both(0, 1000)
        both(0, 0)
        self.assertEqual(frames["a"]["collected"], [0, 1])
        current = self.authority()
        self.assertEqual(current["zones"], {
            "0,0": {"slots": [], "picked": [0]},
            "0,1": {"slots": [0], "picked": []},
            "-1,-2": {"slots": [1], "picked": [1]}})
        self.assertEqual([current["claims"][str(i)]["slot"] for i in (0, 1)], [0, 1])
        old = frames["b"]
        self.millis += 3000
        frozen = step("a", 0, 1000)
        self.assertEqual(frozen["tick"], old["tick"])
        self.assertFalse(frozen["players"][1]["online"])
        frames["b"] = self.call("b", "explore_enter", map=[1562, 64, 4])
        self.assertNotEqual(old["lease"], frames["b"]["lease"])
        self.assertEqual(step("b", 0, -1000, old, status=409)["code"], "ROOM_CHANGED")
        self.assertEqual(self.authority()["zones"], current["zones"])
        for _ in range(35):
            both(0, -1000)
        both(0, 0)
        restored = self.authority()
        self.assertEqual(restored["claims"], current["claims"])
        self.assertEqual(restored["zones"], {
            "0,0": {"slots": [0], "picked": [0]},
            "-1,-1": {"slots": [1], "picked": []},
            "-1,-2": {"slots": [], "picked": [1]}})
        # 没有地块表的旧快照能重建，存在迁出未迁入等半成品时不能继续结算。
        legacy = restored.pop("zones")
        service.live_explore.restore_zones(restored)
        self.assertEqual(restored["zones"], legacy)
        restored["zones"]["0,0"]["slots"].clear()
        with self.assertRaisesRegex(ValueError, "INVALID_ZONE_STATE"):
            service.live_explore.restore_zones(restored)
        # 仅在测试独占的临时库中模拟受损记录。原请求重放和新提交均不可发布损坏帧。
        with closing(service.connect_existing(self.path)) as db:
            db.execute("UPDATE live_rooms SET state=?", (json.dumps(restored),))
            db.commit()
        previous = dict(frames["a"], seq=frames["a"]["seq"]-1)
        self.assertEqual(step("a", 0, 0, previous, id=previous["id"], status=429)["code"],
                         "SERVICE_UNAVAILABLE")
        self.assertEqual(step("a", 0, 0, frames["a"], status=429)["code"], "SERVICE_UNAVAILABLE")
        self.assertEqual(restored, self.authority())

    def test_late_explore_ack_is_idempotent_until_fresh_probe(self):
        self.spec=b'{"format":"gg-world-player/1","mode":"explore","world":{"goal":4,"name":"A","radius":16,"seed":5,"view":"3d"}}'
        self.setUp()
        a,b=[self.call(who,"explore_enter",map=[5,16,4]) for who in ("a","b")]
        def step(who, frame, dx, **extra):
            return self.call(who,"explore_step",room=frame["room"],lease=frame["lease"],
                             seq=frame["seq"]+1,dx=dx,dz=0,**extra)
        sent = step("a", a, 1000)
        self.millis += 100
        moved = step("b", b, 0)
        self.assertGreater(moved["players"][0]["x"], 0)
        self.millis += 2800
        frozen = step("b", moved, 0)
        replay = step("a", a, 1000, id=sent["id"])
        self.assertEqual(replay["seq"], sent["seq"])
        self.assertEqual(replay["tick"], frozen["tick"])
        self.assertFalse(replay["players"][0]["online"])
        ready = step("a", replay, 0)
        self.assertTrue(all(p["online"] for p in ready["players"]))
        self.millis += 220
        after = step("b", frozen, 0)
        self.assertEqual(after["players"], ready["players"])
        self.assertGreater(after["tick"], ready["tick"])
        self.assertEqual(after["collected"], moved["collected"])

    def test_only_matching_bounded_profiles_are_accepted(self):
        for rows in [[], self.levels*33, [[2, 0, 1, 0, 186, 2, 0, 6]], [[True, 0, 400, 0, 186, 2, 0, 6]]]:
            self.call("a", "world_enter", levels=rows, status=400)
        self.enter()
        self.call("b", "world_enter", levels=self.levels*2, status=409)

    def test_game_pin_stale_rejoin_and_parallel_duplicate(self):
        import concurrent.futures
        with self.assertRaises(ValueError):
            service.bind(self.path, b'{"title":"wrong","genre":5,"view":"Side","seed":7,"difficulty":1,"length":2}')
        self.call("a","world_enter",levels=self.levels*2,status=409)
        self.enter()
        rid = self.view["a"]["id"]
        payload = json.dumps(dict(game=self.game, op="world_step", id="e"*32, **self.controls("a"))).encode()
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            copies = list(pool.map(lambda _:service.process(self.path,self.tokens["a"],payload,self.millis / 1000), range(4)))
        self.assertEqual(len(set(copies)), 1)
        self.assertEqual(copies[0][0],200)
        self.call("a","world_enter",levels=self.levels,id=rid,status=409)
        self.call("b","leave")
        self.call("a","invite",target="b")
        self.call("b","join",target="a")
        self.call("a","world_enter",levels=self.levels,id=rid,status=409)
        self.step("a",status=409)

    def test_leader_cannot_select_a_branch_before_receiving_the_encounter(self):
        level = dict(title="Pier",genre=5,view="Side",seed=0,difficulty=1,length=2,
                     parameters=dict(platformGap=400,pickups=2))
        self.spec = json.dumps(dict(level, chapters=[level], parameters=dict(
            level["parameters"], encounters=[dict(chapter=1, speaker="Keeper", line="Continue?",
            choices=[dict(label="Next",to=2)])])), separators=(",",":")).encode()
        self.setUp()
        self.levels = self.levels*2
        for who in ("a","b"):
            self.call(who,"world_enter",levels=self.levels,routes=[[2],[]])
        self.assertEqual(self.step("a",level=1,axis=1,status=409)["code"], "INPUT_STALE")
        # 最后一段由队友先轮询，队长虽仍持有效租约，但尚未看见当前选路窗口。
        self.drive(1)
        self.drive(1)
        for k in range(24):
            control = dict(axis=int(k%8 < 4), jump=k%8==0)
            follower = self.step("b",**control)
            if follower["choosing"]:
                break
            self.step("a",**control)
            self.millis += 100
        self.assertTrue(follower["choosing"])
        self.assertFalse(self.view["a"]["choosing"])
        self.assertEqual(self.step("a",choice=1,status=409)["code"],"INVALID_CHOICE")
        self.assertNotIn("decisions",self.authority())
        self.assertTrue(self.step("a")["choosing"])
        self.assertEqual(self.step("a",choice=1)["level"],1)
        self.assertEqual(self.step("b")["level"],1)

    def test_branch_and_shared_exit(self):
        # 使用独立的作品与数据库，重跑同一关卡的真实操作。
        chapter = dict(title="Bridge",genre=5,view="Side",seed=0,difficulty=1,length=2,parameters=dict(platformGap=400,pickups=2))
        spec = dict(chapter,chapters=[chapter,chapter],parameters=dict(chapter["parameters"],encounters=[
            dict(chapter=1,speaker="A",line="Go?",choices=[dict(label="Next",to=2),dict(label="Skip",to=3)])]))
        self.spec = json.dumps(spec,separators=(",",":")).encode()
        self.setUp()
        self.levels=self.levels*3
        for name in ("a","b"):
            self.call(name,"world_enter",levels=self.levels,routes=[[2,3],[],[]])
        self.step("a",choice=1,status=409)
        self.drive(1)
        self.drive(1)
        for _ in range(3):
            for k in range(8):
                frame=self.drive(int(k < 4), k==0)
        self.assertTrue(frame["choosing"])
        self.step("b",choice=2,status=409)
        # 队友中途断线，拒绝不占用序号。心跳对齐后必须由队长重新明确选择。
        self.millis += 2900
        self.assertEqual(self.step("a",choice=2,status=409)["code"], "TEAM_PAUSED")
        self.assertTrue(self.step("a")["choosing"])
        self.assertTrue(self.step("b")["choosing"])
        controls = self.controls("a")
        committed = self.step("a",choice=2)
        self.assertEqual(committed["level"],2)
        self.assertNotIn("decisions", committed)
        repeat = self.call("a","world_step",id=committed["id"],choice=2,**controls)
        self.assertEqual(repeat, committed)
        self.assertEqual(self.step("b")["level"],2)
        self.step("a")
        self.assertEqual(self.step("a",id=committed["id"],choice=1,status=409)["code"],"ID_CONFLICT")
        decisions = self.authority()["decisions"]
        self.assertEqual(list(decisions), [committed["id"]])
        self.assertEqual(decisions[committed["id"]]["target"], 3)

    def test_exploration_authoritative_pickup(self):
        self.spec=b'{"format":"gg-world-player/1","mode":"explore","world":{"goal":1,"name":"A","radius":16,"seed":5,"view":"3d"}}'
        self.setUp()
        row=[5,16,1]
        a,b=[self.call(name,"explore_enter",map=row) for name in ("a","b")]
        x,z=service.live_explore.targets(row)[0]
        def send(name,v,**extra):
            return self.call(name,"explore_step",room=v["room"],lease=v["lease"],seq=v["seq"]+1,**extra)
        send("b",b,x=x,dx=0,dz=0,status=400)
        # 先接到奇数行，再沿奇数列前往目标，避免穿越程序化障碍。
        for tx,tz in [(0,1),(x,1),(x,z)]:
            for i in range(40):
                p=a["players"][0]
                vx,vz=tx-p["x"]/1e6,tz-p["z"]/1e6
                norm=max(.52,service.live_explore.math.hypot(vx,vz))
                if abs(vx)+abs(vz)<.01 or a["won"]:
                    break
                a=send("a",a,dx=round(1000*vx/norm),dz=round(1000*vz/norm))
                self.millis+=100
                b=send("b",b,dx=0,dz=0)
                self.millis+=1
                a=send("a",a,dx=0,dz=0)
        self.assertTrue(b["won"])
        self.assertEqual(b["collected"],[0])
        self.assertEqual(a["collected"],b["collected"])
        self.assertEqual(b["players"][1]["x"],0)
        self.assertNotIn("claims", b)
        self.assertEqual(self.authority()["claims"], {"0": {"tick":b["tick"], "slot":0}})
