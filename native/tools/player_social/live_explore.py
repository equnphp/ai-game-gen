"""探索联机。输入是归一化摇杆，坐标和采集都只从服务端地图规则计算。"""
import math
from functools import lru_cache
from struct import Struct

MASK = (1 << 32) - 1
LONG = (1 << 64) - 1


def valid(row):
    return (isinstance(row, list) and len(row) == 3 and all(type(i) is int for i in row)
            and 0 <= row[0] <= MASK and 16 <= row[1] <= 512 and 1 <= row[2] <= 128)


def mix(a):
    a = ((a ^ (a >> 16)) * 0x7feb352d) & MASK
    a = ((a ^ (a >> 15)) * 0x846ca68b) & MASK
    return a ^ (a >> 16)


def targets(row):
    seed, radius, count = row
    rings = radius // 2
    result = []
    for n in range(count + rings):
        layer = min(4 + n * 6, rings) if n < count else n - count + 1
        d = 2 * layer - 1
        start = mix(seed ^ layer * 61)
        for j in range(4 * d):
            t = (start + j) % (4 * d)
            u = -d + 2 * (t % d)
            point = ((u, -d), (d, u), (-u, d), (-d, -u))[t // d]
            if point not in result:
                result.append(point)
                if len(result) == count:
                    return result
                if n < count:
                    break
    raise ValueError("UNREACHABLE_GOALS")


@lru_cache(maxsize=8192)
def shape(seed, x, z):
    # 与原生 terrain::scatter 保持负坐标补码和 64 位旋转语义一致。
    v = (z & MASK) << 34
    k = ((x & MASK) << 17) ^ (v & LONG) ^ (v >> 64)

    def noise(s, layer):
        h = k ^ s ^ ((layer * 0x9E3779B97F4A7C15) & LONG)
        h = ((h ^ (h >> 30)) * 0xBF58476D1CE4E5B9) & LONG
        h = ((h ^ (h >> 27)) * 0x94D049BB133111EB) & LONG
        return ((h ^ (h >> 31)) >> 40) / 16777216

    if x % 2 or z % 2 or max(abs(x), abs(z)) <= 2 or noise(seed, 7) >= _f(.26):
        return None
    n = noise(seed, 1)
    if n < _f(.28):
        yaw = _f(noise(seed ^ 0x6C078965, 1 ^ 0x12345679) * _f(.55))
        return _f(math.cos(yaw)), _f(math.sin(yaw)), _f(.48), _f(.43)
    return _f(math.cos(n)), _f(math.sin(n)), _f(.16), _f(.16)


# 对齐 world/contact.rs 的 f32 中间值。圆角判别式单独保留双精度。
_FLOAT = Struct("<f")


def _f(value):
    return _FLOAT.unpack(_FLOAT.pack(value))[0]


RADIUS = _f(.30)
GAP = _f(.0001)
START_EPS = _f(1e-6)
SPEED = _f(_f(5.2) * _f(1 / 60))
PICKUP = _f(.84)
DEAD_ZONE = _f(.08)


def _local(point, c, s):
    x, z = point
    return _f(_f(c*x) - _f(s*z)), _f(_f(s*x) + _f(c*z))


def _dot(a, b):
    return _f(_f(a[0]*b[0]) + _f(a[1]*b[1]))


def _offset(at, v, scale):
    return _f(at[0] + _f(v[0]*scale)), _f(at[1] + _f(v[1]*scale))


def _fixtures(row, a, b):
    # 半对角 + 半径小于 1m。按全局 X、Z 升序遍历，不能只看终点或当前渲染分块。
    seed, radius, _ = row

    def span(u, v):
        lo = max(1-radius, math.ceil(_f(min(u, v)-1)))
        hi = min(radius-1, math.floor(_f(max(u, v)+1)))
        return range(lo + lo % 2, hi+1, 2)

    zs = span(a[1], b[1])
    for x in span(a[0], b[0]):
        for z in zs:
            fixture = shape(seed, x, z)
            if fixture is not None:
                yield x, z, fixture


def blocked(row, x, z):
    if not (math.isfinite(x) and math.isfinite(z)) or max(abs(x), abs(z)) > row[1]:
        return True
    x, z = _f(x), _f(z)
    if max(abs(x), abs(z)) > _f(row[1]-RADIUS):
        return True
    for i, j, (c, s, a, b) in _fixtures(row, (x, z), (x, z)):
        u, v = _local((_f(x-i), _f(z-j)), c, s)
        diff = max(0, _f(abs(u)-a)), max(0, _f(abs(v)-b))
        # 静止贴合不算穿透，向内运动由扫掠另行判定。
        if _dot(diff, diff) < _f(RADIUS*RADIUS):
            return True
    return False


def _earlier(best, t, normal):
    if 0 <= t <= 1 and (best is None or t < best[0]):
        return t, normal
    return best


def _sweep(origin, delta, half, radius=RADIUS):
    """圆与旋转盒的局部首次进入。相同时刻先取 X 面，再取 Z 面与各圆角。"""
    best = None
    for i, speed in enumerate(delta):
        if not speed:
            continue
        side = -math.copysign(1., speed)
        gap = _f(side*origin[i] - _f(half[i]+radius))
        t = 0. if -START_EPS <= gap < 0 else _f(gap/abs(speed))
        j = 1-i
        if 0 <= t <= 1 and abs(_f(origin[j] + _f(delta[j]*t))) <= half[j]:
            best = _earlier(best, t, (0., side) if i else (side, 0.))

    u, v = delta
    a = u*u + v*v
    if not a:
        return best
    for sx in (-1, 1):
        for sz in (-1, 1):
            x, z = origin[0]-sx*half[0], origin[1]-sz*half[1]
            b = x*u + z*v
            cross = x*v - z*u
            disc = a*radius*radius - cross*cross
            if b >= 0 or disc <= 0:
                continue
            t = (-b - math.sqrt(disc))/a
            # 仅修正朝内且局部穿入不超过一微米的浮点起点，不能用行程放大容差。
            if t < 0 and x*x + z*z >= (radius-START_EPS)**2:
                t = 0.
            nx, nz = x+t*u, z+t*v
            if nx*sx >= 0 and nz*sz >= 0 and 0 <= t <= 1:
                best = _earlier(best, _f(t), (_f(nx/radius), _f(nz/radius)))
    return best


def _first(row, at, delta):
    best = None
    edge = _f(row[1]-RADIUS)
    for i, speed in enumerate(delta):
        if speed:
            side = math.copysign(1., speed)
            t = _f(_f(side*edge-at[i])/speed)
            best = _earlier(best, t, (0., -side) if i else (-side, 0.))
    for x, z, (c, s, a, b) in _fixtures(row, at, _offset(at, delta, 1.)):
        origin = _local((_f(at[0]-x), _f(at[1]-z)), c, s)
        hit = _sweep(origin, _local(delta, c, s), (a, b))
        if hit is not None:
            t, normal = hit
            best = _earlier(best, t, _local(normal, c, -s))
    return best


def slide(row, at, delta):
    """最多四次连续扫掠，保留余量的切向分量。预算耗尽时停在最后安全位置。"""
    at = _f(at[0]), _f(at[1])
    delta = _f(delta[0]), _f(delta[1])
    for _ in range(4):
        length = _f(math.hypot(*delta))
        if not math.isfinite(length) or length < _f(1e-7):
            break
        hit = _first(row, at, delta)
        fraction = 1. if hit is None else max(0., _f(hit[0]-_f(GAP/length)))
        candidate = _offset(at, delta, fraction)
        if blocked(row, *candidate):
            break
        at = candidate
        if hit is None:
            break
        t, normal = hit
        tangent = _offset(delta, normal, -min(0., _dot(delta, normal)))
        delta = _f(tangent[0]*_f(1-t)), _f(tangent[1]*_f(1-t))
    return at


def _step(row, p):
    # 保留房间中全精度的 f32 脚点，仅在对外投影时舍入微米，读旧房间时可从原字段恢复。
    at = p.get("foot")
    if at is None:
        at = _f(p["x"]/1_000_000), _f(p["y"]/1_000_000)
    if not p["intent"]:
        return at
    p["intent"] -= 1
    vx, vz = _f(p["vx"]/1000), _f(p["vy"]/1000)
    length = _f(math.hypot(vx, vz))
    if length <= DEAD_ZONE:
        return at
    norm = max(1., length)
    x, z = slide(row, at, (_f(SPEED*_f(vx/norm)), _f(SPEED*_f(vz/norm))))
    # 某些地图的 f32 边界略大于数学上的 R−0.30，投影仍需满足客户端整数边界。
    limit = row[1]*1_000_000-300_000
    p.update(foot=[x, z], x=max(-limit, min(limit, round(x*1_000_000))),
             y=max(-limit, min(limit, round(z*1_000_000))))
    return x, z


# 与原生 sim::chunk 的 16 米左闭右开分区一致。归属使用已投影坐标，避免在
# 负数边界上由不同精度的浮点除法把同一条定位映射到两个地块。
SIDE = 16


def _zone(x, z):
    return f"{math.floor(x/SIDE)},{math.floor(z/SIDE)}"


def _owner(p):
    return _zone(_f(_f(p["x"])/1e6), _f(_f(p["y"])/1e6))


@lru_cache(maxsize=64)
def _partition(goals):
    # 配方中的目标都是奇数格，距最近边界至少 1 米，所以 .84 米拾取只查本区。
    partitions = {}
    for i, (x, z) in enumerate(goals):
        partitions.setdefault(_zone(x, z), []).append((i, x, z))
    return partitions


def _bucket(zones, key):
    if key not in zones:
        zones[key] = {"slots": [], "picked": []}
    return zones[key]


def restore_zones(w):
    # 持久化空间只随在场玩家和已领取目标增长，不为穿过的空白地块保留对象。
    # 首次读旧房只重建现状，已有分区与底层帧不符则整笔拒绝，不在两份进度间任选。
    expected = {}
    for slot, p in enumerate(w["players"].values()):
        _bucket(expected, _owner(p))["slots"].append(slot)
    previous = -1
    if len(w["goals"]) != w["map"][2] or w["won"] != (len(w["collected"]) == len(w["goals"])):
        raise ValueError("INVALID_ZONE_GOAL")
    for i in w["collected"]:
        if type(i) is not int or not previous < i < len(w["goals"]):
            raise ValueError("INVALID_ZONE_GOAL")
        _bucket(expected, _zone(*w["goals"][i]))["picked"].append(i)
        previous = i
    if "zones" not in w:
        w["zones"] = expected
    elif w["zones"] != expected:
        raise ValueError("INVALID_ZONE_STATE")


def _cross(zones, slot, old, new):
    # 同一固定步先迁出再迁入。空区可退驻，已有进度的区域回访时仍可去重。
    source = zones[old]
    source["slots"].remove(slot)
    if not source["slots"] and not source["picked"]:
        del zones[old]
    slots = _bucket(zones, new)["slots"]
    slots.append(slot)
    slots.sort()


def advance(w, now):
    restore_zones(w)
    last, w["time"] = w["time"], now
    if w["won"] or any(now - p["seen"] > 2500 for p in w["players"].values()):
        w["carry"] = 0
        for p in w["players"].values():
            p["intent"] = 0
        return
    count, w["carry"] = divmod(w["carry"] + min(250, now-last)*60, 1000)
    if not count:
        return
    zones = w["zones"]
    # 对同一份地图复用只读索引。缓存不放租约、玩家或进度，房间之间不会共享可写状态。
    available = _partition(tuple(map(tuple, w["goals"])))
    owners = [_owner(p) for p in w["players"].values()]
    collected = set(w["collected"])
    for _ in range(count):
        w["tick"] += 1
        for slot, p in enumerate(w["players"].values()):
            x, z = _step(w["map"], p)
            new = _owner(p)
            if new != owners[slot]:
                _cross(zones, slot, owners[slot], new)
                owners[slot] = new
            for i, a, b in available.get(new, ()):
                if i not in collected and abs(x-a) <= 1 and abs(z-b) <= 1:
                    if _f(math.hypot(_f(x-a), _f(z-b))) <= PICKUP:
                        # 同步拾取只按稳定队伍槽位结算一次。以房间和目标号为唯一归属，
                        # 与 collected 在同一事务保存，旧房间已领目标不推测归属。
                        w.setdefault("claims", {})[str(i)] = dict(slot=slot, tick=w["tick"])
                        picked = zones[new]["picked"]
                        picked.append(i)
                        picked.sort()
                        collected.add(i)
        if len(collected) == len(w["goals"]):
            w["won"] = True
            break
    w["collected"] = sorted(collected)
