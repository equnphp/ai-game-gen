//! 作业库的路线中立存储层：SQLite 包装与 journal（冻结 DDL、审计、目录租约）。
//! H5 导出、OpenCode 会话日志与 APK 导出共用同一实现，各平台都编译；路线相关的校验留在各自模块。
pub(crate) type Result<T> = std::result::Result<T, String>;
pub(crate) fn need(condition: bool, code: &str) -> Result<()> {
    if condition {
        Ok(())
    } else {
        Err(code.to_owned())
    }
}
pub(crate) fn uuid_text(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|uuid| {
        uuid.get_version_num() == 4
            && uuid.get_variant() == uuid::Variant::RFC4122
            && uuid.to_string() == value
    })
}
pub(crate) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(i64::MAX as u128) as i64
}
pub(crate) fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("sha256:{:x}", Sha256::digest(bytes))
}
#[path = "h5_save/sqlite.rs"]
pub(crate) mod sqlite;
#[path = "h5_save/journal.rs"]
pub(crate) mod journal;
