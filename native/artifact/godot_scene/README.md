# Godot 静态场景写出工具

工具将同一 Core D 快照中的 `project.export@2` 和 `scene@2` 写为 Godot 4.5.1 的 `project.godot`、静态 `Node2D` 场景和 `gamegen-export/scene-map.json`。支持单平面、无组件的场景和 `contain`／`expand` 视口。

## 构建

在仓库根目录使用已配置的 LLVM-MinGW 和 Ninja。其他受支持的工具链参数见 [native 构建说明](../../README.md)。

```powershell
cmake -S native -B native/out/godot-scene -G Ninja -DCMAKE_BUILD_TYPE=Release `
  -DCMAKE_C_COMPILER=x86_64-w64-mingw32-clang `
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-clang++ `
  -DGG_BUILD_GODOT_SCENE_DRIVER=ON
cmake --build native/out/godot-scene --target gg-godot-scene-writer
```

## 使用

传入同一快照的两个 `document.read` 响应中的 `data` 对象。输出目录的父目录须存在，输出目录须为新目录。也可用随模块提供的固定输入运行以下命令。

```powershell
& ./native/out/godot-scene/artifact/godot_scene/gg-godot-scene-writer.exe `
  ./native/artifact/godot_scene/fixtures/export-data.json `
  ./native/artifact/godot_scene/fixtures/scene-data.json `
  ./native/out/godot-scene/preview-project
```

程序在标准输出给出文件清单和 SHA-256。写出失败时返回非零退出码。

