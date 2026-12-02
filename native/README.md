# GameGen 共享核心

本目录为共享 C++20 引擎、工程存储和 Artifact 原生库。桌面构建目标包括 Windows x64、Windows ARM64、Linux x86-64 和 Linux ARM64。Android arm64 另提供 JNI 薄桥。

- C ABI：[sdk/include/gg_core_v1.h](sdk/include/gg_core_v1.h)
- 消息定义：[core/schema/messages.schema.json](core/schema/messages.schema.json)
- SQLite 结构：[core/storage/sqlite/schema_v1.sql](core/storage/sqlite/schema_v1.sql)
- 固定依赖与许可：[third_party/](third_party/)
- Android 薄桥：[bindings/android/](bindings/android/)

Windows 和 Android 使用 CMake 3.31.12、Ninja，Windows 使用 LLVM-MinGW UCRT 20261104 / Clang 23.1.5，Android 使用 NDK r27d 27.3.13750724、API26、arm64-v8a。Windows x64 和 Windows 主机上的 Android 构建使用 Python 3.10 或更新版本登记编译器身份，必要时通过 `-DPython3_EXECUTABLE=<受控解释器绝对路径>` 选择工具。Linux 开发构建使用 CMake 3.28 及以上、Ninja、Python 3.11 或更新版本和 GNU C/C++ 工具链，依赖 glibc。

构建带地图作者注册表 C 的 Core 时，在首次 CMake 配置命令中追加 `-DGG_MAP_RULES_FILE=<受控构建提供的 RULES.md 绝对路径>`。CMake 会将原文摘要与仓库内的地图注册预像核对。省略此参数时保留 A/B 读写能力，可继续使用编辑器本机草稿。

在仓库根目录、固定工具链已配置后，Windows 构建命令为：

~~~powershell
cmake -S native -B native/out/windows -G Ninja -DCMAKE_BUILD_TYPE=Debug -DGG_BUILD_DRIVER=ON -DCMAKE_C_COMPILER=x86_64-w64-mingw32-clang -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-clang++
cmake --build native/out/windows
~~~

在 Windows x64 主机交叉构建 ARM64 时，先从同一份源码构建宿主工具，再指定目标目录。将 LLVM-MinGW、Ninja、Python 3.10 或更新版本加入 PATH。

~~~powershell
cmake -S native -B native/out/catalog-host -G Ninja -DGG_HOST_TOOLS_ONLY=ON -DCMAKE_BUILD_TYPE=Release -DCMAKE_C_COMPILER=x86_64-w64-mingw32-clang -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-clang++
cmake --build native/out/catalog-host --target gg-catalog-identity
$catalogTool = (Resolve-Path native/out/catalog-host/gg-catalog-identity.exe).Path
cmake -S native -B native/out/windows-arm64 -G Ninja -DCMAKE_BUILD_TYPE=Debug -DGG_BUILD_DRIVER=ON '-DCMAKE_TOOLCHAIN_FILE=cmake/toolchains/windows-arm64.cmake' "-DGG_CATALOG_IDENTITY_TOOL=$catalogTool"
cmake --build native/out/windows-arm64
~~~

Linux 在目标机器上原生构建时使用本机 GCC。在 x86-64 上交叉构建 ARM64 时安装目标编译器 `aarch64-linux-gnu-g++`，并额外传入 `-DCMAKE_TOOLCHAIN_FILE=cmake/toolchains/linux-arm64.cmake`，为该目标换用独立输出目录。

~~~sh
cmake -S native -B native/out/linux -G Ninja -DCMAKE_BUILD_TYPE=Release -DGG_BUILD_DRIVER=ON
cmake --build native/out/linux
~~~

桌面构建生成 Core、Artifact、SQLite 三个同架构库，以及记录最终文件摘要的 `native-runtime-bundle.json`。启用 `GG_BUILD_DRIVER` 会额外生成 `gg-core-driver`。三个新增平台使用独立的开发编译器身份。组装编辑器时见[开发便携包说明](../editor-native/packaging/README.md)。

## 游戏 WASM 运行时

在已激活 Windows Emscripten SDK 6.0.13 的终端，从仓库根目录配置并构建独立的游戏运行时。

~~~powershell
cmake -S native/game -B native/out/wasm32 -G Ninja "-DCMAKE_TOOLCHAIN_FILE=$env:EMSDK/upstream/emscripten/cmake/Modules/Platform/Emscripten.cmake" -DGG_RUNTIME_VARIANT=development
cmake --build native/out/wasm32 --target gg_game
~~~

CMake 通过 `Python3_EXECUTABLE` 调用构建身份和离线包装工具。可传入 `-DPython3_EXECUTABLE=<Python 3 解释器绝对路径>` 固定宿主解释器。Emscripten SDK 的内部 Node、Python 及工具报告仍按 [Windows 工具链锁](game/toolchain-lock.windows.json) 记录。构建目录提供 `game-runtime.js`、`game-runtime.wasm`、`game-runtime.pair.json` 和 `generated/runtime-inventory.json`，交接时取同一构建的四个文件。

宿主须在后台管理会话和任务；原生输出只能由 gg_buffer_release 释放。关闭前完成任务清理、项目关闭及会话销毁，跨 DLL 不传 STL 对象或直接释放另一分配器的内存。
