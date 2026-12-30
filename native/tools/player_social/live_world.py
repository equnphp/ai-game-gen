"""横版合作关卡，按服务器时钟推进。只收数字化赛道参数与按键，不收玩家坐标或通关结果。"""
import math


def profiles(value):
    if not isinstance(value, list) or not 1 <= len(value) <= 32:
        return False
    for row in value:
        if not isinstance(row, list) or len(row) != 8 or not all(type(v) is int for v in row):
            return False
        n, seed, gap, flag, jump, letters, swings, buffer = row
        if not (2 <= n <= 6 and 0 <= seed <= 2 and 350 <= gap <= 1050 and 0 <= flag <= n
                and 170 <= jump <= 210 and 0 <= letters <= n + 1 and 0 <= swings <= n + 1
                and 1 <= buffer <= 12):
            return False
    return True


def deck(row, tick):
    # 平台几何沿用 blueprint::course 的横版跳跃分支。坐标单位为毫米，Y 向上。
    n, seed, gap, flag = row[:4]
    phase = min(tick % 140, 140 - tick % 140)
    result = []
    for i in range(n + 2):
        t = phase if 1 < i < n + 1 and i % 2 == 0 and i != flag else 0
        x = i * (2200 + gap) + 250 * t // 70
        y = ((seed + i) % 3 * 190 if i else 0) + 150 * t // 70
        result.append((x, y))
    return result


def pendulum(row, i, tick):
    base = deck(row, 0)
    t = (tick + i * 41) % 144
    p = t % 72
    x = 1740 * p * (72 - p) // 1296
    return ((base[i - 1][0] + 2200 + base[i][0]) // 2 + (x if t < 72 else -x),
            max(base[i - 1][1], base[i][1]) + 3340 - math.isqrt(1880 ** 2 - x ** 2))


def swept(old, new, a, b):
    lo, hi = 0, 1
    for k, left, right in [(0, -335, 335), (1, -185, 735)]:
        x = a[k] - old[k]
        d = b[k] - new[k] - x
        if d == 0:
            if not left <= x <= right:
                return False
        else:
            start, end = sorted(((left - x) / d, (right - x) / d))
            lo, hi = max(lo, start), min(hi, end)
    return lo <= hi


def spawn(p, platforms, flag=0):
    x, y = platforms[flag]
    p.update(x=x + (1100 if flag else 600), y=y, vx=0, vy=0, support=flag, checkpoint=flag,
             grace=0, intent=0, buffer=0)


def step(p, world, row, old, new, swings):
    foot = p["x"], p["y"]
    i = p["support"]
    if p["buffer"] and (i >= 0 or p["grace"]):
        p.update(vy=row[4], buffer=0, grace=0, support=-1)
        i = -1
    p["buffer"] = max(0, p["buffer"] - 1)
    p["vy"] = max(-3000, p["vy"] - 10)
    # 每个输入最多连续 15 步，掉线不能无限向前。横向跳跃不需要长按跳跃键。
    dx = 105 * p["vx"] if p["intent"] else 0
    p["intent"] = max(0, p["intent"] - 1)
    dy = p["vy"]
    if i >= 0:
        dx += new[i][0] - old[i][0]
        dy += new[i][1] - old[i][1]
    x, y = foot
    for j, (left, top) in enumerate(old):
        if j > 0 and j % 3 == 0 and j not in (row[3], len(new) - 1):
            continue
        if y < top and y + 550 > top - 480:
            if x + 150 <= left:
                dx = min(dx, new[j][0] - x - 150)
            elif x - 150 >= left + 2200:
                dx = max(dx, new[j][0] + 2350 - x)
    x += dx
    support = -1
    for j, (left, top) in enumerate(new):
        if not left - 150 < x < left + 2350:
            continue
        if y >= old[j][1] and y + dy <= top:
            support, dy = j, top - y
        elif (j == 0 or j % 3 or j in (row[3], len(new) - 1)) and y + 550 <= old[j][1] - 480 and y + dy + 550 >= top - 480:
            dy = top - 1030 - y
            p["vy"] = 0
    y += dy
    if y <= -2400 or any(swept(foot, (x, y), a, b) for a, b in swings):
        spawn(p, new, p["checkpoint"])
        return
    p.update(x=x, y=y, support=support)
    if support >= 0:
        p.update(vy=0, grace=5)
        if support == row[3] and support:
            p["checkpoint"] = support
        if 0 < support <= row[5]:
            world["letters"] |= 1 << (support - 1)
    else:
        p["grace"] = 5 if i >= 0 else max(0, p["grace"] - 1)


def advance(world, now):
    # 无人查询时惰性推进同一时钟。所有队员有心跳才开跑；挂起和断线不补整段离线时间。
    players = world["players"]
    last = world["time"]
    now = max(last, now)
    world["time"] = now
    if world["won"] or world.get("choosing") or len(players) < 2 or any(now - p["seen"] > 2500 for p in players.values()):
        for p in players.values():
            p.update(intent=0, buffer=0)
        world["carry"] = 0
        return
    count, world["carry"] = divmod(world["carry"] + min(250, now - last) * 60, 1000)
    row = world["levels"][world["level"]]
    for _ in range(count):
        t = world["tick"] + 1
        old = deck(row, t - 1)
        new = deck(row, t)
        swings = [(pendulum(row, i, t - 1), pendulum(row, i, t)) for i in range(1, row[6] + 1)]
        for slot, p in enumerate(players.values()):
            before = world["letters"]
            step(p, world, row, old, new, swings)
            # 同步到达同一信件时只让首次置位的角色取得归属。跨关重置的是当前位图，
            # 历史归属以房间内关号、信件号为键，永远不从客户端接收。
            gained = world["letters"] & ~before
            if gained:
                key = f"{world['level'] + 1}/{gained.bit_length()}"
                world.setdefault("claims", {})[key] = dict(slot=slot, tick=t)
        world["tick"] = t
        if world["letters"] == (1 << row[5]) - 1 and all(p["support"] == len(new) - 1 for p in players.values()):
            if world["routes"][world["level"]]:
                world["choosing"] = True
            else:
                transition(world, 0 if world["level"] + 1 == len(world["levels"]) else world["level"] + 2)
            return


def transition(world, chapter):
    # 剧情配置使用从一开始的章节号，零仅代表最终出口。
    world["choosing"] = False
    if chapter == 0:
        world["won"] = True
        return
    world.update(tick=0, level=chapter - 1, letters=0, carry=0)
    for p in world["players"].values():
        spawn(p, deck(world["levels"][chapter - 1], 0))


def valid_routes(routes, size):
    if not isinstance(routes, list) or len(routes) != size:
        return False
    for i, choices in enumerate(routes):
        if (not isinstance(choices, list) or len(choices) > 2
                or any(type(v) is not int for v in choices)
                or choices and choices[0] != (0 if i + 1 == size else i + 2)
                or len(choices) == 2 and not i + 2 < choices[1] <= size):
            return False
    return True


def course(spec):
    levels = []
    for item in [spec, *spec.get("chapters", [])]:
        if item["genre"] != 5 or item["view"] not in ("Side", "Top"):
            raise ValueError("INVALID_GAME")
        p = item.get("parameters", {})
        levels.append([item["length"], item["seed"] % 3, p.get("platformGap", 400 + item["difficulty"] * 130),
                       p.get("checkpoint", 0), p.get("jumpSpeed", 186), p.get("pickups", 0),
                       p.get("pendulums", 0), p.get("jumpBuffer", 6)])
    routes = [[] for _ in levels]
    for item in spec.get("parameters", {}).get("encounters", []):
        routes[item["chapter"] - 1] = [c["to"] for c in item["choices"]]
    if not profiles(levels) or not valid_routes(routes, len(levels)):
        raise ValueError("INVALID_GAME")
    return dict(levels=levels, routes=routes)
