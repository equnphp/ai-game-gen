"""在 Android 真机执行特殊回归并回传原始证据。

不读取用户工程，不修改 GameGen 数据。真实动捕文件缺失时只跳过对应用例并记录，
不以合成样本替代。所有测试二进制、快照和原始像素均放在独立临时目录。
"""
from __future__ import annotations

import argparse
import atexit
import hashlib
import json
import shlex
import subprocess
import time
import uuid
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
TEST_BINARY = Path("H:/OpenGameGen/GameGen-local-tools/egui-android-target/aarch64-linux-android/debug/build/gamegen-editor-native/849ff6d9b5511283/out/gamegen_editor_native-849ff6d9b5511283")
NATIVE_DIR = REPO / "editor-native/out/android-opencode-service-20261218/fps-mobile-core"
CXX = Path("H:/OpenGameGen/GameGen-local-tools/android-ndk-r27d/toolchains/llvm/prebuilt/windows-x86_64/sysroot/usr/lib/aarch64-linux-android/libc++_shared.so")


def file_hash(path: Path) -> str:
    with path.open("rb") as stream:
        return "sha256:" + hashlib.file_digest(stream, "sha256").hexdigest()


def call(adb: str, serial: str, *args: str, timeout: int = 120) -> str:
    result = subprocess.run([adb, "-s", serial, *args], capture_output=True, timeout=timeout)
    if result.returncode:
        tail = result.stderr.decode("utf-8", "replace")[-5000:]
        raise RuntimeError(f"ADB {args[:3]} 失败：{tail}")
    return result.stdout.decode("utf-8", "replace")


def push(adb: str, serial: str, source: Path, target: str) -> None:
    call(adb, serial, "push", str(source), target)


def shell(adb: str, serial: str, command: str, timeout: int = 120) -> str:
    return call(adb, serial, "shell", command, timeout=timeout)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--serial", required=True)
    parser.add_argument("--adb", default="C:/Users/admin/AppData/Local/Android/Sdk/platform-tools/adb.exe")
    parser.add_argument("--test-binary", type=Path, default=Path(TEST_BINARY))
    parser.add_argument("--native-dir", type=Path, default=Path(NATIVE_DIR))
    parser.add_argument("--cxx", type=Path, default=Path(CXX))
    parser.add_argument("--out", type=Path, default=REPO / "editor-native/out/special-verification")
    parser.add_argument("--mocap-dir", type=Path, help="含 walk.bvh 与 axis.bvh 的真实样本目录")
    parser.add_argument("--require-mocap", action="store_true")
    parser.add_argument("--only", help="逗号分组：motion,dialogue,gpu,audio,production")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    for path in [args.test_binary, args.cxx]:
        if not path.is_file():
            raise ValueError(f"测试输入缺失：{path}")
    for name in ["gg-motion-authoring-tests", "libgg_sqlite3.so", "libggcore.so"]:
        if not (args.native_dir / name).is_file():
            raise ValueError(f"原生组件缺失：{args.native_dir / name}")
    if args.require_mocap and not args.mocap_dir:
        raise ValueError("要求动捕验证时必须提供 --mocap-dir")
    if args.dry_run:
        groups = set((args.only or "motion,dialogue,gpu,audio,production").split(","))
        print(json.dumps({"serial": args.serial, "groups": sorted(groups), "testBinary": str(args.test_binary), "nativeDir": str(args.native_dir), "out": str(args.out.resolve())}, ensure_ascii=False, indent=2))
        return 0
    out = args.out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    remote = f"/data/local/tmp/gg-special-{uuid.uuid4().hex[:12]}"
    atexit.register(lambda: _cleanup(args.adb, args.serial, remote))
    shell(args.adb, args.serial, f"mkdir -p {remote}/motion-samples {remote}/ui-capture")
    for source, name in [
        (args.test_binary, "gamegen-tests"),
        (args.cxx, "libc++_shared.so"),
        (args.native_dir / "gg-motion-authoring-tests", "gg-motion-authoring-tests"),
        (args.native_dir / "libgg_sqlite3.so", "libgg_sqlite3.so"),
        (args.native_dir / "libggcore.so", "libggcore.so"),
    ]:
        push(args.adb, args.serial, source, f"{remote}/{name}")
    shell(args.adb, args.serial, f"chmod 700 {remote}/gamegen-tests {remote}/gg-motion-authoring-tests")
    shell(args.adb, args.serial, f"chmod 600 {remote}/libc++_shared.so {remote}/libgg_sqlite3.so {remote}/libggcore.so")
    if args.mocap_dir:
        for name in ["walk.bvh", "axis.bvh"]:
            path = args.mocap_dir / name
            if not path.is_file():
                raise ValueError(f"动捕原件缺失：{path}")
            push(args.adb, args.serial, path, f"{remote}/{name}")
    groups = set((args.only or "motion,dialogue,gpu,audio,production").split(","))
    report: dict = {"serial": args.serial, "remote": remote, "groups": {}, "not_run": []}

    def run(name: str, command: str, timeout: int = 600) -> None:
        print(f"执行 {name}")
        started = time.time()
        result = subprocess.run(
            [args.adb, "-s", args.serial, "shell", command],
            capture_output=True, timeout=timeout,
        )
        text = result.stdout.decode("utf-8", "replace") + result.stderr.decode("utf-8", "replace")
        (out / f"{name}.log").write_text(text, encoding="utf-8")
        report["groups"][name] = {
            "returncode": result.returncode,
            "seconds": round(time.time() - started, 3),
            "log": f"{name}.log",
        }
        if result.returncode:
            raise RuntimeError(f"{name} 失败，见 {out / (name + '.log')}")

    if "motion" in groups:
        report_path = f"{remote}/motion-samples/report.log"
        run("motion-snapshots", f"cd {remote} && LD_LIBRARY_PATH={remote} ./gg-motion-authoring-tests {remote}/motion-samples --emit-snapshots > {report_path}")
        call(args.adb, args.serial, "pull", report_path, str(out / "motion-samples-report.log"))
        run("motion-editor", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} GG_MOTION_SAMPLES={report_path} ./gamegen-tests motion_snapshot --ignored --test-threads=1")
    if "dialogue" in groups:
        try:
            run("dialogue-render", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} GG_UI_CAPTURE_DIR={remote}/ui-capture ./gamegen-tests --ignored --exact window::phone_dialogue::tests::render_dialogue --test-threads=1")
        finally:
            # 即使像素断言失败也回传已生成的状态图，供逐页比较和修复定位。
            (out / "ui-capture").mkdir(parents=True, exist_ok=True)
            for number in range(1, 24):
                name = f"dialogue-{number}.rgba"
                call(args.adb, args.serial, "pull", f"{remote}/ui-capture/{name}", str(out / "ui-capture" / name))
    if "production" in groups:
        run("dialogue-production", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} ./gamegen-tests project_dialogue::production::production_tests --test-threads=1")
    if "audio" in groups:
        run("aaudio", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} ./gamegen-tests --ignored --exact --test-threads=1 viewport::fps::gun_audio::device::device_stereo_write_and_stop weather_output::tests::device_writes_pcm_and_stop_closes_stream")
    if "gpu" in groups:
        tests = [
            "viewport::draw::tests::device_smoke_draws_scene_into_offscreen_texture",
            "viewport::draw::tests::device_lighting_changes_surface_and_releases_flash",
            "viewport::draw::skin::tests::device_matches_cpu_on_cached_pose_and_fallback",
            "viewport::draw::actor_material_tests::device_actor_surfaces_use_light_direction_and_footprint",
            "viewport::fps::shooting_tests::device_burst_and_recovery",
            "viewport::fps::shooting_tests::device_human_gait",
        ]
        if args.mocap_dir:
            tests += [
                "viewport::actor_preview::tests::real_mocap_pixels",
                "viewport::fps::sentinel::human::actor::tests::combat_cast_pixels",
                "viewport::fps::sentinel::human::actor::tests::original_inputs_after_update",
                "asset3d::skin::performance::tests::reference_file_on_two_bodies",
            ]
        else:
            report["not_run"].append({
                "group": "mocap",
                "reason": "未提供真实 walk.bvh 与 axis.bvh；未用合成样本替代",
            })
        run("gpu", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} ./gamegen-tests --ignored --exact --test-threads=1 " + " ".join(tests))
        # ABI 夹具合同要求 64 位十六进制；file_hash 带算法前缀，传入前去掉。
        core = file_hash(args.native_dir / "libggcore.so").removeprefix("sha256:")
        sqlite = file_hash(args.native_dir / "libgg_sqlite3.so").removeprefix("sha256:")
        run("actor-abi", f"cd {remote} && TMPDIR={remote} LD_LIBRARY_PATH={remote} GG_ACTOR_CORE_SHA256={core} GG_ACTOR_SQLITE_SHA256={sqlite} ./gamegen-tests --ignored --exact --test-threads=1 actor_adoption_tests::actor_v5_core_reopen")
    (out / "summary.json").write_text(json.dumps(report, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"特殊回归完成：{out}")
    return 0


def _cleanup(adb: str, serial: str, remote: str) -> None:
    try:
        shell(adb, serial, f"rm -rf {remote}")
    except Exception:
        pass


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as error:
        print(f"SPECIAL_TESTS_ERROR: {error}")
        raise SystemExit(2) from error
