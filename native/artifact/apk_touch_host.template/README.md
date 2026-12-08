# APK 主视口触控宿主材料

对应架构合同 `architecture/full-local-v1/packages/android-apk-main-touch-host.1/`（README.md、TOUCH-2-IMPLEMENTATION.md、material-policy.json、touch-host-binding.schema.json、wasm-build-binding.json）。本目录是源码模板；安装进 `gg-apk-offline-installation/1` 时的路径与角色：

| 源文件 | 安装路径 | 角色 |
|---|---|---|
| `index.template.html` | `assets/game/index.html` | bootstrap.bootstrapEntry |
| `apk-player-bootstrap.js` | `assets/game/host/apk-player-bootstrap.js` | bootstrap.bootstrapScript |
| `apk-main-touch-game-config.template.json` | `templates/apk-main-touch-game-config.template.json`，生成 `assets/game/game-config.json` | bootstrap.configTemplate |
| `apk-touch-host.js` | `assets/game/host/apk-touch-host.js` | touchHost.touchHost |
| `../h5/touch-host.template/touch-host.core.js` | `assets/game/host/apk-touch-core.js` | touchHost.touchCore |

页面脚本顺序固定为 `runtime/game-runtime.js`、`host/apk-touch-core.js`、`host/apk-touch-host.js`、`host/apk-player-bootstrap.js`，全部是 `defer` 经典脚本；CSP 只允许同源脚本与 `wasm-unsafe-eval`，页面没有内联脚本、内联事件或内联样式。

## 启动脚本怎么维护

`apk-player-bootstrap.js` 由 `compose_bootstrap.py` 拼接，不直接编辑：

- 前段是 H5 整图 PNG 路线共用的 WebGL 呈现器 `../h5/quad80-png.template`，仅去掉行首 `export`，函数体逐字节保留，APK 不另维护副本；
- 后段是本目录的 `apk-player-bootstrap.body.js`。

改动启动逻辑后运行 `python compose_bootstrap.py --write`；不带参数只核对已拼好的文件与两份来源一致，不一致退出 1。拼接结果会进入 WASM 档位 `gg-wasm32-apk-main-touch-dev-1` 的 `touchDevelopmentInputs.hostInputs.bootstrap`，所以材料一改，`profileHash` 随之变化。

## 行为要点

- 画面等比居中显示，黑边不产生接触；已在画面内按下的触点移出画面后持续到抬起或取消。
- 触控核心每次 `flush()` 只送出一个有序接触批，启动脚本在每次普通 pump 前调用一次；`render.frame.submit` 的回执被下一次 pump 消费后，该帧才成为可命中目标。
- 失焦、隐藏、进入后台、表面替换或 WebGL 上下文丢失时先取消旧代次并丢弃旧队列；恢复后要等新的已绘制帧才重新接受按下。
- `GameGenApkPlayer.lifecycle('pause' | 'resume' | 'reset')` 供受信宿主经 `evaluateJavascript` 通知原生生命周期；页面不开放任何 JavaScript 到原生的桥。
- 配置模板中的 `{{…}}` 由装配方按同一次构建填入；`touchHost` 字段是 Schema 的 `gameConfigBinding` 对象，启动脚本核对其档位、规则摘要与运行时身份一致。

## 构建与验证边界

WASM 由 `native/game/CMakeLists.txt` 的 `gg_game` 以 `GG_RUNTIME_PROFILE=gg-wasm32-apk-main-touch-dev-1` 构建，宿主库使用只含 `gg_host_bridge` 的 `native/game/apk-host-library.js`。页面材料目前只做过语法检查与拼接一致性核对；未在真实 WebView、WASM 实档页面或真机上验证触控、布局与生命周期。