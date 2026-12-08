# GameGen Android 创作端开发 APK

宿主使用 `com.aimeta.gamegen.GameGenActivity`，由 AndroidX GameActivity 4.4.0 加载 `libgamegen_editor_native.so`。Rust 入口和 JNI glue 使用 Cargo 锁定的 `android-activity 0.6.1`。APK 最低 API 26，仅打包 `arm64-v8a`，Core 通过同一应用链接器命名空间读取三库。原始 `native-runtime-bundle.json` 放在 Assets 根部，包含协议与库摘要。

资源选择通过 GameActivity 转交给 Android 系统文件选择器。宿主按请求 ID 提供发起、查询和释放接口，Activity 销毁时清理请求。

## 工具与依赖

- Windows x64、PowerShell 7、Python 3.10 或更新版、JDK 17 或 21、Gradle 8.14.3、AGP 8.13.1。
- Android SDK Platform 36、Build Tools 36.0.0 和 NDK r27d（27.3.13750724）。
- 从源码构建另需 CMake 3.31.12、Ninja、Rustup 管理的 Rust/Cargo 1.100.0 和 `aarch64-linux-android` 标准库。按 [native 构建说明](../../native/README.md) 用同一 checkout 的宿主构建生成 `gg-catalog-identity.exe`。
- 从 Gradle 官方发行渠道获取 8.14.3，从 Android SDK Manager 安装 SDK 或复用同版本缓存。Java 依赖由 Gradle 从 Google Maven 与 Maven Central 解析，启用 Prefab 会引入另一份 native glue，故本工程保持禁用。设置 `JAVA_HOME`，并准备 SDK 路径。

联网准备新机器时，可先预取依赖。首次完整组包也可带 `-ResolveOnline`，用于填充未缓存的 Android 工具与工件。之后移除此开关即可按同一缓存离线组包。

```powershell
$env:ANDROID_HOME = '<Android SDK>'
$gradle = '<Gradle 8.14.3>/bin/gradle.bat'
& $gradle -p ./editor-native/android --project-cache-dir ./editor-native/out/android-dependencies-cache prepareAndroidDependencies
```

## 从新 checkout 构建

准备锁定工具链和标准库，使用 Rustup 的 `cargo.exe` 路径调用入口。执行时请将参数替换为本机工具位置。

```powershell
rustup toolchain install 1.100.0 --profile minimal
rustup target add --toolchain 1.100.0 aarch64-linux-android

./editor-native/android/build-from-source.ps1 `
  -AndroidSdk $env:ANDROID_HOME -NdkDir '<NDK r27d>' `
  -CMake '<CMake>/bin/cmake.exe' -Ninja '<Ninja>/ninja.exe' `
  -CatalogTool '<同源宿主构建>/gg-catalog-identity.exe' `
  -Cargo '<Rustup Cargo>/cargo.exe' -Python '<Python>/python.exe' `
  -Gradle $gradle -OutputDir ./editor-native/out/android-from-source `
  -ResolveOnline
```

Native 侧用 CMake Release 生成 Core、Artifact、SQLite 及原生清单。Rust 侧使用 `cargo build --lib --release --locked`。两端固定为 ARM64、API 26，并按 16 KB 页对齐。入口在新输出目录生成独立的 CMake 和 Cargo 输出，最后调用开发组包脚本，回读五个动态库的 ELF LOAD 对齐、APK ZIP 对齐、签名和原生组件摘要。依赖已缓存时移除 `-ResolveOnline`，Cargo 与 Gradle 均在离线模式执行。入口使用本地 SDK 的开发签名。

## 已有原生构建产物时组包

```powershell
./editor-native/android/assemble-debug.ps1 `
  -NativeDir ./native/out/android-editor-public-e `
  -RustLibrary '<Rust target>/aarch64-linux-android/release/libgamegen_editor_native.so' `
  -NdkDir '<NDK r27d>' -AndroidSdk $env:ANDROID_HOME -Gradle $gradle `
  -OutputDir ./editor-native/out/android-editor-debug
```

输出目录应为新路径。脚本先验证三库、NDK C++ 运行库、Rust 共享库和绑定清单，再通过 Gradle 进行 SDK 开发签名。ARM64 的 `libc++_shared.so` 在暂存和读回时都必须匹配 Rust 宿主锁定的 NDK r27d SHA-256。组包后读取 APK 的签名、启动 Activity、ABI、提取设置，以及 APK 内全部原生库和清单的 SHA-256。结果在输出目录的 `apk-receipt.json` 和各日志中。该流程不安装 APK 或启动设备。
