# 2D 引擎合并回归

这是开发专用回归 profile，不是公开发布验证。使用 Windows x64 + Ninja + llvm-mingw。

## 配置与目标

在仓库根的 `native/` 目录配置：

```sh
cmake -S . -B out/engine-2d-regressions -G Ninja \
  -DCMAKE_BUILD_TYPE=Release \
  -DGG_BUILD_DRIVER=ON \
  -DGG_ENABLE_PHYSICS_DEV=ON \
  -DCMAKE_PROJECT_GameGenCore_INCLUDE=<仓库>/native/tests/engine-2d-regressions.cmake
```

构建 `gg-sprite-frame-tests`、`gg-sprite-world-tests`、`gg-sprite-host-tests`、`gg-touch-router-tests`、`gg-audio-pcm-tests`、`gg-audio-voices-tests`、`gg-audio-wav-tests`、`gg-physics-query-tests`、`gg-physics-world-tests`、`gg-core-driver`、`gg-physics-dev`。运行前把 llvm-mingw `bin` 和构建目录加入 `PATH`。

## CTest 覆盖

- sprite-frame 8：QUAD80、FLIP、SORT-CLIP、ZERO、CAMERA、COMMITTED、REPROJECT、BUDGET。
- sprite-world 2：world、reject。
- sprite-host 4：HANDSHAKE、IDENTITY、RENDERER、RELEASE。
- touch 9：HIT-01、DPAD-01、STICK-01、CAPTURE-01、PRIMARY-01、GEN-01、MULTI-01、CANCEL-01、WORLD-01。
- audio-pcm 1、audio-voices 1。
- physics.query 1；physics-world 3：landing、queries、transaction。
`audio-wav` 目标由回归入口注册，但上述用户指定合计为 29 项；实际以构建目录 `ctest -N` 为准。

## physics-dev

先用 `gg-core-driver` 创建 fixture：

```sh
python native/tools/physics-dev/seed_fixture.py <gg-core-driver> <新输出目录>
gg-physics-dev <新输出目录>/fixed-snapshot.json <另一个新输出目录>
```

它用固定快照重建物理运行，校验下落运动、地面约束、接触投递、暂停/恢复和停止/销毁，输出 receipt、runtime replies 和 resource reads。

## 音频开发驱动

开启 `-DGG_ENABLE_AUDIO_DEV=ON`（仅 Windows x64）后额外构建 `gg-audio-dev`，并登记 `audio-dev.play`：
从独立字节槽读入整段 WAV，经真实 cooker、Artifact、RuntimePort 与宿主回执，
覆盖未解锁丢弃、单次播放自然结束、循环暂停恢复停止三个场景。回执写在构建树内的 `audio-dev-receipt`。
SnapshotReadPort 的正式来源接线、真实 WebAudio 或平台播放器不在这项测试内。
