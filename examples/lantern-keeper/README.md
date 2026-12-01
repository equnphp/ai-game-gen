# 守灯人

把码头上的金色灯箱推到所有青色灯座上，点亮港口。三关依次是「渡口初灯」「双塔码头」和「长夜归港」。方向键或 WASD 每次移动一格，也可以点击相邻地格或窗口底部的方向按钮。用 Z 撤回一步，用 R 重新开始当前关。所有灯就位后点击「前往下一关」。

## 打开工程与试玩

Windows 开发包解压后，双击 `守灯人.exe`。首次启动时，游戏会在 GameGen 的本机工程目录创建 `LanternKeeper.ggproject`。再打开同目录的 `GameGen.exe`，在本机工程列表选择它，即可浏览三关的场景和实体。示例游戏每次从工程读取当前已保存的场景；推箱子过程只保存在本轮内存中。

## 从源码构建

在 `editor-native/` 目录执行：

```sh
cargo build --release --locked --example lantern-keeper
```

将 `target/release/examples/lantern-keeper`（Windows 为 `lantern-keeper.exe`）复制到已经组装好的同架构 GameGen 开发便携包中，和编辑器并排放置。显式指定 Cargo 目标时，产物位于 `target/<目标>/release/examples/`。运行示例即可试玩；仅生成或读取工程时，使用 `lantern-keeper --prepare-project`，它会输出项目位置和关卡数量。

## 修改关卡

[levels.json](levels.json) 是首次创建工程的关卡源文件。每关采用等宽字符网格，`#` 是墙，空格是地面，`@` 是守灯人，`$` 是灯箱，`.` 是灯座，`*` 是就位的灯箱，`+` 是站在灯座上的守灯人。每关需要一名守灯人和等量的灯箱、灯座。

已有工程以 SQLite 场景为准。关卡对象是 Scene v2 根实体，位置取自实体变换的整数 x/y，角色类型存放在实体扩展 `gamegen.examples.lanternKeeper.v1` 中。初始场景内的「关卡配置」实体保存关卡顺序及场景 ID。编辑器中保存的场景名称也会显示在游戏中。初始网格变动随重新编译进入新建示例工程；已有工程保留用户修改。

移动、推箱与撤回规则在 [board.rs](board.rs)，图形绘制在 [art.rs](art.rs)，Core 工程读写在 [storage.rs](storage.rs)。本示例使用独立的 Rust 原生试玩入口。
