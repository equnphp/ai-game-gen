"""SurfaceFlinger 单窗口帧间隔统计的离线命令行回归。"""

import json
import subprocess
import sys
import unittest
from pathlib import Path


SCRIPT = Path(__file__).with_name("frame_pacing.py")
INT64_MAX = 9223372036854775807
INTERVALS = [
    10_000_000, 16_000_000, 17_000_000, 20_000_000, 25_000_000,
    30_000_000, 33_333_333, 33_333_334, 40_000_000, 60_000_000,
]


def timestamps():
    result = [1_000_000_000]
    for interval in INTERVALS:
        result.append(result[-1] + interval)
    return result


def line(present):
    return f"{present - 1000} {present} {present + 1000}\n".encode("ascii")


def invoke(rows, header=b"16666667\n"):
    return subprocess.run(
        [sys.executable, "-I", "-B", "-S", str(SCRIPT)],
        input=header + b"".join(rows),
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
        timeout=10,
    )


class FramePacing(unittest.TestCase):
    def valid_rows(self):
        return [line(value) for value in timestamps()]

    def success(self, rows):
        result = invoke(rows)
        self.assertEqual(result.returncode, 0, result.stderr.decode("utf-8", "replace"))
        # 只接收一行 JSON，避免把诊断或多窗口数据混入结果。
        lines = result.stdout.splitlines()
        self.assertEqual(len(lines), 1)
        value = json.loads(lines[0].decode("utf-8"))
        self.assertEqual(set(value), {
            "validFrames", "durationMs", "fps", "p50Ms", "p95Ms", "p99Ms", "maxMs", "over33ms",
        })
        return value

    def test_eleven_frames_use_span_and_nearest_rank(self):
        result = self.success(self.valid_rows())
        span = sum(INTERVALS)
        self.assertEqual(result["validFrames"], 11)
        self.assertEqual(result["durationMs"], round(span / 1_000_000, 3))
        self.assertEqual(result["fps"], round(10 * 1_000_000_000 / span, 3))
        # 十个间隔按 nearest rank 取第 5、10、10 个值。
        self.assertEqual(result["p50Ms"], 25.0)
        self.assertEqual(result["p95Ms"], 60.0)
        self.assertEqual(result["p99Ms"], 60.0)
        self.assertEqual(result["maxMs"], 60.0)
        # 恰为 33333333 ns 的间隔不计入，超过一纳秒才计入。
        self.assertEqual(result["over33ms"], 3)

    def test_zero_and_sentinel_frames_are_filtered_in_each_column(self):
        rows = self.valid_rows()
        for column in range(3):
            for invalid in (0, INT64_MAX):
                fields = [2_000_000_000] * 3
                fields[column] = invalid
                rows.insert(3, (" ".join(map(str, fields)) + "\n").encode("ascii"))
        result = self.success(rows)
        self.assertEqual(result["validFrames"], 11)
        self.assertEqual(result["durationMs"], round(sum(INTERVALS) / 1_000_000, 3))
        self.assertEqual(result["over33ms"], 3)

    def test_fewer_than_ten_valid_frames_and_negative_values_fail(self):
        rows = self.valid_rows()[:9]
        for invalid in (b"", b"1 -1 1\n", b"-1 2 3\n", b"1 2 -3\n"):
            with self.subTest(invalid=invalid):
                result = invoke(rows + ([invalid] if invalid else []))
                self.assertEqual(result.returncode, 2)

    def test_malformed_rows_and_integer_overflow_fail(self):
        for invalid in (b"1 2\n", b"1 2 3 4\n", b"1 x 3\n",
                        f"1 {INT64_MAX + 1} 3\n".encode("ascii"),
                        f"{INT64_MAX + 1} 2 3\n".encode("ascii"),
                        f"1 2 {INT64_MAX + 1}\n".encode("ascii")):
            with self.subTest(invalid=invalid):
                result = invoke(self.valid_rows() + [invalid])
                self.assertEqual(result.returncode, 2)

    def test_duplicate_and_decreasing_present_timestamps_fail(self):
        values = timestamps()
        for changed in (values[4], values[4] - 1):
            with self.subTest(changed=changed):
                altered = values.copy()
                altered[5] = changed
                result = invoke([line(value) for value in altered])
                self.assertEqual(result.returncode, 2)

    def test_unreasonably_long_header_fails(self):
        result = invoke(self.valid_rows(), header=b"1" * 65536 + b"\n")
        self.assertEqual(result.returncode, 2)

    def test_placeholder_does_not_hide_negative_or_overflow_in_another_column(self):
        # 先校验整行的范围，再过滤未完成帧，不能让占位值掩盖坏数据。
        for placeholder in (0, INT64_MAX):
            for bad in (-1, INT64_MAX + 1):
                for placeholder_column in range(3):
                    for bad_column in range(3):
                        if bad_column == placeholder_column:
                            continue
                        with self.subTest(placeholder=placeholder, bad=bad,
                                          placeholder_column=placeholder_column, bad_column=bad_column):
                            fields = [2_000_000_000] * 3
                            fields[placeholder_column] = placeholder
                            fields[bad_column] = bad
                            invalid = (" ".join(map(str, fields)) + "\n").encode("ascii")
                            rows = self.valid_rows()
                            rows.insert(5, invalid)
                            self.assertEqual(invoke(rows).returncode, 2)

    def test_overlong_middle_row_is_rejected_even_when_mostly_spaces(self):
        for invalid in (b" " * 4096 + b"1 2 3\n", b" " * 4097 + b"\n"):
            with self.subTest(length=len(invalid)):
                rows = self.valid_rows()
                rows.insert(5, invalid)
                self.assertEqual(invoke(rows).returncode, 2)


if __name__ == "__main__":
    unittest.main()
