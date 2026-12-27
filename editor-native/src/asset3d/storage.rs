//! 只验证本编译器生成的配方型资产；任意第三方 GLB 必须走普通模型导入。
use super::*;
use serde_json::{Value, json};

fn inspect(bytes: &[u8]) -> Result<Value, Error> {
    let error = "MODEL_GLB_HEADER";
    let word = |n: usize| -> Result<usize, Error> {
        Ok(u32::from_le_bytes(
            bytes
                .get(n..n + 4)
                .ok_or(error)?
                .try_into()
                .map_err(|_| error)?,
        ) as usize)
    };
    if bytes.len() > 4 * 1024 * 1024
        || word(0)? != 0x46546c67
        || word(4)? != 2
        || word(8)? != bytes.len()
        || word(16)? != 0x4e4f534a
    {
        return Err(error);
    }
    let len = word(12)?;
    if len > 256 * 1024 || len % 4 != 0 {
        return Err(error);
    }
    let stop = 20 + len;
    if word(stop + 4)? != 0x004e4942 || word(stop)? != bytes.len() - stop - 8 {
        return Err(error);
    }
    let root: Value = serde_json::from_slice(&bytes[20..stop]).map_err(|_| error)?;
    if root["buffers"][0]["byteLength"] != word(stop)? || root["asset"]["version"] != "2.0" {
        return Err(error);
    }
    Ok(root)
}
impl Model {
    /// 只有按配方重编得到同样的整份字节才能恢复可编辑模型和效果，拒绝被替换的 BIN。
    pub fn reopen(bytes: &[u8]) -> Result<Self, Error> {
        let root = inspect(bytes)?;
        let recipe = &root["asset"]["extras"]["gamegenRecipe"];
        let mut model = compile(&recipe.to_string())?;
        if model.glb != bytes {
            return Err("MODEL_CONTENT_MISMATCH");
        }
        // 读回顶点、材质和关键帧，不以重复生成的预览几何代替发布的二进制内容。
        model.glb = bytes.to_vec();
        decode::decode(&mut model)?;
        Ok(model)
    }

    /// 异平台的三角函数有末位浮点差异。只在已独立绑定整件摘要后走容差解码。
    pub fn from_verified_bytes(bytes: &[u8], expected_hash: &str) -> Result<Self, Error> {
        if bytes.len() > 4 * 1024 * 1024
            || format!("sha256:{:x}", Sha256::digest(bytes)) != expected_hash
        {
            return Err("MODEL_CONTENT_MISMATCH");
        }
        let root = inspect(bytes)?;
        let mut model = compile(&root["asset"]["extras"]["gamegenRecipe"].to_string())?;
        model.glb = bytes.to_vec();
        decode::decode(&mut model)?;
        Ok(model)
    }
    /// 匹配 glb3d.cpp 的 preflight_glb 预像。此处给提案提供实测计数；Core 仍独立解析上传内容。
    pub fn metadata(&self) -> Result<Value, Error> {
        let root = inspect(&self.glb)?;
        let fail = "MODEL_GLB_LAYOUT";
        let count = |k: &str| root[k].as_array().map(Vec::len).ok_or(fail);
        let nodes = count("nodes")?;
        let meshes = count("meshes")?;
        let animations = if root.get("animations").is_some() {
            count("animations")?
        } else {
            0
        };
        if nodes != self.parts.len()
            || meshes != nodes
            || animations != usize::from(!self.tracks.is_empty())
        {
            return Err(fail);
        }
        let mut triangles = 0;
        for i in 0..meshes {
            let prim = &root["meshes"][i]["primitives"][0];
            let idx = prim["indices"].as_u64().ok_or(fail)? as usize;
            let indices = root["accessors"][idx]["count"].as_u64().ok_or(fail)? as usize;
            if indices != self.parts[i].mesh.indices.len() || indices % 3 != 0 {
                return Err(fail);
            }
            triangles += indices / 3;
        }
        if triangles != self.triangles {
            return Err(fail);
        }
        let meta = json!({"assetVersion":"2.0","bufferBytes":root["buffers"][0]["byteLength"],"accessors":count("accessors")?,
            "bufferViews":count("bufferViews")?,"nodes":nodes,"meshes":meshes,"triangles":triangles,"skins":0,
            "animations":animations,"textureCooker":"not_run_no_embedded_images","extensions":[]});
        // 预像仅含 ASCII 键与整数，按字典序编码，与 C++ nlohmann::json 默认对象序一致。
        let canonical: std::collections::BTreeMap<_, _> =
            meta.as_object().ok_or(fail)?.iter().collect();
        let hash = format!(
            "sha256:{:x}",
            Sha256::digest(serde_json::to_vec(&canonical).map_err(|_| fail)?)
        );
        Ok(
            json!({"originalHash":self.hash(),"metadataHash":hash,"nodes":nodes,"meshes":meshes,"triangles":triangles,
            "hasSkin":false,"hasAnimation":animations>0,"textureCooker":"not_required_for_static_mesh"}),
        )
    }
}
