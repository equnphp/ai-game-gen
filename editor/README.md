# 编辑器支持代码

桌面应用从 [Rust + egui 编辑器](../README.md)构建和启动。

| 目录 | 用途 |
|---|---|
| [plugin-verifier/](plugin-verifier/) | 独立 Rust 插件核验器及 C 接口 |
| [hosts/tauri/src/](hosts/tauri/src/) | 迁移前的 Rust 宿主服务，包括工程、保存、编译器组件和插件注册 |
| [host-contract/](host-contract/) | 宿主与界面协议的 JSON Schema |
| [web/src/locales/](web/src/locales/) | 七种语言的目录及翻译数据，迁移前的 Rust 语言服务仍读取目录清单 |
| [web/public/assets/](web/public/assets/) | 可复用的中文命名图标集和素材来源说明 |

桌面开发便携包由 [Python 组装工具](../editor-native/packaging/README.md)生成。Windows x64 编译器组件和 WASM 运行时的组装入口为 `python native/tools/compiler-identity/package.py <原生构建目录> <WASM 构建目录> <私有组件安装目录>`。入口核对两端的构建收据并写入组件选择记录。
