# Android APK 安装代次生成

`build_generation.py` 从调用方已固定的原件及逐项 SHA-256 生成待装配数据，不下载、签名或激活组件。它要求独立的 assembler 构建预像、PNG cooker 同代绑定、实际编辑器 base APK DEX 和完整许可；缺件或摘要不符时不创建输出。`jsonschema` 已安装时额外进行完整 Schema 检查；未安装时使用仅接受冻结 Schema 摘要的内置关键字检查。工具还读取同目录冻结的 `cooker-binding.schema.json`，按其 Schema 和规范原字节核对 cooker 绑定、身份及构建输入；Schema 摘要不符时关闭输出。

编辑器 APK 的 DEX 必须实际在 class_defs 中定义签名和验签入口，单纯含有同名字符串不足以通过；DEX 本身按标准文件头、签名和校验和验证。Core／Artifact 行须与 Android 原生清单的平台、版本、文件名、长度和摘要匹配。上述检查只验证登记材料，不等同于 Android 设备实际运行或签名许可。

```text
python native/tools/apk-export/build_generation.py --input <绝对路径/input.json> --schema <绝对路径/apk-offline-installation.android-main-touch.schema.json> --output <绝对路径/尚不存在的输出根>
```

输出根包含 `assets/apk-export/current.json` 和 `assets/apk-export/generations/<generation>/installation.json`，纯数据成员在该代的 `files/<逻辑路径>`；native_library 和 editor_dex 只进清单，不复制到 assets。安装角色 `roles.assembler` 位于 installation.json，逻辑路径为 `lib/arm64-v8a/libgg_android_player_assembler.so`；APK 打包器必须另外装入已核对的对应原生库并独立读回。

输入 JSON 精确包含：`generation`、`files`、`compilerHeader`、`nativeBundle`、`assemblerContract`、`assemblerAbi`、`assemblerHeader`、`editorApk`。后六项是 `{ "source": "绝对路径", "sha256": "sha256:<小写原字节摘要>" }`。`assemblerAbi` 是冻结的 `abi-v1.json`。`editorApk` 必须是可读的同次 base APK，其完整 DEX 成员将与文件表中的 `editor-code/classes*.dex` 原件比较；最终签名 APK 的真实成员仍须由后续打包回读确认。

`files` 的每一项恰为 `{ "path": "逻辑路径", "storage": "apk_asset|native_library|editor_dex", "source": "绝对路径", "sha256": "sha256:<摘要>", "provider": "来源ID", "license": { "id": "许可ID", "noticePath": "已登记许可文件逻辑路径" } }`。需包含冻结 Schema 的全部必选成员、实际编辑器 DEX、玩家和安装许可、固定目标规则及同代触控绑定。玩家 DEX 为逻辑名 `classes.dex`，编辑器 DEX 为 `editor-code/classes.dex` 等，不得混用。触控绑定的 generation、pair、脚本顺序、文件大小及摘要必须与实际输入一致；cooker 绑定和构建输入必须事先取得，不提供伪造默认值。

清单与来源对账成功后，工具只在全新输出根写入规范 UTF-8 JSON、复制 apk_asset 原件并逐件读回。stdout 的 `materials_prepared_not_activated` 表示材料文件已准备，不表示安装、签名、运行或许可已验收。实际宿主还需验证签名来源、导出符号、base APK 成员和运行期映射。

编辑器 APK 的 `package_inputs.py stage` 使用 `--apk-export-generation <输出根绝对路径>` 与 `--apk-assembler <同代 SO 绝对路径>` 同时接入；需要从其他位置提供冻结合同文件时，可通过 `--apk-export-schema <installation Schema 绝对路径>` 指定，其同目录必须含对应的 `cooker-binding.schema.json`。两个 Schema 均须匹配生成器中锁定的摘要。原有构建入口必须显式传入这些参数；缺少参数时沿旧版不含 APK 导出材料的路径执行。

## APK-10：准备同代输入

以下命令的尖括号均代表调用方提供的绝对路径；各输入必须来自同一次真实构建或明确固定的同代组件。脚本不下载、不签名、不激活，也不会补造缺失的许可或构建动作。

```text
python native/tools/apk-export/cooker_identity.py --log <完整构建日志> --link-log <真实链接动作.jsonl> --manifest <editor-native/Cargo.toml> --lock <editor-native/Cargo.lock> --metadata <cargo-metadata.json> --crate-root <native/artifact/image_cooker> --rustc <rustc> --cargo <cargo> --linker <NDK-clang> --producer <libgamegen_editor_native.so> --generation <代次> --output-dir <身份输出根>

python native/tools/apk-export/touch_binding.py --generation <代次> --runtime-pair <game-runtime.pair.json> --runtime-js <game-runtime.js> --runtime-wasm <game-runtime.wasm> --touch-core <touch-host.core.js> --touch-host <apk-touch-host.js> --bootstrap-entry <index.template.html> --bootstrap-script <apk-player-bootstrap.js> --output <apk-touch-host.binding.json>

python native/tools/apk-export/prepare_inputs.py --base-apk <base.apk> --native-dir <Android原生构建目录> --assembler-so <libgg_android_player_assembler.so> --assembler-build-inputs <apk-assembler.build-inputs.json> --rust-lib <libgamegen_editor_native.so> --wasm-pair-dir <WASM配对目录> --touch-template-dir <触控模板目录> --player-shell-dir <玩家壳目录> --cooker-binding <apk-png-cooker.binding.json> --cooker-build-inputs <apk-png-cooker.build-inputs.json> --touch-binding <apk-touch-host.binding.json> --ruleset <目标规则文件> --licenses <许可清单.json> --generation <代次> --output <input.json> --generation-output <尚不存在的代次输出根>
```

`cargo metadata --locked --offline --format-version 1` 的输出须与 Cargo 清单、锁文件和构建日志同代。`cooker_identity.py` 的 `inputClosureSha256` 是**开发闭包**：分别按路径或包名、版本和摘要排序的 `sourceFiles`（`path`、`sha256`）、`packages`（`name`、`version`、`checksum`）及 `toolFiles`（`path`、`sha256`）构成紧凑规范 JSON 后取 SHA-256；它是可复算的声明闭包，不是封闭沙箱采集。路径依赖没有可验证的注册表摘要时拒绝。

离线缓存不含非 Android 平台依赖时，可对同一锁文件增加 `--filter-platform aarch64-linux-android` 取得目标平台 metadata；若构建日志使用 rustup 的 `rustc` 代理，另用 `--rustc-proxy <日志中的代理路径>` 指定，脚本同时核对该代理指向的实际编译器。以实际链接记录中 `-o` 指定的产物作为 `--producer`，并另外确认其原字节摘要与要装包的 release 副本一致。

普通 Cargo `-vv` 不保证输出 rustc 内部调用 clang 的完整参数。构建端须将 `CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER` 指向可执行的链接包装器：包装器在同次构建中把每次实际调用记录为 JSONL 的一行 JSON 字符串数组，数组首项是真实 NDK clang 的绝对路径，后续项对应传给 clang 的参数（记录中展开 `@` 响应文件）；然后调用该 clang，原样传递参数并返回它的退出码。记录写入应支持并发且完整落盘。将该 JSONL 通过 `--link-log` 与同次 Cargo `-vv` 日志一同交给身份脚本；脚本按 `-o` 找到最终 `.so` 的唯一动作并核对工具路径，缺失或不匹配时拒绝。这是实际调用记录，不能单独证明构建在封闭沙箱中执行；包装器及其接入由构建端提供。

`--licenses` 是 UTF-8 JSON，恰含 `files` 和 `notices` 两个对象：`files` 将每个逻辑路径映射到 `{"provider":"来源ID","license":{"id":"许可ID","noticePath":"许可逻辑路径"}}`；`notices` 将 `assets/licenses/` 或 `provenance/licenses/` 下的许可逻辑路径映射到真实原件的绝对路径。两者须覆盖完整材料闭包，包括许可文件、玩家 DEX 和从 base APK 提取的全部编辑器 DEX。

`prepare_inputs.py --dry-run` 不运行安装代次生成器，仅生成 input.json 及其同名 `.dex` 目录（输入描述需要引用从真实 base APK 提取的 DEX 原件），标记 `prepared_input_not_validated`。DEX 目录中的来源记录标识 base APK 及其原字节摘要；已存在的 DEX 目录不会复用，每次都从本次 APK 重新提取并核对。非 dry-run 会继续调用 `build_generation.py`；后者拒绝时保留输入文件便于诊断，不产生安装代次。触控绑定可为每个原件附带对应的 `--<参数名>-sha256` 预期摘要以额外核对。

## Android 暂存并发与超时的设备验收边界

Java 将材料复制到本应用缓存的独立临时目录；Rust 完整核验后用 `renameat2(RENAME_NOREPLACE)` 发布正式代次。两个调用若并发到达发布阶段，先发布者成功，另一方不会覆盖正式目录，返回发布失败并需重试；重试时已有正式目录仍须按清单重新核验。内核不支持该原子操作时同样安全失败。

后台调用等待事件线程最多 60 秒；超时不能中断已经开始或尚在事件队列里的 Java 复制。迟到的复制正常返回时，桥接层只尝试清理符合本次代次临时目录命名规则的结果；复制失败时由 Java 尝试清理临时目录。进程被终止、复制长期未返回或删除失败时不保证立即清理；这些并发、超时和残留情况仍需在授权的隔离 Android 设备或模拟器上验证，当前仅依据源码描述，不代表已实测。
