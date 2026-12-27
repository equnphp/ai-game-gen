//! 核对内嵌 OpenCode 机器合同的原字节身份。
use sha2::{Digest, Sha256};

fn main() {
    android_preview();
    // 存档与生成、碰撞、寻路规则绑定。运行时只携带摘要，玩家包不嵌入研发源文件。
    let mut rules = Sha256::new();
    rules.update(b"gg-world-explore-rules/2");
    for path in ["src/viewport/world/sim.rs", "src/viewport/world/terrain.rs",
                 "src/viewport/world/footprint.rs", "src/viewport/world/contact.rs", "src/navigation/grid.rs"] {
        println!("cargo:rerun-if-changed={path}");
        rules.update(std::fs::read(path).expect("世界规则源文件缺失"));
    }
    println!("cargo:rustc-env=GG_WORLD_RULES_DIGEST=sha256:{:x}", rules.finalize());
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
            "df6bcbf72e501e0b4fea78ef8971134e4662b7deaa2350589624dc9713f40cf0",
        ),
        (
            "store-binder.schema.json",
            "46f8c9ce0fee3e0ed648396930121b429b3e6ae08d5b5021d0e91dcc614b83bd",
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

/// 只有同次指定安卓作者库和 Jolt 静态库才编入预览入口。缺失任一组件拒绝半装配。
fn android_preview() {
    println!("cargo:rustc-check-cfg=cfg(gg_android_fps)");
    for name in ["GG_ANDROID_FPS_CORE","GG_ANDROID_FPS_PHYSICS"] {
        println!("cargo:rerun-if-env-changed={name}");
    }
    if std::env::var("TARGET").as_deref()!=Ok("aarch64-linux-android") {return}
    let core=std::env::var_os("GG_ANDROID_FPS_CORE");
    let fps=std::env::var_os("GG_ANDROID_FPS_PHYSICS");
    if core.is_none() && fps.is_none() {return}
    for (root,names) in [
        (fps.expect("GG_ANDROID_FPS_PHYSICS"),&["gg_fps_physics","Jolt"][..]),
        (core.expect("GG_ANDROID_FPS_CORE"),&["gg_scene3d","gg_values","gg_hash","gg_unicode"][..])
    ] {
        let dir=std::path::PathBuf::from(root);
        println!("cargo:rustc-link-search=native={}",dir.display());
        for name in names {
            let file=dir.join(format!("lib{name}.a"));
            assert!(file.is_file(),"missing {}",file.display());
            println!("cargo:rerun-if-changed={}",file.display());
            println!("cargo:rustc-link-lib=static={name}");
        }
    }
    println!("cargo:rustc-link-lib=dylib=c++_shared");
    println!("cargo:rustc-cfg=gg_android_fps");
}
