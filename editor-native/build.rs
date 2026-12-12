//! 核对内嵌 OpenCode 消息 Schema 的原字节身份，禁止本机忽略目录参与构建。
use sha2::{Digest, Sha256};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    const PATH: &str =
        "../native/contracts/opencode/android-opencode-offline-wire.1/message-page.schema.json";
    const BYTES: &[u8] = include_bytes!(
        "../native/contracts/opencode/android-opencode-offline-wire.1/message-page.schema.json"
    );
    const SHA256: &str = "57d22741309a753330798299344dc98d27942f05f6c68c39fa8538620d11883b";
    println!("cargo:rerun-if-changed={PATH}");
    assert_eq!(BYTES.len(), 35_509, "OpenCode 消息 Schema 字节数不符");
    let actual = format!("{:x}", Sha256::digest(BYTES));
    assert_eq!(actual, SHA256, "OpenCode 消息 Schema 摘要不符");
    println!("cargo:rustc-env=GG_OPENCODE_MESSAGE_SCHEMA_SHA256=sha256:{actual}");
}
