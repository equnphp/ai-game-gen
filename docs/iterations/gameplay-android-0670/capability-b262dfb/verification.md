# 界面、战术 AI、世界流式与联机能力增量验证

基线：`b262dfb440aeffa0760ecdbc95c59e438c837f26`。本轮只提交工程源码和验证文档，`quality_verified=false`，`release_permitted=false`。

## 实现范围

- 菜单来源页与返回修复；弹窗、暂停、帮助、结算均阻止工作流误触；交易失败保留已确认钱包并显示具体原因。
- 联机客户端限制四人房间和序号边界，超时进入不确定对账，迟到回执不再覆盖状态。
- 多人显示插值与权威坐标分离，导航、地面选点、碰撞与存档仍使用服务端位置；传送不滑动展示。
- 高级小队搜索在侧翼不可走时不再叠到同一目击点。
- 世界流式加载补充断通道后的同步完整地块回归；桌面专用布局测试不再在 Android 执行，离屏测试显式清理未提交纹理。

## 实际执行

- 0670 Android ARM64：本轮关键回归 15 项通过，见 `device-focused-final.log`。
- Windows x64：AI、菜单模型、结构、场景布局和发布页定向回归共 20 项通过，见 `windows-ai-structure.log`、`windows-layout-final.log`。
- 联机服务：真实 Java TLS、多客户端和租约接替共 38 项通过，见 `social-final.log`。
- 完整 Android 回归（测试平台修正前的构建）：1471 项通过、6 项失败、183 项忽略、3 项过滤，见 `device-full-0861.log`。6 项中 4 项是桌面布局断言误在 Android 执行，2 项是离屏纹理增量未清理；源码已修正。最终 Android 测试程序构建成功，但设备复验被自动审批拒绝，未重跑，不把这 6 项记为最终通过。
- 0670 在较早一次全量测试中离线，日志只保留到 551 项通过，不作为完整结果。

## Android 开发包

`editor-native/out/current-capability-check/apk-final/gradle/outputs/apk/debug/gamegen-editor-android-debug.apk`

- 大小：163414660 字节。
- SHA-256：`0f3ffcc3d88a675d91caa4da83ec0b72a855200b2c1c2258ededacfa09a1befc`。
- APK v2 开发签名和 ZIP 对齐检查通过，证书与上一版一致。
- 使用同代原生库、内嵌 OpenCode 组件及 FPS/世界模板；原生库身份见 `apk-receipt.json`。
- 自动审批拒绝向 0861 覆盖安装和启动，因此未安装、未做新包启动或截图验收。0670 当前离线。

## 边界

本轮未执行多手机弱网、公网部署、完整逐页逐态设计比较、独立游戏 APK 导出或商业发布验收。世界仍按 16 米分区，探索联机仍限四人；不得把本记录解释为完整商业级验收。
## 0861 复测补充

已按用户明确授权覆盖安装并启动新包，保留原应用数据。设备 base.apk 的 SHA-256 与本地一致（`0f3ffcc3d88a675d91caa4da83ec0b72a855200b2c1c2258ededacfa09a1befc`），启动进程为 4127，前台为 `com.aimeta.gamegen/.GameGenActivity`，启动日志未发现崩溃或 ANR。

完整 Android 回归共 1659 项：1473 项通过、3 项失败、183 项忽略。剩余 3 项是测试仍按桌面尺寸或旧阶段语气断言；已修正为按平台校验 44/34/36 高度，并同时覆盖“有阶段数据显示场景编辑状态”和“无阶段数据按对话阶段显示语气”。生产界面设计未改。修正后的 Windows 定向 6 项全部通过，最终 Android 测试程序构建成功。设备重新连接后完成全量复验：1660 项中 **1477 通过、0 失败、183 忽略**，见 `device-full-final-0861.log`。忽略项主要为外部样本、GPU/AAudio 或专项导出回执，未将其计为通过。