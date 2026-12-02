# Godot 静态场景写出工具

工具将固定 Core 快照中的 `project.export@2` 和 `scene@2` 写为 Godot 4.5.1 的 `project.godot`、静态 `Node2D` 场景和 `gamegen-export/scene-map.json`。支持单平面、无组件的场景和 `contain`／`expand` 视口。

## 构建

在仓库根目录使用已配置的 LLVM-MinGW 和 Ninja。其他受支持的工具链参数见 [native 构建说明](../../README.md)。

```powershell
cmake -S native -B native/out/godot-scene -G Ninja -DCMAKE_BUILD_TYPE=Release `
  -DCMAKE_C_COMPILER=x86_64-w64-mingw32-clang `
  -DCMAKE_CXX_COMPILER=x86_64-w64-mingw32-clang++ `
  -DGG_BUILD_GODOT_SCENE_DRIVER=ON
cmake --build native/out/godot-scene --target gg-godot-scene-writer
```

读取历史 D 快照时，配置阶段同时提供 `GG_MAP_RULES_FILE` 和 `GG_LEGACY_EXPORT_DIR`。原始规则与注册资料由主工程核验。

## 使用

直读模式接受已授权项目目录、Core 为 `project_writer` 用途发出的有效快照保留回执 `data`，以及该快照中的导出配置文档 ID。调用方负责在读取完成后释放消费者。输出目录的父目录须存在，输出目录须为新目录。

以下 Windows 命令把同一构建中的 SQLite DLL 放进这次运行的搜索路径。先填写绝对项目路径和导出配置 ID。

```powershell
$godotBuild = (Resolve-Path ./native/out/godot-scene).Path
$godotCli = Join-Path $godotBuild artifact/godot_scene/gg-godot-scene-writer.exe
cmake -E env --modify "PATH=path_list_prepend:$godotBuild" $godotCli `
  --snapshot $projectRoot ./retained-snapshot.json $exportConfigId `
  ./native/out/godot-scene/preview-project
```

也可直接传入同一快照的两个 `document.read` 响应中的 `data` 对象，或使用随模块提供的固定输入。

```powershell
cmake -E env --modify "PATH=path_list_prepend:$godotBuild" $godotCli `
  ./native/artifact/godot_scene/fixtures/export-data.json `
  ./native/artifact/godot_scene/fixtures/scene-data.json `
  ./native/out/godot-scene/preview-project
```

程序在标准输出给出文件清单和 SHA-256。写出失败时返回非零退出码。

