# GameGen

桌面编辑器从 `editor-native/` 启动。窗口使用 Rust、egui 和 eframe，通过 C ABI 访问 C++20 引擎与本机 SQLite 工程。当前原生窗口提供工程创建、只读或读写打开、文档浏览、文档改名、保存及撤销重做。

[《守灯人》游戏示例](examples/lantern-keeper/README.md)包含三个可在编辑器中打开的码头场景，以及从工程读取关卡的原生推箱子游戏。

## 文本地图草稿

打开本机工程，在工具栏选择 **Text map review / 文本地图审阅**。粘贴等宽字符布局，或在空布局中载入示例。默认图例使用 `#` 表示墙、`.` 或空格表示地面、`S` 表示出生点、`E` 表示出口、`C` 表示宝箱、`K` 表示钥匙、`D` 表示条件门。每个符号可以在图例中修改。预览支持俯视和斜 45°，点击地格可查看它的行、列和类型。

草图支持单层、最多 128 × 128 格。通路分析按上下左右四个方向计算，门和宝箱视为可能的通行条件。输入有误时仍可保存原文和图例。草稿位于本机应用数据的 `map-drafts/`，按工程、分支和草稿 ID 隔离。保存后可以离开，再从列表恢复。可写工程加载已启用地图注册表 C 的 Core 后，可以从保存过的草稿确认采用独立逻辑地图。编辑器用同一笔事务写入地形、基础通行性、区块和导航文档，收到持久化回执后显示工程修订。出生点、出口、开门和奖励等关卡行为仍保存在草稿中。

重新打开工程并载入已存草稿时，编辑器会核对首次采用的回执与工程中的地图、区块和导航文档。修改无关场景后仍可查看原采用修订。若地图内容已改动，或原采用已撤销，审阅页会显示对应状态。重做原采用后可再次核对当前内容。

在空草稿粘贴单行 `ESKDE#E` 可以查看三个出口。第 1 列从出生点可直接到达，第 5 列需经过条件门，第 7 列被墙隔开。预览默认定位第 7 列。点击画布上的其他出口或在高级诊断中选择它，可以查看该出口自己的路线。条件路线只表示当前草图的通行假设，是否能拿到钥匙并开门仍需实际试玩。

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
