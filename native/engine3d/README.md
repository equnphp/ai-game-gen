# engine3d 开发构建

`gg_scene3d` 始终随 Core 构建，只包含 scene3d@1 作者模型与 GLB 预检，不依赖物理库。`GG_BUILD_ENGINE3D=ON` 才定义 `gg_engine3d`、Jolt 适配和 `gg-engine3d-tests`；当前适配器只接收 Windows x64。

Jolt 固定 v5.4.0，sourceCommit `036ea7b1d717b3e713ac9d8cbd47118fb9cd5d60`。官方源码包 SHA-256 为 `a0d6ce05bc1be14a9e596de10abbaf4b6fbbb1237125d14afc8974b542bb2dec`，放在 `GameGen-local-tools/jolt-physics-v5.4.0/source/JoltPhysics-5.4.0`，源码与产物不入 Git。

Jolt 是第三方依赖的 C++17 例外，仅允许 `CMakeFiles/Jolt.dir` 目标中的源码。`-include` 只在同一目标放行 `type_traits`，仓库自有 C++ 继续使用 C++20。编译身份仅在开关为 ON 时加入 `jolt` 内容寻址包和 `joltSourceInputHash`，并把 `gg_engine3d`、`gg-engine3d-tests` 的真实编译与归档动作纳入校验。`verify` 同时记录 `libJolt.a`、`libgg_engine3d.a`、`gg-engine3d-tests.exe` 的文件摘要。Jolt PCH 仅放行 `emit-pch`、`include`、`include-pch` 及目标目录内路径。`libJolt.a` 的 rsp 从同一 `build.ninja` 还原并校验 125 个对象，rsp 路径与对象清单进入身份，不接受任意间接输入。OFF 构建不登记 Jolt 包或动作。

CTest：`engine3d.scene`、`engine3d.glb`、`engine3d.runtime`。`development.cmake` 只供尚未接入主工程的环境在 `gg_values` 定义后调用；主工程已经 include `targets.cmake`，不要重复接入。
