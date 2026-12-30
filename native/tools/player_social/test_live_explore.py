"""探索联机数值回归。解析向量对应 world/contact_tests.rs 和 movement_tests.rs。"""
import json
import math
import unittest

if __package__:
    from . import live_explore as world
else:
    import live_explore as world


class ExploreContact(unittest.TestCase):
    row = [7138, 128, 5]

    def near(self, actual, expected, tolerance=1e-4):
        self.assertLessEqual(math.dist(actual, expected), tolerance)

    def sweep(self, p, d):
        # 与原生测试一样，入参先按单精度截取，只有圆角方程内部使用双精度。
        return world._sweep(tuple(map(world._f, p)), tuple(map(world._f, d)), (2., 1.), .5)

    def test_face_and_rounded_corner(self):
        for p, d, t, normal in [
            ((-10., 0.), (20., 0.), .375, (-1., 0.)),
            ((10., 0.), (-20., 0.), .375, (1., 0.)),
            ((5., 5.), (-5.4, -7.2), .5, (.6, .8)),
            ((-2.5, 0.), (2., 0.), 0., (-1., 0.)),
            ((2.3, 1.4), (-.6, -.8), 0., (.6, .8)),
        ]:
            with self.subTest(start=p):
                contact, n = self.sweep(p, d)
                self.assertAlmostEqual(contact, t, delta=1e-4)
                self.near(n, normal)

    def test_tangent_escape_and_open_corner(self):
        for p, d in [
            ((-4., 1.5), (8., 0.)),
            ((-2.5, 0.), (-2., 0.)),
            ((1.16, 2.38), (2.4, -1.8)),
            ((5., 5.), (0., 0.)),
            ((-4., 0.), (1.4, 0.)),
        ]:
            self.assertIsNone(self.sweep(p, d))

    def test_local_start_tolerance_does_not_scale_with_speed(self):
        for speed in (.02, 1., 400.):
            for depth in (.0000005, .000002):
                for p, d in [
                    ((2.5-depth, 0.), (-speed, 0.)),
                    ((2.3-.6*depth, 1.4-.8*depth), (-.6*speed, -.8*speed)),
                ]:
                    hit = self.sweep(p, d)
                    self.assertEqual(None if hit is None else hit[0], 0. if depth < 1e-6 else None)
                    self.assertIsNone(self.sweep(p, (-d[0], -d[1])))

    def test_edge_projection_sliding_escape_and_corner(self):
        row = [7138, 16, 5]
        for x in (15.6995, 15.7, -15.7):
            self.assertFalse(world.blocked(row, x, 1.))
        for x in (15.701, -15.701, math.nan, math.inf):
            self.assertTrue(world.blocked(row, x, 1.))
        end = world.slide(row, (15.69, 1.), (.06, .06))
        self.near(end, (15.7, 1.06), .0002)
        self.assertFalse(world.blocked(row, *end))
        self.assertLess(world.slide(row, end, (-.08, 0.))[0], end[0]-.079)
        self.near(world.slide(row, (15.5, 15.5), (2., 2.)), (15.7, 15.7), .0003)

    def test_rotated_rock_and_trunk_across_negative_chunk(self):
        # 旧的分轴判断只看采样端点，容易错过切角或阻塞顺着斜面移动。
        for z, width in [(-8, .48), (-6, .16)]:
            c, s, half, _ = world.shape(self.row[0], -16, z)
            self.assertAlmostEqual(half, width)
            edge = half + .30

            def point(u, v):
                return -16 + c*u+s*v, z-s*u+c*v

            start = point(.99, 0.)
            end = world.slide(self.row, start, (-1.98*c, 1.98*s))
            self.assertFalse(world.blocked(self.row, *end))
            self.assertTrue(world.blocked(self.row, *point(edge-.001, 0.)))
            self.near(end, point(edge, 0.), .001)
            tangent = world.slide(self.row, point(edge+.01, 0.), (-.06*c+.04*s, .06*s+.04*c))
            self.near(tangent, point(edge, .04), .0002)

    def test_global_seed_and_odd_radius_targets(self):
        self.assertEqual(world.targets(self.row), [(3, -7), (-13, -19), (-5, 31), (-43, -35), (-55, 19)])
        for radius in (16, 17, 511, 512):
            goals = world.targets([0xffffffff, radius, 128])
            self.assertEqual(len(set(goals)), 128)
            for x, z in goals:
                self.assertLess(max(abs(x), abs(z)), radius)
                self.assertTrue(x % 2 and z % 2)

    def room(self, x, z, vx, vz):
        player = dict(x=round(x*1e6), y=round(z*1e6), vx=vx, vy=vz, intent=15, seen=0)
        return dict(time=0, tick=0, map=self.row, goals=world.targets(self.row),
                    collected=[], carry=0, players={"a": player}, won=False)

    def test_legacy_room_roundtrip_and_chunk_return(self):
        room = self.room(-15.9, 1., -1000, 0)
        world.advance(room, 100)
        self.assertLess(room["players"]["a"]["x"], -16_000_000)
        reopened = json.loads(json.dumps(room))
        for state in (room, reopened):
            state["players"]["a"].update(vx=1000)
            world.advance(state, 200)
        self.assertEqual(room["players"], reopened["players"])
        self.near(room["players"]["a"]["foot"], (-15.9, 1.))

    def test_fixed_ticks_independent_of_poll_frequency(self):
        a = self.room(0., 0., 1000, 1000)
        b = self.room(0., 0., 1000, 1000)
        world.advance(a, 250)
        for t in range(10, 251, 10):
            world.advance(b, t)
        self.assertEqual(a, b)
        self.assertEqual(a["tick"], 15)
        self.assertAlmostEqual(math.hypot(*a["players"]["a"]["foot"]), 1.3, delta=1e-5)
        world.advance(b, 500)
        self.assertEqual(a["players"], b["players"])

    def test_authoritative_frame_slides_on_rotated_rock(self):
        c, s, half, _ = world.shape(self.row[0], -16, -8)
        start = half + .31
        # 世界摇杆在岩石局部空间同时有向内与沿面的分量。只看逐轴端点会停止或偏航。
        room = self.room(-16+c*start, -8-s*start,
                         round((-c*.8+s*.6)*1000), round((s*.8+c*.6)*1000))
        world.advance(room, 17)
        player = room["players"]["a"]
        x, z = player["x"]/1e6, player["y"]/1e6
        local = c*(x+16) - s*(z+8), s*(x+16) + c*(z+8)
        self.near(local, (half+.30, .6*5.2/60), .0003)
        self.assertFalse(world.blocked(self.row, x, z))

    def test_maximum_map_integer_projection_respects_native_wire_limits(self):
        for sign in (-1, 1):
            room = self.room(sign*511.70, 1., 0, 1000)
            room["map"] = [7138, 512, 5]
            world.advance(room, 17)
            p = room["players"]["a"]
            self.assertEqual(p["x"], sign*511_700_000)
            self.assertGreater(p["y"], 1_000_000)
            self.assertFalse(world.blocked(room["map"], *p["foot"]))

    def test_dead_zone_and_authoritative_pickup(self):
        room = self.room(0., 0., 80, 0)
        world.advance(room, 17)
        self.assertEqual(room["players"]["a"]["x"], 0)
        room = self.room(3., -6., 0, -1000)
        world.advance(room, 17)
        self.assertEqual(room["collected"], [])
        world.advance(room, 34)
        self.assertEqual(room["collected"], [0])


if __name__ == "__main__":
    unittest.main()
