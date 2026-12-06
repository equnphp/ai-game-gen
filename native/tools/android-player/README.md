# Android 离线玩家壳

固定启动类为 org.gamegen.player.PlayerActivity。WebViewAssetLoader 把 https://appassets.androidplatform.net/assets/game/index.html 与同源清单项映射到 APK 的 assets/game/。包没有网络、文件选择、设备权限或编辑器桥。装载器拒绝外源、编码路径穿越和缺失资产。WebView 启用受信页的 JavaScript 与同源 DOM 存储，原生活动负责暂停、恢复和销毁。

当前目录提供两条本机离线工具入口。

- **prepare-shell** 编译并回读固定 classes.dex，导出处置后的壳资源、manifest 模型和 AndroidX 许可。资源原件包含五种密度图标与 API 26 adaptive 图标。记录 Java 源、Android SDK、D8 及实际进入 DEX 的 WebViewAssetLoader、Core Pair 闭包。此 DEX 可由后续已激活的组装器复用。
- **template-probe** 以 SDK 36 revision 2 和 Build Tools 36.0.0 构建本机壳探针。按调用方给出的回执摘要取同一固定 DEX 和资源原件，在组装时用 AAPT2、zipalign 及 SDK apksigner 生成 APK。工具独立回读 ZIP 成员、BXML 声明、DEX、内置文件与 RSA v2 签名，再排他写出最终 APK。debug 与 release 仅控制探针应用的调试位。

本机输入需要 Python 3.11+、JDK 21、两个被当前工具固定 SHA-256 的本地 AAR（androidx.webkit:webkit:1.12.1、androidx.core:core:1.13.1），以及已有的 Android SDK。构建不解析 Gradle 依赖或下载 SDK。tools source.properties、DEX 和 APK 的报告可从命令 stdout 保存。

生成壳时提供工具目录和 AAR 的绝对路径。

~~~text
python native/tools/android-player/build.py prepare-shell
  --android-sdk <sdk> --jdk <jdk>
  --webkit-aar <webkit-1.12.1.aar> --core-aar <core-1.13.1.aar>
  --output <新的壳目录>
~~~

生成模板探针时由调用方传入设备认可的密钥库、别名和预期证书 DER SHA-256。通过调用方进程环境提供 GG_APK_STORE_PASSWORD、GG_APK_KEY_PASSWORD。签名器通过环境引用取口令，输出报告只保留公钥证书摘要。开发探针的签名验证要求 APK Signature Scheme v2、算法 ID 0x0103。签名前确定 ZIP 对齐，签后保持 APK 字节。

~~~text
python native/tools/android-player/build.py template-probe
  --android-sdk <sdk> --jdk <jdk>
  --shell <已校验的壳目录> --shell-receipt-sha256 <sha256:回执摘要>
  --package <applicationId> --version-code 1 --version-name 0.1
  --label <显示名> --build-type debug
  --keystore <本机受控密钥库> --key-alias <别名>
  --certificate-sha256 <预期证书摘要> --output <新的APK文件>
~~~

## 共用 C++ 组装器和独立回读

独立 CMake 工程位于 `native/artifact/android_player/`，生成 `gg_android_player_unsigned` 静态库。Android 构建使用 NDK r27d、arm64-v8a、android-26。签名层在调用方。库接收闭合 Manifest 字段、固定 classes.dex、编译后的图标资源和游戏清单闭包，重新核对每项字节摘要。它构建 Android 二进制 Manifest 与 resources.arsc，再以固定 ZIP 顺序和时间逐项写入四字节对齐的未签 APK。

`compiled_model.py` 从指定摘要的真实 SDK 探针抽取固定 DEX、编译后的 logo 与包内夹具。调用者可选新包名、版本、显示名和方向，抽取工具生成有摘要的 `assembly-input.json`。本机驱动 `gg-android-player-assemble <assembly-input.json> <sha256:模型摘要>` 将二进制未签 APK 送到 stdout。调用者使用新建私有文件接收二进制流。

`verify_unsigned.py` 使用独立 SDK 36 的 aapt2 和 zipalign 核对包名、版本、方向、标签、资源 ID、编译图标引用、对齐、DEX 和全部资产字节，并输出 JSON 回执。工具只在桌面核验环节运行。比较同一模型的两次完整输出可核对签名前确定性。

这些命令沿最小 API 26 和闭合玩家壳策略生成静态探针。正式 apk-webview-v1 仍取已冻结的 Runtime profile4 和 Bundle1.3。编辑器目标激活依赖固定快照的专用编译与触控预检、真实配对 runtime、移动发行验证器及各设备 SignerPort/授权发布。手机离线组装、WebView 实际打开、触控、存档和同证书安装升级需分别接收。

