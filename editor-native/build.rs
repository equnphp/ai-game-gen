//! 核对内嵌 OpenCode 机器合同的原字节身份。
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
    verify_store_contract();
}

fn verify_store_contract() {
    // AIDL 顺序、分隔和原字节固定，按同一摘要绑定已核部署。
    const CONTROL: &str =
        "android/src/main/aidl/com/aimeta/gamegen/opencode/store/v1/IOpenCodeStoreControl.aidl";
    const CALLBACK: &str =
        "android/src/main/aidl/com/aimeta/gamegen/opencode/store/v1/IOpenCodeImageStore.aidl";
    const CHECKOUT: &str =
        "android/src/main/aidl/com/aimeta/gamegen/opencode/store/v1/OpenCodeCheckoutReply.aidl";
    let mut hash = Sha256::new();
    for (index, file) in [CONTROL, CALLBACK, CHECKOUT].into_iter().enumerate() {
        println!("cargo:rerun-if-changed={file}");
        let data = std::fs::read(file).expect("缺少 Android OpenCode 存储 AIDL");
        assert!(!data.contains(&b'\r') && data.ends_with(b"\n"));
        if index != 0 {
            hash.update([0]);
        }
        hash.update(data);
    }
    assert_eq!(
        format!("{:x}", hash.finalize()),
        "8e8a680b09f38f50eda63c9ccc387765ea6151114bc6ba4290b3ca5723b4adaa",
        "OpenCode 存储 AIDL 摘要不符"
    );
    let root = "../native/contracts/opencode/android-opencode-store-binder.1";
    for (file, expected) in [
        (
            "store-policy.json",
            "047859b9e2c1af670946296d08b073d2c134f99a537a0a4ecc1c73fc44e1e763",
        ),
        (
            "store-binder.schema.json",
            "de6f09df248bf6eb7cb2f0a9de41938ed4f1184c94d265f98862d6d86075c45a",
        ),
        (
            "verify-store.schema.json",
            "b521c68b95111627221e7310a8b38b7224752d0fa4cd9389745bba6b74e2236c",
        ),
    ] {
        let path = format!("{root}/{file}");
        println!("cargo:rerun-if-changed={path}");
        let data = std::fs::read(path).expect("缺少 Android OpenCode 存储机器合同");
        assert_eq!(
            format!("{:x}", Sha256::digest(data)),
            expected,
            "{file} 摘要不符"
        );
    }
}
