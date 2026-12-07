# 2D / 3D 引擎回归 CTest 清单

这是 Windows x64 原生开发测试说明，不是公开发布验证流程。使用 Ninja 和 llvm-mingw。本文只列出 CMake 中实际 `add_test` 的测试；每个条目同时给出可执行目标和覆盖范围。

## 配置与运行

在仓库根目录配置：

```sh
cmake -S native -B out/engine-2d-regressions -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DGG_BUILD_DRIVER=ON \
  -DGG_ENABLE_PHYSICS_DEV=ON \
  -DCMAKE_PROJECT_GameGenCore_INCLUDE=<仓库>/native/tests/engine-2d-regressions.cmake
```

运行前把 llvm-mingw 的 `bin` 和构建目录加入 `PATH`。构建后执行：

```sh
cmake --build out/engine-2d-regressions --target <目标名>
ctest --test-dir out/engine-2d-regressions --output-on-failure
```

`engine-2d-regressions.cmake` 固定引入这些片段：`sprite-frame`、`sprite-world`、`sprite-host-protocol`、`touch-router`、`audio_pcm`、`audio_voices`、`audio-wav`、`audio-runtime`、`physics-query`；文件开头还无条件引入 `physics-world.cmake`。因此该合并入口必须开启 `GG_ENABLE_PHYSICS_DEV=ON`。关闭全部开发开关时不通过这个入口配置测试；根 CMake 本身没有无条件 `add_test`。

`GG_ENABLE_PHYSICS_DEV` 和 `GG_ENABLE_AUDIO_DEV` 都要求 `GG_NATIVE_PLATFORM` 为 `windows-x64`。`GG_BUILD_ENGINE3D` 也要求 Windows x64，并要求 `GG_JOLT_PHYSICS_ROOT` 指向已检出的 Jolt v5.4.0 源码根。

## 合并回归配置：物理开发档开启

配置参数：`-DGG_ENABLE_PHYSICS_DEV=ON -DCMAKE_PROJECT_GameGenCore_INCLUDE=<仓库>/native/tests/engine-2d-regressions.cmake`。可选加上 `-DGG_BUILD_DRIVER=ON` 以构建 `gg-core-driver`，物理夹具生成会用到它。

### sprite-frame：8 项

可执行目标：`gg-sprite-frame-tests`。源码：`native/tests/sprite_frame_tests.cpp`。

| 测试 | 覆盖范围 |
| --- | --- |
| `sprite-frame.QUAD80` | 80x80 四边形帧的渲染向量。 |
| `sprite-frame.FLIP` | 翻转变换后的帧渲染向量。 |
| `sprite-frame.SORT-CLIP` | 排序与裁剪后的帧输出。 |
| `sprite-frame.ZERO` | 零尺寸/零值输入的帧行为。 |
| `sprite-frame.CAMERA` | 相机变换影响下的帧结果。 |
| `sprite-frame.COMMITTED` | 已提交资源路径的帧行为。 |
| `sprite-frame.REPROJECT` | 重投影计算。 |
| `sprite-frame.BUDGET` | 帧资源预算路径。 |

### sprite-world：2 项

可执行目标：`gg-sprite-world-tests`。源码：`native/tests/sprite_world.cpp`。

| 测试 | 覆盖范围 |
| --- | --- |
| `sprite-world.world` | 通过 Bundle 1.2 资源和 Graph1 精灵世界路径。 |
| `sprite-world.reject` | 拒绝无效资源或状态路径。 |

### sprite-host：4 项

可执行目标：`gg-sprite-host-tests`。源码：`native/tests/sprite_host_protocol.cpp`，并复用 `sprite_world.cpp` 的 fixture。

| 测试 | 覆盖范围 |
| --- | --- |
| `sprite-host.HANDSHAKE` | SpriteHost 协议握手。 |
| `sprite-host.IDENTITY` | 运行时与协议身份字段。 |
| `sprite-host.RENDERER` | 渲染器描述、纹理加载和帧提交。 |
| `sprite-host.RELEASE` | 释放语义和释放后的拒绝行为。 |

### touch：9 项

可执行目标：`gg-touch-router-tests`。源码：`native/tests/touch_router.cpp` 与 `touch_world.cpp`。

| 测试 | 覆盖范围 |
| --- | --- |
| `touch.HIT-01` | 点击命中路由。 |
| `touch.DPAD-01` | 方向键输入。 |
| `touch.STICK-01` | 摇杆输入。 |
| `touch.CAPTURE-01` | 触控捕获。 |
| `touch.PRIMARY-01` | 主触点语义。 |
| `touch.GEN-01` | 生成/代次处理。 |
| `touch.MULTI-01` | 多点触控。 |
| `touch.CANCEL-01` | 触控取消。 |
| `touch.WORLD-01` | 世界坐标触控路径。 |

### audio 基础与 WAV：6 项

| 测试 | 可执行目标 | 源码 | 覆盖范围 |
| --- | --- | --- | --- |
| `audio-pcm.basic` | `gg-audio-pcm-tests` | `audio_pcm_tests.cpp` | 用可控 Artifact 端口检查 PCM 资源、摘要和分块边界。 |
| `audio-voices.basic` | `gg-audio-voices-tests` | `audio_voices_tests.cpp` | 检查音频 voice 状态机中必须由 Host IO 决策的状态。 |
| `audio-wav.golden` | `gg-audio-wav-tests` | `audio_wav_tests.cpp` | 对照 engine-wav-h1-memory.1 的 8 位立体声黄金 PCM 向量。 |
| `audio-wav.positive` | `gg-audio-wav-tests` | `audio_wav_tests.cpp` | 检查合法整段 WAV 的解码与加工键。 |
| `audio-wav.decode` | `gg-audio-wav-tests` | `audio_wav_tests.cpp` | 检查 WAV 解码路径。 |
| `audio-wav.readback` | `gg-audio-wav-tests` | `audio_wav_tests.cpp` | 检查 PCM 读回向量。 |

### physics：4 项

| 测试 | 可执行目标 | 源码 | 覆盖范围 |
| --- | --- | --- | --- |
| `physics.query` | `gg-physics-query-tests` | `physics_query_tests.cpp` | 检查真实静态 Box2D 形状、运动、过滤、层掩码和射线。 |
| `physics-world.landing` | `gg-physics-world-tests` | `physics_world_tests.cpp` | 检查 SceneWorld 到固定步长 Box2D 的落地行为。 |
| `physics-world.queries` | `gg-physics-world-tests` | `physics_world_tests.cpp` | 检查物理世界查询。 |
| `physics-world.transaction` | `gg-physics-world-tests` | `physics_world_tests.cpp` | 检查物理世界事务路径。 |

## 物理 dev 工具夹具

`gg-physics-dev` 只在 `GG_ENABLE_PHYSICS_DEV=ON` 时由 `native/tools/physics-dev` 注册。先用 `gg-core-driver` 生成固定快照，再运行 dev 工具：

```sh
python native/tools/physics-dev/seed_fixture.py <gg-core-driver> <新的输出目录>
gg-physics-dev <新输出目录>/fixed-snapshot.json <另一个新输出目录>
```

`gg-physics-dev` 会从固定快照重建物理运行，并输出 physics receipt、runtime replies 和 resource reads。它校验下落运动、地面约束、接触投递、暂停/恢复以及停止/销毁路径。

## 开启 GG_ENABLE_AUDIO_DEV

在合并回归参数上追加 `-DGG_ENABLE_AUDIO_DEV=ON`。该开关引入 `native/cmake/AudioRuntime.cmake`、`gg_audio_runtime`，并注册 `native/tools/audio-dev` 的 `gg-audio-dev`。构建相关目标：`gg-audio-dev`、`gg-audio-source-tests`、`gg-audio-capabilities-tests`。

| 测试 | 可执行目标 | 源码 | 覆盖范围 | 前置 |
| --- | --- | --- | --- | --- |
| `audio-dev.play` | `gg-audio-dev`，由 `audio-dev-play.cmake` 驱动 | `native/tools/audio-dev/main.cpp` | 用 golden WAV 和 metadata 走真实 cooker、Artifact、RuntimePort 和宿主回执的首个发声路径；CMake 脚本会先删除并重建输出目录。 | 构建 `gg-audio-dev`。 |
| `audio-dev.capabilities` | `gg-audio-capabilities-tests` | `audio_capabilities_tests.cpp` | 检查音频能力包、行为图编译、Graph1 和 `AUDIO_PLAY` 要求，只做本进程执行。 | 测试属性自身会把编译器 `bin` 加进 `PATH`；仍需构建目标。 |
| `audio-dev.source` | `gg-audio-source-tests` | `audio_source_tests.cpp` | 覆盖真实 Core 建工程并保留快照后，从只读快照编译。 | 构建 `gg-audio-source-tests`。 |

`audio-runtime.cmake` 还声明了 `gg-audio-source-tests`，源码 `audio_source_tests.cpp` 覆盖真实 Core 进程中的 WAV 源路由、上传登记、音频资产写入、重启后只读重开和固定输入对比；该目标由 `audio-dev.source` 登记，随音频开发档进入 CTest。

## 开启 GG_BUILD_ENGINE3D

在根配置追加：

```sh
-DGG_BUILD_ENGINE3D=ON -DGG_JOLT_PHYSICS_ROOT=<Jolt v5.4.0 源码根>
```

可执行目标：`gg-engine3d-tests`、`gg-engine3d-authoring-tests`、`gg-engine3d-asset-tests`。

| 测试 | 可执行目标 | 源码 | 覆盖范围 | 前置 |
| --- | --- | --- | --- | --- |
| `engine3d.scene` | `gg-engine3d-tests` | `engine3d_scene_tests.cpp` | 检查 3D 场景模型和场景错误路径。 | Jolt 源码根和 Windows x64 工具链。 |
| `engine3d.glb` | `gg-engine3d-tests` | `engine3d_glb_tests.cpp` | 检查 GLB 解析和错误路径。 | 同上。 |
| `engine3d.runtime` | `gg-engine3d-tests` | `engine3d_runtime_tests.cpp` | 检查 3D runtime 步进、输入和事件。 | 同上。 |
| `engine3d.authoring` | `gg-engine3d-authoring-tests` | `engine3d_authoring_tests.cpp` | 通过真实 Core 进程检查本地提案、冲突语义和原子恢复指针。 | 测试属性会加编译器 `bin` 到 `PATH`。 |
| `engine3d.asset` | `gg-engine3d-asset-tests` | `engine3d_asset_tests.cpp` | 检查 3D 资产创建、删除、GLB attach、资源绑定和版本冲突。 | 同上。 |

## 特别核对结果

实际 `add_test` 名称如下：

- `audio-dev.play`、`audio-dev.capabilities`、`audio-dev.source`：已登记。
- `engine3d.scene`、`engine3d.glb`、`engine3d.runtime`、`engine3d.authoring`、`engine3d.asset`：已登记。
- `physics.query`：已登记。
- `audio-wav.golden`、`audio-wav.positive`、`audio-wav.decode`、`audio-wav.readback`：已登记。
- `audio-pcm.basic`、`audio-voices.basic`：已登记。
- `sprite-host.HANDSHAKE`、`sprite-host.IDENTITY`、`sprite-host.RENDERER`、`sprite-host.RELEASE`：已登记。
- `touch.HIT-01`、`touch.DPAD-01`、`touch.STICK-01`、`touch.CAPTURE-01`、`touch.PRIMARY-01`、`touch.GEN-01`、`touch.MULTI-01`、`touch.CANCEL-01`、`touch.WORLD-01`：已登记。
