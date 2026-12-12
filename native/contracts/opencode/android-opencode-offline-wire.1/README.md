# Android OpenCode 消息页机器合同

本目录保存 `android-opencode-offline-wire.1` 的运行输入，不是架构设计文档。

- `message-page.schema.json`：35,509 字节，SHA-256 `57d22741309a753330798299344dc98d27942f05f6c68c39fa8538620d11883b`。
- 上游：OpenCode 1.3.14，固定提交 `cc50b778eb1dfb909b667af0d08d26ba88e8e529`。
- OpenAPI 摘要：`sha256:05be7298de072704de1b1d1b7140dab4c42c51cc96be5493b97f576de82c677e`。
- AIDL 组合摘要：`sha256:7cd706351f37f56ca8813e49a27c0cf028441ff1cdad9265e7723478a7e0afad`。

`editor-native/build.rs` 在构建时复核长度和摘要。`jsonschema 0.61.2`（MIT）以 Draft 2020-12 编译一次并复用，关闭默认网络、文件引用功能；显式拒绝外部 Schema 检索。其离线 crate 归档 SHA-256 为 `0e37f27df77c7887edbc5f5a59ecd8e5ec4a669319266ec1b61068667a603183`。传递依赖由 `editor-native/Cargo.lock` 锁定。

内联与管道均先严格解析原字节，再执行 Schema、limit、会话归属与消息/part 关联校验。管道调用方还须验证只读 FD、真实 EOF 和单调时钟截止时间。

实际 Android 隔离 Service、签名 OpenCode 组件和真机回读仍需单独接收；本文件不构成运行或发布许可。
