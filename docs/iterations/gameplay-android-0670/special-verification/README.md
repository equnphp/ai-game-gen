# 特殊回归、UI 对照与对话生产链进度

基线：`a7821ad`。`quality_verified=false`，`release_permitted=false`。

## 本轮已在 0861 执行

- Android 运动回归：`169 passed / 0 failed`，包含存档锁、目录同步、中断恢复和 4 项 Android ARM64 专属用例。远端临时目录已清理。
- 对话渲染：`window::phone_dialogue::tests::render_dialogue` 在真实 Android GPU 上完成 23 个状态离屏绘制并通过像素结构断言。最终同版完整回归已通过：运动 169、对话渲染 1（23 态）、生产链 3、AAudio 2、GPU 6、ABI 1。
- 对话生产链：`project_dialogue::production::production_tests` 3 项通过（方案编译与候选重开、仅讨论不生成、拒绝脚本和未知字段）。
- AAudio：立体声写入与停止、天气 PCM 写入与流关闭，2 项通过。
- GPU：离屏场景回读、光照与闪光释放、蒙皮缓存与回退、人物光照、连发与恢复、人物步态，6 项通过。
- Core/SQLite ABI：`actor_v5_core_reopen` 1 项通过。修正了测试脚本重复添加 `sha256:` 前缀的问题。
- Windows 真实 GPU：场景回读与人物光照 2 项通过。
- Linux：运动 164 项通过；4 项明确要求 Android ARM64，未在 Linux 冒充通过。对话生产链 3 项通过。
- Windows 运动：136 项通过、28 项因 Windows 没有 `SlotStore` 持久实现返回 `MOVE_SAVE_STORAGE`，按平台限制记录，不计为通过。

## UI 对照

- 23 个状态已按确认稿尺寸回传原始像素，并生成 `editor-native/out/ui-compare/report.json`、实际图、设计图、差异图和叠图。
- 已修正：方案面板主操作固定在底部；横屏弹层改为右侧半屏工作区；发送确认使用配对授权计划；补齐手改冲突状态；详情、交付物、历史改为全屏面板；方案卡补充依赖状态、未采用标记和影响说明；修正 13～23 的状态映射和裁剪坐标。
- 逐像素阈值仍为 0，当前 23 个状态均未达到 100% 一致：差异比例最小 0.077、中位 0.550、最大 0.818，`exact` 为 0。差异主要来自字体光栅化、行高、间距、部分页面内容结构和系统状态栏区域；不能用“已渲染”代替“已一致”。
- 比较时按应用内容对齐：竖屏设计稿裁掉系统状态栏区域，横屏裁掉画板标题和外侧留白；排除区域和裁剪坐标均在清单中明示。

## 尚未完成

- 真实动捕：未提供 `walk.bvh`、`axis.bvh` 原件，相关用例保持 `not_run`，未用合成样本替代。
- UI：需继续逐页修复差异并重拍，当前不能宣称 100% 一致。
- 完整制作闭环：0861 已完成密钥加密保存、OpenCode 进程启动和模型请求发送。失败点已定位为认证：桌面 `bigmodel.txt` 的密钥属于通用 API（首行 `/api/v1`），GameGen 固定使用 Coding Plan `/api/coding/paas/v4`；同一密钥桌面最小请求返回 401，Android 事件流返回 `EOFException`。未切换按量付费，未生成游戏。
- 183 项忽略用例中的 Windows 持久化 28 项属于平台能力缺口；GPU、AAudio、Android ARM64 和 ABI 已补齐本轮可执行环境。

## 复验命令

```powershell
python editor-native/tools/run_android_special_tests.py --serial T25040861 --only motion,dialogue,production,gpu,audio
python editor-native/tools/ui_capture_compare.py editor-native/ui-verification/android-project-dialogue-v1.json --out editor-native/out/ui-compare --compare-only
```
