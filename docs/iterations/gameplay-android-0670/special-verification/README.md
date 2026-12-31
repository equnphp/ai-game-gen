# 特殊回归、UI 对照与对话生产链进度

基线：`23b4a50`。`quality_verified=false`，`release_permitted=false`。

## 已执行

- 重新构建 `gg-motion-authoring-tests`，使用当前 Core 源码执行 `--emit-snapshots` 成功，生成 `GG_MOTION_SAMPLES`、`GG_MOTION_GATE`、`GG_MOTION_TRANSFER` 等同次快照。
- Windows：`motion_snapshot --ignored` 共 164 项，**136 通过、28 失败**。28 项全部是 Windows 没有 `SlotStore` 持久实现而返回 `MOVE_SAVE_STORAGE`，不能视为产品缺陷或通过。
- Linux：相同快照与 164 项用例 **164 通过、0 失败**，其中包含全部 28 项文件锁、目录同步和中断恢复；剩余 4 项明确断言必须 Android ARM64，未在 Linux 冒充通过。
- Linux 对话生产链：方案编译与候选重开、仅讨论不生成、拒绝脚本和未知字段，**3 项通过**。临时 WSL 工具链与构建目录已删除。
- Windows 真实 GPU：`device_smoke_draws_scene_into_offscreen_texture`、`device_actor_surfaces_use_light_direction_and_footprint` **2 项通过**。
- UI 工具：新增 `ui_capture_compare.py`，支持 ADB 截图、RGBA 转 PNG、排除区域披露、逐像素差异、叠图和 HTML 报告；自身 3 项测试通过。
- UI 状态：`android-project-dialogue-v1.json` 已映射 18 个竖屏和 5 个横屏状态；`render_dialogue` 扩展为 23 个状态，输出设计尺寸的原始像素。
- 对话生产链：新增 `production_tests.rs`，覆盖方案到可编译玩法、候选保存重开、仅讨论不生成、拒绝脚本和未知字段。Linux 已执行 3 项通过；Linux 可移植改动完成后 Android 测试程序也重新构建成功，真机执行待设备恢复。
- 特殊测试入口：`run_android_special_tests.py` 支持快照、对话渲染、GPU、AAudio、Core/SQLite ABI 和对话生产链；真实动捕原件缺失时登记 `not_run`，不使用合成数据替代。Dry-run 通过。

## 待设备恢复后执行

```powershell
python editor-native/tools/run_android_special_tests.py --serial T25040861
python editor-native/tools/ui_capture_compare.py editor-native/ui-verification/android-project-dialogue-v1.json --out editor-native/out/ui-compare --compare-only
```

1. Android 存档持久化 28 项、GPU/AAudio 专项、Core/SQLite ABI 和对话生产链。
2. 拉回 23 个 RGBA 文件并生成设计稿差异报告；差异不为零时逐项修复后重拍。
3. 提供真实 `walk.bvh`、`axis.bvh` 后再开启对应动捕用例；没有原件时继续标记未运行。
4. 本轮没有真机截图、触控、音频或模型调用结果，不将工具就绪当作 UI 已一致或完整制作闭环已验收。