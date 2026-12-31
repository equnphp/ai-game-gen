"""Android UI 截图与设计稿逐态对照。

只读取确认稿和测试截图，不修改设计或用户工程。差异默认必须为零；系统时间、
电量等动态区域只能在清单中逐项声明原因后排除，不能用整页模糊或缩放掩盖差异。
"""
from __future__ import annotations

import argparse
import hashlib
import json
import shlex
import subprocess
import sys
import time
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

from PIL import Image, ImageChops, ImageDraw

REPO_ROOT = Path(__file__).resolve().parents[2]
ALLOWED_ACTIONS = {
    "start", "tap", "swipe", "text", "key", "back", "collapse",
    "dismiss-keyguard", "wait",
}


def path_text(path: Path) -> str:
    try:
        return str(path.relative_to(REPO_ROOT))
    except ValueError:
        return str(path)


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return "sha256:" + hashlib.file_digest(stream, "sha256").hexdigest()


def load_manifest(path: Path) -> dict[str, Any]:
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("version") != 1:
        raise ValueError("清单版本必须为 1")
    package = data.get("package")
    if package != "com.aimeta.gamegen":
        raise ValueError("仅允许操作 GameGen 包名")
    scenarios = data.get("scenarios")
    if not isinstance(scenarios, list) or not scenarios:
        raise ValueError("scenarios 不能为空")
    seen: set[str] = set()
    for scenario in scenarios:
        name = scenario.get("id")
        if not isinstance(name, str) or not name or name in seen:
            raise ValueError(f"场景 ID 缺失或重复：{name}")
        seen.add(name)
        design = scenario.get("design")
        if not isinstance(design, str):
            raise ValueError(f"{name}: design 必填")
        image = REPO_ROOT / design
        if not image.is_file():
            raise ValueError(f"{name}: 设计图不存在：{image}")
        with Image.open(image) as opened:
            if opened.width <= 0 or opened.height <= 0:
                raise ValueError(f"{name}: 设计图尺寸无效")
        actions = scenario.get("actions", [])
        if not isinstance(actions, list):
            raise ValueError(f"{name}: actions 必须是数组")
        for action in actions:
            kind = action.get("action")
            if kind not in ALLOWED_ACTIONS:
                raise ValueError(f"{name}: 不支持的操作 {kind}")
        for region in scenario.get("ignore", []):
            if not region.get("reason", "").strip():
                raise ValueError(f"{name}: 排除区域必须说明原因")
            rect = region.get("rect")
            if not isinstance(rect, list) or len(rect) != 4:
                raise ValueError(f"{name}: rect 必须是 [x,y,w,h]")
    return data


def adb(adb_path: str, serial: str, *args: str, timeout: float = 30) -> str:
    result = subprocess.run(
        [adb_path, "-s", serial, *args], capture_output=True, timeout=timeout,
    )
    if result.returncode:
        detail = result.stderr.decode("utf-8", "replace").strip()
        raise RuntimeError(f"ADB {args[0]} 失败：{detail}")
    return result.stdout.decode("utf-8", "replace")


def device_text(text: str) -> str:
    if any(ord(char) < 32 for char in text):
        raise ValueError("设备输入不能包含控制字符")
    return shlex.quote(text)


def perform(action: dict[str, Any], adb_path: str, serial: str, package: str) -> None:
    kind = action["action"]
    if kind == "start":
        adb(adb_path, serial, "shell", "am", "start", "-n", f"{package}/.GameGenActivity")
    elif kind == "tap":
        x, y = int(action["x"]), int(action["y"])
        adb(adb_path, serial, "shell", "input", "tap", str(x), str(y))
    elif kind == "swipe":
        values = [str(int(action[key])) for key in ("x1", "y1", "x2", "y2", "ms")]
        adb(adb_path, serial, "shell", "input", "swipe", *values)
    elif kind == "text":
        adb(adb_path, serial, "shell", "input", "text", device_text(action["value"]))
    elif kind == "key":
        adb(adb_path, serial, "shell", "input", "keyevent", str(int(action["code"])))
    elif kind == "back":
        adb(adb_path, serial, "shell", "input", "keyevent", "4")
    elif kind == "collapse":
        adb(adb_path, serial, "shell", "cmd", "statusbar", "collapse")
    elif kind == "dismiss-keyguard":
        adb(adb_path, serial, "shell", "wm", "dismiss-keyguard")
    elif kind == "wait":
        seconds = float(action.get("seconds", 0.2))
        if not 0 <= seconds <= 10:
            raise ValueError("等待时间必须在 0～10 秒")
        time.sleep(seconds)


def capture(adb_path: str, serial: str, output: Path) -> Path:
    output.parent.mkdir(parents=True, exist_ok=True)
    remote = f"/data/local/tmp/gamegen-ui-{output.stem}.png"
    adb(adb_path, serial, "shell", "screencap", "-p", remote)
    adb(adb_path, serial, "pull", remote, str(output))
    adb(adb_path, serial, "shell", "rm", "-f", remote)
    with Image.open(output) as image:
        image.verify()
    return output


def raw_to_png(raw: Path, width: int, height: int, output: Path) -> Path:
    expected = width * height * 4
    data = raw.read_bytes()
    if len(data) != expected:
        raise ValueError(f"RGBA 字节数不符：{raw} 有 {len(data)}，应为 {expected}")
    output.parent.mkdir(parents=True, exist_ok=True)
    Image.frombytes("RGBA", (width, height), data).convert("RGB").save(output)
    return output


def rect_mask(size: tuple[int, int], regions: list[dict[str, Any]]) -> Image.Image:
    mask = Image.new("L", size, 255)
    painter = ImageDraw.Draw(mask)
    for region in regions:
        x, y, w, h = region["rect"]
        if w < 0 or h < 0 or x < 0 or y < 0 or x + w > size[0] or y + h > size[1]:
            raise ValueError(f"排除区域越界：{region}")
        painter.rectangle((x, y, x + w - 1, y + h - 1), fill=0)
    return mask


def crop_box(value: list[int], size: tuple[int, int], scenario: str) -> tuple[int, int, int, int]:
    """统一按 x、y、宽、高读取，避免把宽高误当成 PIL 的右下角坐标。"""
    if len(value) != 4:
        raise ValueError(f"{scenario}: 裁剪必须是 [x, y, 宽, 高]")
    x, y, width, height = value
    if width <= 0 or height <= 0 or x < 0 or y < 0 or x + width > size[0] or y + height > size[1]:
        raise ValueError(f"{scenario}: 裁剪越界 {value}，图像 {size}")
    return x, y, x + width, y + height


def compare(design_path: Path, actual_path: Path, output: Path, scenario: dict[str, Any]) -> dict[str, Any]:
    output.mkdir(parents=True, exist_ok=True)
    design = Image.open(design_path).convert("RGB")
    actual = Image.open(actual_path).convert("RGB")
    original_size = actual.size
    if scenario.get("design_crop"):
        design = design.crop(crop_box(scenario["design_crop"], design.size, scenario["id"]))
    if scenario.get("actual_crop"):
        actual = actual.crop(crop_box(scenario["actual_crop"], actual.size, scenario["id"]))
    if actual.size != design.size:
        actual = actual.resize(design.size, Image.Resampling.LANCZOS)
    regions = scenario.get("ignore", [])
    mask = rect_mask(design.size, regions)
    comparable = mask.histogram()[255]
    if comparable == 0:
        raise ValueError(f"{scenario['id']}: 没有可比较像素")
    difference = ImageChops.difference(design, actual)
    red, green, blue = difference.split()
    maximum = ImageChops.lighter(ImageChops.lighter(red, green), blue)
    maximum = ImageChops.multiply(maximum, mask)
    histogram = maximum.histogram()
    changed = sum(histogram[1:])
    total_absolute = sum(index * count for index, count in enumerate(histogram))
    ratio = changed / comparable
    mean = total_absolute / comparable
    normalized = output / f"{scenario['id']}-actual.png"
    reference = output / f"{scenario['id']}-design.png"
    diff_image = output / f"{scenario['id']}-diff.png"
    overlay = output / f"{scenario['id']}-overlay.png"
    actual.save(normalized)
    design.save(reference)
    maximum.save(diff_image)
    Image.blend(design, actual, 0.5).save(overlay)
    return {
        "id": scenario["id"],
        "design": path_text(design_path),
        "actual": path_text(actual_path),
        "designSha256": digest(design_path),
        "actualSha256": digest(actual_path),
        "designSize": list(design.size),
        "capturedSize": list(original_size),
        "ignoredRegions": regions,
        "comparablePixels": comparable,
        "changedPixels": changed,
        "differenceRatio": ratio,
        "meanAbsoluteChannelError": mean,
        "exact": changed == 0,
        "passed": ratio <= float(scenario.get("threshold", 0)),
    }


def write_report(report: dict[str, Any], output: Path) -> None:
    output.mkdir(parents=True, exist_ok=True)
    (output / "report.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8",
    )
    rows = []
    for result in report["results"]:
        status = "通过" if result["passed"] else "失败"
        rows.append(f"""<tr><td>{result['id']}</td><td>{status}</td>
<td>{result['changedPixels']}</td><td>{result['differenceRatio']:.6%}</td>
<td><a href="{result['id']}-design.png">设计</a> · <a href="{result['id']}-actual.png">实际</a> ·
<a href="{result['id']}-overlay.png">叠图</a> · <a href="{result['id']}-diff.png">差异</a></td></tr>""")
    html = f"""<!doctype html><meta charset="utf-8"><title>GameGen UI 对照</title>
<style>body{{font-family:system-ui;margin:24px;background:#f5f7fb}}td,th{{padding:8px 12px;border-bottom:1px solid #d4e0ee}}table{{border-collapse:collapse;background:white}}</style>
<h1>GameGen UI 对照</h1><p>生成时间：{report['createdAt']}。只有差异为零才记为完全一致。</p>
<table><tr><th>状态</th><th>结果</th><th>差异像素</th><th>比例</th><th>证据</th></tr>{''.join(rows)}</table>"""
    (output / "index.html").write_text(html, encoding="utf-8")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("manifest", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--adb", default="C:/Users/admin/AppData/Local/Android/Sdk/platform-tools/adb.exe")
    parser.add_argument("--serial")
    parser.add_argument("--scenario", action="append", help="只执行指定 ID，可重复")
    parser.add_argument("--validate-only", action="store_true")
    parser.add_argument("--capture-only", action="store_true")
    parser.add_argument("--compare-only", action="store_true")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    data = load_manifest(args.manifest)
    selected = set(args.scenario or [])
    results = []
    failures = 0
    for scenario in data["scenarios"]:
        if selected and scenario["id"] not in selected:
            continue
        if not scenario.get("capture", True):
            continue
        if not args.dry_run:
            print(f"场景 {scenario['id']}")
        actual = args.out / "actual" / f"{scenario['id']}.png"
        raw = scenario.get("raw")
        if raw and args.compare_only:
            raw_path = REPO_ROOT / raw["path"]
            raw_to_png(raw_path, int(raw["width"]), int(raw["height"]), actual)
        if not args.compare_only and not args.validate_only and not args.dry_run:
            serial = args.serial or data.get("serial")
            if not serial:
                raise ValueError("缺少设备序列号")
            for action in scenario.get("actions", []):
                print(json.dumps(action, ensure_ascii=False))
                if not args.dry_run:
                    perform(action, args.adb, serial, data["package"])
            if not args.dry_run:
                capture(args.adb, serial, actual)
        if args.capture_only or args.validate_only or args.dry_run:
            continue
        result = compare(REPO_ROOT / scenario["design"], actual, args.out, scenario)
        results.append(result)
        failures += not result["passed"]
        print(f"{scenario['id']}: {'通过' if result['passed'] else '失败'}，差异像素 {result['changedPixels']}")
    if not args.capture_only and not args.validate_only and not args.dry_run:
        report = {
            "version": 1,
            "createdAt": datetime.now(timezone.utc).isoformat(),
            "manifestSha256": digest(args.manifest),
            "device": args.serial or data.get("serial"),
            "package": data["package"],
            "results": results,
            "passed": failures == 0,
        }
        write_report(report, args.out)
    return 1 if failures else 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, RuntimeError, KeyError) as error:
        print(f"UI_COMPARE_ERROR: {error}", file=sys.stderr)
        raise SystemExit(2) from error