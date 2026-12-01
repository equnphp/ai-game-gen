# GameGen

桌面编辑器从 `editor-native/` 启动。窗口使用 Rust、egui 和 eframe，通过 C ABI 访问 C++20 引擎与本机 SQLite 工程。当前原生窗口提供工程创建、只读或读写打开、文档浏览、文档改名、保存及撤销重做。

[《守灯人》游戏示例](examples/lantern-keeper/README.md)包含三个可在编辑器中打开的码头场景，以及从工程读取关卡的原生推箱子游戏。

## 构建与启动

1. 按 [C++ 引擎构建说明](native/README.md) 为目标架构构建 Core、Artifact 和 SQLite。保留同一构建生成的 `native-runtime-bundle.json`。
2. 在 `editor-native/` 中使用锁定的 Rust 工具链运行 `cargo build --release --locked`。交叉编译时追加 `--target <Rust目标>` 并安装对应链接器及系统开发库。
3. 按[便携包组装说明](editor-native/packaging/README.md)将编辑器与同架构三库放进同一输出目录。Windows 双击 `GameGen.exe`，Linux 执行 `./GameGen`。追加 `--core-info` 可在终端读取实际加载的 Core 构建标识和能力。

| 桌面目标 | Rust 目标 | 组件目录 |
|---|---|---|
| Windows x64 | `x86_64-pc-windows-msvc` | `windows-x86_64` |
| Windows ARM64 | `aarch64-pc-windows-msvc` | `windows-arm64` |
| Linux x86-64 | `x86_64-unknown-linux-gnu` | `linux-x86_64` |
| Linux ARM64 | `aarch64-unknown-linux-gnu` | `linux-arm64` |

原生窗口使用 Windows DX12 或 Linux Vulkan。Linux 支持 Wayland 和 X11 窗口后端。工程保存在当前用户数据目录的 `com.aimeta.gamegen.editor/projects` 下。

[editor/](editor/README.md) 保存可复用的 Rust 宿主服务、插件核验器和语言资源。Android 薄桥、游戏运行时及各平台游戏导出有独立的构建入口和交付进度。
