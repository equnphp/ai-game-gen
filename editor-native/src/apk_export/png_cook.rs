//! 进程内 PNG 加工适配：C++ Artifact 经 `ggapk_bind_v2` 同步送来 request、PNG、metadata 与同一保留快照的
//! Settings2 原字节，这里原样交给 `gg_image_cooker::cook_snapshot_png`，不补造任何快照内容。
//! 描述符、像素与加工键预像的复核由 C++ 编译器完成；本模块只做形状与错误码映射。
use serde::Serialize;
use sha2::{Digest, Sha256};

/// 一次加工的结果：规范描述符原字节、RGBA 像素与加工键预像。
#[derive(Debug, Serialize)]
pub struct CookedImage {
    pub descriptor: Vec<u8>,
    pub rgba: Vec<u8>,
    pub preimage: Vec<u8>,
}

pub fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// `request` 必须是 C++ 编译器生成的 CookRequest 原字节；任何失败都以库的稳定错误码返回。
pub fn cook(request: &[u8], png: &[u8], metadata: &[u8], settings: &[u8]) -> Result<CookedImage, String> {
    let request: gg_image_cooker::CookRequest =
        serde_json::from_slice(request).map_err(|_| "INVALID_MESSAGE".to_string())?;
    let cooked = gg_image_cooker::cook_snapshot_png(&request, png, metadata, settings)
        .map_err(|error| error.code.to_string())?;
    Ok(CookedImage {
        descriptor: cooked.descriptor,
        rgba: cooked.image.pixels,
        preimage: cooked.cook_key_preimage,
    })
}