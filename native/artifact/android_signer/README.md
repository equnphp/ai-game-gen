# Android 玩家 APK 本机签名

模块源码根为 `src/main/java`，宿主按 Android API 26 及以上构建并放在编辑器本机应用内。该模块使用应用私有 AndroidKeyStore。共享 C++ 组装器先在本次独占的私有作业槽落稳 `unsigned.apk`，然后由受信宿主调用签名模块。公开 SDK ABI 不需要增加签名方法，C++ 输出按实际文件和原始摘要与 Java 签名步骤交接。

1. 宿主调用 `LocalSigningIdentity.invoke(Context, "status")` 查询。用户在界面明确确认新建后调用 `invoke(Context, "create")`。两个操作均立即返回状态或 `pending`，持久化及 KeyStore 工作在后台串行执行。界面只能读取状态、证书指纹或错误码。未来签名 worker 从 Java 宿主的包私有 `openForSigning()` 取得已授权的本机签名句柄。
2. 宿主把固定导出配置生成的 `ApkIdentity`、标签、未签包真实 SHA-256、当前已选证书指纹和明确的 `Intent` 交给 `signDevelopment()`。升级必须另外提供来自当前可见安装或可信交付收据的 `ApkIdentity.Baseline`。`readVisibleInstallation()` 只返回系统允许读取的当前身份。低版本或同版重打包可以另存为普通开发制品，不能作为升级。
3. 模块在相同槽位排他创建 `signed.apk`，按 v2 规范签原始 signed-data。返回前独立重开成品，验证受管输入、内容、公证书、RSA 签名、ZIP 成员、系统读取的包身份和资源。签名失败时只清理本次创建的输出。
4. 调用方依据已验证证书、包身份、整件摘要、长度和冻结作业上下文形成收据，再通过自己的 SAF 授权步骤发布，并重开目的文档核对摘要。宿主保留原作业请求及私有槽位，在效果不明确时先对账。

该模块的开发身份使用 RSA 2048 和 AndroidKeyStore 中的 SHA-256、PKCS#1 v1.5 签名授权。v2 签名块使用 `0x0103`。APK 结构以首开发组合单卷 ZIP32、无 EOCD 注释、单签名者和单证书为准。

设备标识记录位于应用私有 NoBackup 目录。只有在落稳请求和提交标记后才调用 AndroidKeyStore。若重启时原条目已存在，核对它并补齐回执；若已提交但原条目缺席，返回 `SIGNING_IDENTITY_OUTCOME_UNKNOWN`，仍保留当次记录。损坏或失配的既有记录也保留。状态查询不能生成密钥。
