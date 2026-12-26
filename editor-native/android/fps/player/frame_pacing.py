#!/usr/bin/env python3
"""离线解析 Android ``dumpsys SurfaceFlinger --latency`` 单图层文本的展示帧间隔。

仅统计单窗口一次采样内相邻 actualPresent 的间隔，不能推断 GPU/渲染耗时，
也不能代表长期或全局表现。不连接设备，只读 stdin；输入有界（行数/行宽上限）。

用法: python -I -B -S frame_pacing.py < dumpsys.txt
成功: stdout 单行 JSON(validFrames/durationMs/fps/p50Ms/p95Ms/p99Ms/maxMs/over33ms)
拒绝: stderr 单行 JSON {"error","detail"}，退出码 2，错误码见各 Reject 调用。
"""

import json
import sys

INT64_MAX = 2**63 - 1        # 未完成帧的占位时间戳
MIN_FRAMES = 10              # 有效样本最小帧数
MAX_LINES = 100_000          # 输入行数上限
MAX_LINE_LEN = 4096          # 单行内容宽度上限
OVER33_NS = 33_333_333       # 33.333333ms 的纳秒值，间隔须严格大于才计数
EXIT_REJECT = 2              # 拒绝时的统一退出码


class Reject(Exception):
    """解析/统计被拒绝：携带机器可读错误码与补充说明。"""

    def __init__(self, code: str, detail: str = "") -> None:
        super().__init__(code)
        self.code = code
        self.detail = detail


def parse_int(token: str, lineno: int) -> int:
    """严格解析 ASCII 十进制整数(isascii+isdigit 排除非 ASCII 数字)。"""
    body = token[1:] if token[:1] in "+-" else token
    if not body.isascii() or not body.isdigit():
        raise Reject("BAD_NUMBER",
                     f"line {lineno}: not a decimal integer: {token!r}")
    if len(body) > 19:
        raise Reject("BAD_NUMBER", f"line {lineno}: timestamp too wide")
    return int(token, 10)


def parse_stream(stream):
    """有界读取并解析输入，返回 (有效 actualPresent 列表, 刷新周期纳秒)。

    readline 限宽、行数封顶，超长行直接拒绝，不让 int() 吃到无界输入；
    保持文件顺序即时做严格递增校验，不用排序掩盖乱序。
    """
    presents: list[int] = []
    refresh: int | None = None
    lineno = 0
    while True:
        lineno += 1
        # 多读 1 字符探测超长：读到上限且无换行符即说明该行未结束
        line = stream.readline(MAX_LINE_LEN + 1)
        if not line:
            break  # EOF
        if lineno > MAX_LINES:
            raise Reject("INPUT_TOO_LARGE", f"input exceeds {MAX_LINES} lines")
        if len(line) > MAX_LINE_LEN and not line.endswith("\n"):
            raise Reject("BAD_LINE", f"line {lineno}: line too long")
        line = line.strip()
        if lineno == 1:
            parts = line.split()
            if len(parts) != 1:
                raise Reject("BAD_HEADER",
                             "first line must be a single integer (refresh period ns)")
            refresh = parse_int(parts[0], lineno)
            if refresh < 0:
                raise Reject("NEGATIVE_HEADER", "refresh period is negative")
            if refresh > INT64_MAX:
                raise Reject("BAD_HEADER", "refresh period out of int64 range")
            continue
        if not line:
            continue  # 纯空白行：忽略
        fields = line.split()
        if len(fields) != 3:
            raise Reject("BAD_LINE",
                         f"line {lineno}: expected 3 columns, got {len(fields)}")
        a, b, c = [parse_int(f, lineno) for f in fields]
        # 负数/越界先于占位过滤拒绝，坏数据不得借 INT64_MAX 行蒙混
        if a < 0 or b < 0 or c < 0:
            raise Reject("NEGATIVE_SAMPLE", f"line {lineno}: negative timestamp")
        if a > INT64_MAX or b > INT64_MAX or c > INT64_MAX:
            raise Reject("BAD_LINE", f"line {lineno}: timestamp out of int64 range")
        if 0 in (a, b, c) or INT64_MAX in (a, b, c):
            continue  # 空槽、缺失展示时刻和未完成帧均不参与统计
        # 顺序校验只看 actualPresent：同一图层的展示时刻必须严格递增
        if presents:
            if b == presents[-1]:
                raise Reject("DUPLICATE_PRESENT",
                             f"line {lineno}: duplicate actualPresent")
            if b < presents[-1]:
                raise Reject("OUT_OF_ORDER",
                             f"line {lineno}: actualPresent goes backwards")
        presents.append(b)
    if refresh is None:
        raise Reject("BAD_HEADER", "empty input")
    return presents, refresh


def nearest_rank(sorted_ms: list[float], pct: int) -> float:
    """nearest-rank：rank = ceil(pct/100*n)，整数运算避免浮点取错档。"""
    n = len(sorted_ms)
    return sorted_ms[(pct * n + 99) // 100 - 1]


def analyze(presents: list[int]) -> dict:
    """基于有效 actualPresent 序列计算单次采样的帧间隔统计。"""
    n = len(presents)
    if n < MIN_FRAMES:
        raise Reject("TOO_FEW_FRAMES", f"valid frames {n} < {MIN_FRAMES}")
    intervals_ns = [cur - prev for prev, cur in zip(presents, presents[1:])]
    # 33.333333ms 恰为 33333333ns，整数纳秒比较避免浮点误差
    over33 = sum(1 for d in intervals_ns if d > OVER33_NS)
    intervals_ms = sorted(d / 1_000_000 for d in intervals_ns)
    duration_ms = (presents[-1] - presents[0]) / 1_000_000
    # n 个展示时刻覆盖 n-1 个间隔；严格递增保证 duration_ms > 0 不除零
    fps = (n - 1) / (duration_ms / 1000.0)
    return {
        "validFrames": n,
        "durationMs": round(duration_ms, 3),
        "fps": round(fps, 3),
        "p50Ms": round(nearest_rank(intervals_ms, 50), 3),
        "p95Ms": round(nearest_rank(intervals_ms, 95), 3),
        "p99Ms": round(nearest_rank(intervals_ms, 99), 3),
        "maxMs": round(intervals_ms[-1], 3),
        "over33ms": over33,
    }


def main() -> int:
    try:
        presents, _refresh_ns = parse_stream(sys.stdin)
        result = analyze(presents)
    except UnicodeError:
        print('{"error":"BAD_ENCODING"}', file=sys.stderr)
        return EXIT_REJECT
    except Reject as exc:
        # ensure_ascii 保证任意终端编码可写
        payload = {"error": exc.code}
        if exc.detail:
            payload["detail"] = exc.detail
        print(json.dumps(payload, ensure_ascii=True, separators=(",", ":")),
              file=sys.stderr)
        return EXIT_REJECT
    print(json.dumps(result, ensure_ascii=True, separators=(",", ":")))
    return 0


if __name__ == "__main__":
    sys.exit(main())
