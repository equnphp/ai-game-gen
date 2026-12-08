# engine3d 开发构建

`gg_scene3d` 始终随 Core 构建，只包含 scene3d@1 作者模型与 GLB 预检，不依赖物理库。`GG_BUILD_ENGINE3D=ON` 才定义 `gg_engine3d`、Jolt 适配和 `gg-engine3d-tests`；当前适配器只接收 Windows x64。

Jolt 固定 v5.4.0，sourceCommit `036ea7b1d717b3e713ac9d8cbd47118fb9cd5d60`。官方源码包 SHA-256 为 `a0d6ce05bc1be14a9e596de10abbaf4b6fbbb1237125d14afc8974b542bb2dec`，放在 `GameGen-local-tools/jolt-physics-v5.4.0/source/JoltPhysics-5.4.0`，源码与产物不入 Git。

Jolt 是第三方依赖的 C++17 例外，仅允许 `CMakeFiles/Jolt.dir` 目标中的源码。`-include` 只在同一目标放行 `type_traits`，仓库自有 C++ 继续使用 C++20。编译身份仅在开关为 ON 时加入 `jolt` 内容寻址包和 `joltSourceInputHash`，并把 `gg_engine3d`、`gg-engine3d-tests`、`gg-engine3d-authoring-tests`、`gg-engine3d-asset-tests` 的真实编译与归档动作纳入校验。`verify` 同时记录 `libJolt.a`、`libgg_engine3d.a`、`gg-engine3d-tests.exe`、`gg-engine3d-authoring-tests.exe`、`gg-engine3d-asset-tests.exe` 的文件摘要。Jolt PCH 仅放行 `emit-pch`、`include`、`include-pch` 及目标目录内路径。`libJolt.a` 的 rsp 从同一 `build.ninja` 还原并校验 125 个对象，rsp 路径与对象清单进入身份，不接受任意间接输入。OFF 构建不登记 Jolt 包或动作。

CTest：`engine3d.scene`、`engine3d.glb`、`engine3d.runtime`、`engine3d.authoring`、`engine3d.asset`。`development.cmake` 只供尚未接入主工程的环境在 `gg_values` 定义后调用；主工程已经 include `targets.cmake`，不要重复接入。

## scene3d@1 资源语义：2026-12-07 放宽

`scene3d.resource.attach`（登记资源）与 `scene3d.object.add`（放置模型对象）是两个独立的作者事务。D1 提交（`f254abfe`）的规范化同时要求“每个已登记资源都被引用”和“每个资源只被一个模型对象引用”，先登记后放置在第一步就会被拒绝，同一 GLB 也无法放置多个实例。本次在 `scene3d.cpp` 的 `check_semantics` 中放宽这两条，其余规则不变。

| 情形 | 变更前 | 现在 |
|---|---|---|
| 资源已登记，但还没有任何 `kind=model` 对象引用它 | 拒绝，`SCENE3D_RESOURCE_UNUSED`，路径 `#/resources/<resourceId>` | 允许 |
| 两个及以上 `kind=model` 对象引用同一资源 | 拒绝，`SCENE3D_RESOURCE_REUSE`，路径 `#/objects/<objectId>/model/resourceId` | 允许；运行闭包按资源 ID 只收录一次 |
| `kind=model` 对象引用未登记的资源 | 拒绝，`SCENE3D_RESOURCE_REFERENCE`，路径 `#/objects/<objectId>/model/resourceId` | 不变 |
| 同一资源 ID 登记两次 | 拒绝，`SCENE3D_DUPLICATE_RESOURCE` | 不变 |

类型化操作 `scene3d.object.add` 在整体规范化之前先给出专用错误码 `SCENE3D_RESOURCE_MISSING`；直接走 `document.propose` 改 `/objects` 时仍是上表的 `SCENE3D_RESOURCE_REFERENCE`。资源在编译闭包里仍逐个核对原始摘要和字节数。

**Schema 字节不变、语义放宽。** 这次没有改动 `scene3d.schema.json`、`core/schema/scene3d/documents.schema.json`、`registration.json` 和 `scene3d-registry.preimage.json`。`scene3dSchemaHash` 不受影响：D1 构建与当前构建的 `project.create` 都返回 `sha256:58de0433ffa219d4bce87ffa65092bd79cb43713b21a50050c9b1579eea8f915`。`registration.json` 只登记可变路径等结构信息，没有资源引用规则的描述字段；它的摘要绑定在预像的 `registrationSha256` 里，所以没有为了写说明去改它。

**历史快照。** 放宽只减少拒绝分支，规范化结果不读取资源引用集合，因此放宽前已经合法的文档规范化后逐字节不变，旧快照读回、`validate` 的规范相等比较结果都不变。用 D1 构建保存的 3D 工程由当前构建打开，`document.read` 的 `contentHash`、`versionId`、`revision` 与 `history.read` 逐字段一致，反向（当前构建保存、D1 构建读回）也一致，证据在 `native/out/engine3d-d1/compat-evidence/compat-summary.json`。含“未引用资源”或“共享资源”的工程属于新写法，旧二进制会按旧规则拒绝，这是预期的前向差异。

覆盖用例：`engine3d.scene` 的 `staged_resource`、`shared_resource`；`engine3d.asset` 的“已登记未引用资源通过 validate → commit”“两个模型对象共享一个资源”“未登记资源返回 `SCENE3D_RESOURCE_REFERENCE` 并带路径”。旧用例没有断言 UNUSED/REUSE 被拒绝，不需要改写。

## Core 资产登记：audio/wav 默认 audio 分支（2026-12-07）

`asset.attach` 过去把所有非模型上传登记成 `assetType=binary`，整段 WAV 的正式来源路由拿不到合格音频资产。现在未声明 `assetType` 时：`mediaType=audio/wav` 登记 `audio` 分支，其余仍是 `binary`；显式声明的 `assetType` 优先，声明与媒体类型不符（audio 但不是 `audio/wav`）按 `TYPE_MISMATCH` 拒绝。

- audio 登记只收原始字节，不做解码或转码；`upload_finish` 仍按声明的 `expectedHash` 核对，不符在 finish 即 `HASH_MISMATCH`，attach 不会发生。
- `importSettings` 原样取 `import_profiles.json` 中 `settingsKind=audio.import` 的 `defaults`（channels=preserve、sampleRateHz=null、normalize{mode=none,peakDb=-1,lufs=-16}、codec=preserve、quality=0.8、dither=false），读取入口是 `core/assets/metadata.hpp` 的 `audio_import_settings()`。
- `provenance` 取本次上传来源：`sourceKind=local_file`、`sourceName=source.displayName`、`sourceHash=实际内容摘要`、`licenseId=license.identifier`、`attribution=""`、`commercialUse=unknown`、`localOnly=true`；`name=source.displayName`、`logicalPath=/Imported/<assetId>`、`tags=[]`、`favorite=false`。
- model 与 binary 分支行为不变；binary attach 回执字段与改动前逐字节一致（`native/out/engine3d-d1/attach-receipt-compare/` 保存了同一输入在改动前后的原始回执对比）。
- 回归：`engine3d.asset` 覆盖 audio/wav 登记、Schema 拒绝未知字段、expectedHash 不符、重开工程读回。

## scene3d 三条作者注册与历史读写（2026-12-07，裁定第 2、3 条）

现行注册切换到架构师候选 `scene3d-registration.2.json` + `scene3d-registry.preimage.2.json`（`semanticRulesVersion=core-model.scene3d.2`，注册摘要 `sha256:6eccf91d…`，预像原始字节摘要 = 新 `schemaCatalogHash` = `sha256:d8bdbfb3…`；字节原样落盘，未改写）。两条历史行以原始字节内嵌在 `core/document/scene3d_registry_rows.hpp`，运行时逐行独立校对（预像字节摘要 = 行声明哈希、注册投影与 `registrationSha256` 互绑、schema/作者 Schema 摘要与冻结值一致）：

| 行 | 哈希 | 读取语义 | 允许用途 |
|---|---|---|---|
| D1（严格） | `sha256:9bc8a392…` | strict_d1 | history_read、workspace_open；不产生新修订 |
| fieldUnits 候选 | `sha256:a9b772c1…` | field_units_transition（仅两项放宽：未引用登记、共享实例；仍拒绝缺引用与重复登记） | history_read、workspace_open；不产生新修订 |
| v2 现行 | `sha256:d8bdbfb3…` | allow_unused_and_multiple_instantiation | history_read、workspace_open、new_revision |

- `registry_from_hash` 三条都解析为 scene3d；`registry_hash(scene3d)` 恒为现行哈希，所以新修订（首次编辑、撤销、重做、恢复）的 manifest 全部带新注册，历史行的快照与事务摘要原样保留。
- 历史快照重建：`manifest()` 增加 `schema_catalog_hash` 覆盖参数，`repository.cpp` 用快照行里保存的原始摘要重建比对，旧行不会被现行哈希覆盖。
- 两条历史行的文档读回语义：当前编译语义是行内放宽规则的超集（D1 严格规则接受的文档在放宽规则下逐字节同判），校验只读不改写正文。
- 回归证据：`native/out/engine3d-d1/compat-evidence/` 下 `run-p4-regression.ps1`、`p4-regression-report.json`——9bc 样本（旧 D1 构建保存）与 a9 样本均以真实读写入口打开（无 UNSUPPORTED_SCHEMA）、旧快照可读、首次普通编辑持久化、撤销/重做生成带新注册的新修订；旧 D1 构建读新工程按现有规则只读（HOST_READ_ONLY+UNSUPPORTED_SCHEMA）。

## 试玩运行入口（2026-12-08，裁定「固定步和诊断」/「回放」）

'`playtest3d.hpp/.cpp` 提供 `run_playtest(CompiledScene, inputs, options)`：固定快照编译产物 + 按 tick 输入脚本的确定性回放，返回 `PlaytestReceipt`（snapshotHash、ticks、completed、failed、failCode、已提交领域事件、saveState，可选每 tick 角色采样）。同输入两次运行的规范 JSON `dump()` 逐字节一致；Jolt 配置已开 `CROSS_PLATFORM_DETERMINISTIC`。

`playtest_service.hpp/.cpp`（第二步）在引擎层之上增加服务层：请求校验（字段必须齐全、序号连续、轴幅值合法、请求 ≤512 KiB）、结果组装（`gg-scene3d-playtest-result/1` 格式、`resultHash`/`inputTraceHash` 为规范 JSON SHA-256、事件 `eventSeq` 从 1 连续递增、空 ID/0 阶次投影为 null、`checkpointOrder` 从 1 起、采样点 tick 0/每 60 步/最后成功步去重升序）、累计事件预算 4096（超限丢整步证据、`PLAYTEST_EVENT_LIMIT` failed 边界、committedTicks 为上一步）、`profileHash` 绑定 Jolt 版本与预算参数、`PROFILE_UNAVAILABLE` 能力缺失、状态 `completed|input_exhausted|failed` 三种。

无窗口开发驱动 `native/tools/playtest3d-driver/` 产出 `gg-playtest3d`：经 Core C ABI 以 preview 租约 capture/retain、只读 SnapshotReadPort 核快照身份与 consumer、校验 sceneDocumentId 属于该快照且 kind=scene3d schemaVersion=1、按资产行核对版本/摘要/长度/媒体类型、关闭 SQLite 视图、compile_scene、run_playtest、写出回执 JSON。子命令 setup-route / setup-event-limit / example-inputs / event-limit-inputs / capture / touch-name / run。'

- 输入脚本在进入运行代之前整体校验（数量上限、tick/sequence 必须从 1 起严格递增、轴幅值有限且模长 ≤1）：调用方错误不污染运行状态，跳过的 tick 不模拟（暂停不补步）。
- 运行代失败（物理异常等）返回 `failed` 回执并带 `SCENE3D_*` 错误码：保留已提交事件，不发布失败 tick 的候选状态，`saveState` 为 null。
- `Runtime` 构造支持注入探针世界（`PhysicsWorld3D`），生产路径留空仍走 Jolt；`runtime3d` 的钥匙门/检查点语义与快照哈希绑定不变。
- 回执的 Core 事务入口（`playtest.scene3d.run`、租约校验、快照固定读）等架构师对 Core 操作合同裁定后再接。

## GLB 原生网格派生物 cooker（2026-12-08，裁定「本地资产」第 3 条）

`mesh_cooker.hpp/.cpp` 提供 `cook_mesh(GLB bytes, path)`：从预检通过的 GLB 提取 triangle-list 几何数据，生成 `positions(f32le×3)`、可选 `normals(f32le×3)`、可选 `uv0(f32le×2)`、`indices(u32le)` 派生 block。每个 block 独立 SHA-256、byteLength 和元素数。先调 `preflight_glb` 确认结构安全，再做派生提取（POSITION 有限值、indices 范围、三角形预算等安全检查不重复）。CTest `engine3d.mesh` 覆盖正例与预检拦截负例。

