//! 将模型空间的静态部件编码为单缓冲区 GLB；网格质量与业务预算由调用方负责。
use super::Part;
use serde_json::{Value, json};

const LIMIT: &str = "MODEL_GLB_LIMIT";
const INVALID: &str = "MODEL_GLB_INVALID";
const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_JSON: usize = 16 * 1024 * 1024;

/// 编码按输入顺序排列的静态部件；不写外部资源、扩展、动画或用户数据。
pub(super) fn encode(name: &str, parts: &[Part]) -> Result<Vec<u8>, &'static str> {
    if name.trim().is_empty() || parts.is_empty() {
        return Err(INVALID);
    }
    // 与原生读取器的网格数量、文件大小和三角形检查保持一致。
    if parts.len() > 1024 || name.len() > MAX_JSON {
        return Err(LIMIT);
    }
    let mut bin_len = 0usize;
    let mut triangles = 0usize;
    for part in parts {
        let mesh = &part.mesh;
        if mesh.positions.is_empty()
            || mesh.normals.len() != mesh.positions.len()
            || mesh.indices.is_empty()
            || mesh.indices.len() % 3 != 0
            || mesh
                .indices
                .iter()
                .any(|&i| i as usize >= mesh.positions.len())
            || mesh.positions.iter().flatten().any(|v| !v.is_finite())
        {
            return Err(INVALID);
        }
        for n in &mesh.normals {
            // 非零法线可在写入时归一化，避免不合规格的 NORMAL 数据。
            let length2: f64 = n.iter().map(|&v| f64::from(v).powi(2)).sum();
            if !length2.is_finite() || length2 == 0.0 {
                return Err(INVALID);
            }
        }
        let material = &part.material;
        if material
            .color
            .iter()
            .chain(material.emission.iter())
            .chain([&material.metallic, &material.roughness])
            .any(|&v| !v.is_finite() || !(0.0..=1.0).contains(&v))
        {
            return Err(INVALID);
        }
        // 读取器按每个 primitive 的索引数和已累计三角形数检查上限。
        if mesh.indices.len() > 600_000usize.saturating_sub(triangles) {
            return Err(LIMIT);
        }
        triangles = triangles.checked_add(mesh.indices.len() / 3).ok_or(LIMIT)?;
        let vertices_bytes = mesh.positions.len().checked_mul(24).ok_or(LIMIT)?;
        let indices_bytes = mesh.indices.len().checked_mul(4).ok_or(LIMIT)?;
        bin_len = bin_len
            .checked_add(vertices_bytes)
            .and_then(|n| n.checked_add(indices_bytes))
            .ok_or(LIMIT)?;
        if bin_len > MAX_FILE {
            return Err(LIMIT);
        }
    }

    let mut bin = Vec::new();
    bin.try_reserve_exact(bin_len).map_err(|_| LIMIT)?;
    let mut nodes = Vec::with_capacity(parts.len());
    let mut meshes = Vec::with_capacity(parts.len());
    let mut materials = Vec::with_capacity(parts.len());
    let mut views = Vec::with_capacity(parts.len() * 3);
    let mut accessors = Vec::with_capacity(parts.len() * 3);
    for (i, part) in parts.iter().enumerate() {
        let mesh = &part.mesh;
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        let position_offset = bin.len();
        for p in &mesh.positions {
            for axis in 0..3 {
                min[axis] = min[axis].min(p[axis]);
                max[axis] = max[axis].max(p[axis]);
                bin.extend_from_slice(&p[axis].to_le_bytes());
            }
        }
        let normal_offset = bin.len();
        for n in &mesh.normals {
            let length = n.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>().sqrt();
            for &v in n {
                bin.extend_from_slice(&((f64::from(v) / length) as f32).to_le_bytes());
            }
        }
        let index_offset = bin.len();
        for &index in &mesh.indices {
            bin.extend_from_slice(&index.to_le_bytes());
        }
        let base = i * 3;
        views.push(json!({"buffer":0,"byteOffset":position_offset,"byteLength":normal_offset-position_offset,"target":34962}));
        views.push(json!({"buffer":0,"byteOffset":normal_offset,"byteLength":index_offset-normal_offset,"target":34962}));
        views.push(json!({"buffer":0,"byteOffset":index_offset,"byteLength":bin.len()-index_offset,"target":34963}));
        accessors.push(json!({"bufferView":base,"componentType":5126,"count":mesh.positions.len(),"type":"VEC3","min":min,"max":max}));
        accessors.push(json!({"bufferView":base+1,"componentType":5126,"count":mesh.normals.len(),"type":"VEC3"}));
        accessors.push(json!({"bufferView":base+2,"componentType":5125,"count":mesh.indices.len(),"type":"SCALAR"}));
        let label = format!("part-{i}");
        nodes.push(json!({"name":label,"mesh":i}));
        meshes.push(json!({"name":format!("part-{i}"),"primitives":[{"attributes":{"POSITION":base,"NORMAL":base+1},"indices":base+2,"material":i,"mode":4}]}));
        let m = &part.material;
        materials.push(json!({"pbrMetallicRoughness":{"baseColorFactor":[m.color[0],m.color[1],m.color[2],1.0],"metallicFactor":m.metallic,"roughnessFactor":m.roughness},"emissiveFactor":m.emission}));
    }
    let root: Value = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"name":name,"nodes":(0..parts.len()).collect::<Vec<_>>() }],
        "nodes":nodes,"meshes":meshes,"materials":materials,"buffers":[{"byteLength":bin.len()}],"bufferViews":views,"accessors":accessors});
    let mut json_bytes = serde_json::to_vec(&root).map_err(|_| INVALID)?;
    if json_bytes.len() > MAX_JSON {
        return Err(LIMIT);
    }
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    // 各数据元素都是四字节，保留显式填充以确保 GLB 块符合格式。
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 12usize
        .checked_add(8)
        .and_then(|n| n.checked_add(json_bytes.len()))
        .and_then(|n| n.checked_add(8))
        .and_then(|n| n.checked_add(bin.len()))
        .ok_or(LIMIT)?;
    if total > MAX_FILE {
        return Err(LIMIT);
    }
    let total_u32 = u32::try_from(total).map_err(|_| LIMIT)?;
    let json_len = u32::try_from(json_bytes.len()).map_err(|_| LIMIT)?;
    let bin_chunk_len = u32::try_from(bin.len()).map_err(|_| LIMIT)?;
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| LIMIT)?;
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&total_u32.to_le_bytes());
    out.extend_from_slice(&json_len.to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&bin_chunk_len.to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    Ok(out)
}

/// 按原始部件顺序编码动作，并附带调用方已校验的可重开配方。
/// 轨道平移是绝对坐标；未列入轨道的部件保持世界坐标和静态节点。
pub(super) fn animated(
    name: &str,
    parts: &[Part],
    tracks: &[super::Track],
    recipe: &Value,
) -> Result<Vec<u8>, &'static str> {
    const FRAMES: usize = 61;
    if parts.len() > 1024 || tracks.len() > parts.len() {
        return Err(LIMIT);
    }
    let mut seen = vec![false; parts.len()];
    for track in tracks {
        if track.part >= parts.len()
            || seen[track.part]
            || track.center.iter().any(|v| !v.is_finite())
            || (track.rotations.is_empty() && track.translations.is_empty())
            || (!track.rotations.is_empty() && track.rotations.len() != FRAMES)
            || (!track.translations.is_empty() && track.translations.len() != FRAMES)
            || track.translations.iter().flatten().any(|v| !v.is_finite())
        {
            return Err(INVALID);
        }
        seen[track.part] = true;
        for rotation in &track.rotations {
            let length2: f64 = rotation.iter().map(|&v| f64::from(v).powi(2)).sum();
            if !length2.is_finite() || length2 == 0.0 {
                return Err(INVALID);
            }
        }
    }

    // 重用静态编码的完整校验与材质结构，再仅改写被绑定部件的顶点。
    let original = encode(name, parts)?;
    let json_len = u32::from_le_bytes(original[12..16].try_into().map_err(|_| INVALID)?) as usize;
    let json_end = 20usize.checked_add(json_len).ok_or(LIMIT)?;
    let bin_start = json_end.checked_add(8).ok_or(LIMIT)?;
    let mut root: Value =
        serde_json::from_slice(original.get(20..json_end).ok_or(INVALID)?).map_err(|_| INVALID)?;
    let mut bin = original.get(bin_start..).ok_or(INVALID)?.to_vec();
    root["asset"]["extras"] = json!({"gamegenRecipe":recipe});

    for track in tracks {
        let accessor_index = track.part * 3;
        let view_index = root["accessors"][accessor_index]["bufferView"]
            .as_u64()
            .ok_or(INVALID)? as usize;
        let offset = root["bufferViews"][view_index]["byteOffset"]
            .as_u64()
            .ok_or(INVALID)? as usize;
        let mut min = [f32::INFINITY; 3];
        let mut max = [f32::NEG_INFINITY; 3];
        for (vertex, position) in parts[track.part].mesh.positions.iter().enumerate() {
            for axis in 0..3 {
                let local = position[axis] - track.center[axis];
                if !local.is_finite() {
                    return Err(INVALID);
                }
                min[axis] = min[axis].min(local);
                max[axis] = max[axis].max(local);
                let start = offset
                    .checked_add(vertex.checked_mul(12).ok_or(LIMIT)?)
                    .and_then(|n| n.checked_add(axis * 4))
                    .ok_or(LIMIT)?;
                let end = start.checked_add(4).ok_or(LIMIT)?;
                bin.get_mut(start..end)
                    .ok_or(INVALID)?
                    .copy_from_slice(&local.to_le_bytes());
            }
        }
        root["accessors"][accessor_index]["min"] = json!(min);
        root["accessors"][accessor_index]["max"] = json!(max);
        root["nodes"][track.part]["translation"] = json!(track.center);
    }

    if !tracks.is_empty() {
        let mut channels = Vec::new();
        let mut samplers = Vec::new();
        let time_offset = bin.len();
        for frame in 0..FRAMES {
            bin.extend_from_slice(&(frame as f32 / 30.0).to_le_bytes());
        }
        let time_view = root["bufferViews"].as_array().ok_or(INVALID)?.len();
        root["bufferViews"]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(json!({
                "buffer":0,"byteOffset":time_offset,"byteLength":FRAMES * 4
            }));
        let time_accessor = root["accessors"].as_array().ok_or(INVALID)?.len();
        root["accessors"]
            .as_array_mut()
            .ok_or(INVALID)?
            .push(json!({
                "bufferView":time_view,"componentType":5126,"count":FRAMES,
                "type":"SCALAR","min":[0.0],"max":[2.0]
            }));
        for track in tracks {
            for path in ["rotation", "translation"] {
                let is_rotation = path == "rotation";
                if (is_rotation && track.rotations.is_empty())
                    || (!is_rotation && track.translations.is_empty())
                {
                    continue;
                }
                let offset = bin.len();
                if is_rotation {
                    for rotation in &track.rotations {
                        // GLB 的四元数使用 xyzw，写入前规范化而不改变旋转。
                        let length = rotation
                            .iter()
                            .map(|&v| f64::from(v).powi(2))
                            .sum::<f64>()
                            .sqrt();
                        for &value in rotation {
                            bin.extend_from_slice(
                                &((f64::from(value) / length) as f32).to_le_bytes(),
                            );
                        }
                    }
                } else {
                    for translation in &track.translations {
                        for &value in translation {
                            bin.extend_from_slice(&value.to_le_bytes());
                        }
                    }
                }
                if bin.len() > MAX_FILE {
                    return Err(LIMIT);
                }
                let view = root["bufferViews"].as_array().ok_or(INVALID)?.len();
                root["bufferViews"]
                    .as_array_mut()
                    .ok_or(INVALID)?
                    .push(json!({
                        "buffer":0,"byteOffset":offset,"byteLength":bin.len()-offset
                    }));
                let output = root["accessors"].as_array().ok_or(INVALID)?.len();
                root["accessors"]
                    .as_array_mut()
                    .ok_or(INVALID)?
                    .push(json!({
                        "bufferView":view,"componentType":5126,"count":FRAMES,
                        "type":if is_rotation { "VEC4" } else { "VEC3" }
                    }));
                let sampler = samplers.len();
                samplers
                    .push(json!({"input":time_accessor,"output":output,"interpolation":"LINEAR"}));
                channels.push(json!({"sampler":sampler,"target":{"node":track.part,"path":path}}));
            }
        }
        root["animations"] = json!([{"name":"Loop","samplers":samplers,"channels":channels}]);
    }
    root["buffers"][0]["byteLength"] = json!(bin.len());
    let mut json_bytes = serde_json::to_vec(&root).map_err(|_| INVALID)?;
    if json_bytes.len() > MAX_JSON {
        return Err(LIMIT);
    }
    while json_bytes.len() % 4 != 0 {
        json_bytes.push(b' ');
    }
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let total = 28usize
        .checked_add(json_bytes.len())
        .and_then(|n| n.checked_add(bin.len()))
        .ok_or(LIMIT)?;
    if total > MAX_FILE {
        return Err(LIMIT);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| LIMIT)?;
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(total).map_err(|_| LIMIT)?.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(json_bytes.len())
            .map_err(|_| LIMIT)?
            .to_le_bytes(),
    );
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json_bytes);
    out.extend_from_slice(&u32::try_from(bin.len()).map_err(|_| LIMIT)?.to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&bin);
    Ok(out)
}
#[cfg(test)]
mod tests {
    use super::*;

    fn triangle() -> Part {
        let mut part = Part::default();
        part.mesh.positions = vec![[-1.0, 0.0, 2.0], [2.0, 0.0, 2.0], [0.0, 3.0, -1.0]];
        part.mesh.normals = vec![[0.0, 2.0, 0.0]; 3];
        part.mesh.indices = vec![0, 1, 2];
        part.material.color = [0.2, 0.4, 0.6];
        part.material.metallic = 0.3;
        part.material.roughness = 0.7;
        part.material.emission = [0.1, 0.0, 0.2];
        part
    }

    fn u32_at(bytes: &[u8], offset: usize) -> u32 {
        u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn writes_aligned_parts_materials_and_binary_data() {
        let bytes = encode("原创模型", &[triangle(), triangle()]).unwrap();
        assert_eq!(&bytes[..4], b"glTF");
        assert_eq!(u32_at(&bytes, 4), 2);
        assert_eq!(u32_at(&bytes, 8) as usize, bytes.len());
        let json_len = u32_at(&bytes, 12) as usize;
        assert_eq!(json_len % 4, 0);
        assert_eq!(&bytes[16..20], b"JSON");
        let root: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        let bin_header = 20 + json_len;
        assert_eq!(&bytes[bin_header + 4..bin_header + 8], b"BIN\0");
        let bin = &bytes[bin_header + 8..];
        assert_eq!(u32_at(&bytes, bin_header) as usize, bin.len());
        assert_eq!(root["buffers"][0]["byteLength"], bin.len());
        assert!(root["buffers"][0].get("uri").is_none());
        assert_eq!(root["nodes"][1]["name"], "part-1");
        assert_eq!(root["meshes"][1]["primitives"][0]["indices"], 5);
        assert_eq!(root["accessors"][0]["min"], json!([-1.0, 0.0, -1.0]));
        assert_eq!(root["accessors"][0]["max"], json!([2.0, 3.0, 2.0]));
        assert_eq!(root["accessors"][2]["componentType"], 5125);
        assert_eq!(
            root["materials"][0]["pbrMetallicRoughness"]["metallicFactor"],
            json!(0.3_f32)
        );
        assert_eq!(
            root["materials"][0]["emissiveFactor"],
            json!([0.1_f32, 0.0_f32, 0.2_f32])
        );
        for view in root["bufferViews"].as_array().unwrap() {
            assert_eq!(view["byteOffset"].as_u64().unwrap() % 4, 0);
        }
        let normal = root["bufferViews"][1]["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(
            f32::from_le_bytes(bin[normal + 4..normal + 8].try_into().unwrap()),
            1.0
        );
        let indices = root["bufferViews"][2]["byteOffset"].as_u64().unwrap() as usize;
        assert_eq!(
            [
                u32_at(bin, indices),
                u32_at(bin, indices + 4),
                u32_at(bin, indices + 8)
            ],
            [0, 1, 2]
        );
    }

    #[test]
    fn rejects_invalid_meshes_and_materials() {
        assert!(encode("x", &[]).is_err());
        assert!(encode("", &[triangle()]).is_err());
        let mut part = triangle();
        part.mesh.indices[1] = 3;
        assert!(encode("x", &[part]).is_err());
        let mut part = triangle();
        part.mesh.indices.pop();
        assert!(encode("x", &[part]).is_err());
        let mut part = triangle();
        part.mesh.normals.pop();
        assert!(encode("x", &[part]).is_err());
        let mut part = triangle();
        part.mesh.normals[0] = [0.0; 3];
        assert!(encode("x", &[part]).is_err());
        let mut part = triangle();
        part.mesh.positions[0][0] = f32::NAN;
        assert!(encode("x", &[part]).is_err());
        let mut part = triangle();
        part.material.roughness = 1.1;
        assert!(encode("x", &[part]).is_err());
    }

    fn decoded(bytes: &[u8]) -> (Value, &[u8]) {
        let json_len = u32_at(bytes, 12) as usize;
        let root = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
        (root, &bytes[28 + json_len..])
    }

    fn accessor_offset(root: &Value, index: usize) -> usize {
        let view = root["accessors"][index]["bufferView"].as_u64().unwrap() as usize;
        root["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize
    }

    fn f32_at(bytes: &[u8], offset: usize) -> f32 {
        f32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
    }

    #[test]
    fn animation_uses_local_vertices_absolute_motion_and_shared_times() {
        let track = super::super::Track {
            part: 0,
            center: [1.0, 2.0, 3.0],
            rotations: vec![[0.0, 0.0, 0.0, 2.0]; 61],
            translations: vec![[4.0, 5.0, 6.0]; 61],
        };
        let recipe = json!({"kind":"fixture","seed":12});
        let bytes = animated("动作", &[triangle(), triangle()], &[track], &recipe).unwrap();
        assert_eq!(u32_at(&bytes, 8) as usize, bytes.len());
        let (root, bin) = decoded(&bytes);
        assert_eq!(root["asset"]["extras"]["gamegenRecipe"], recipe);
        assert_eq!(root["nodes"][0]["translation"], json!([1.0, 2.0, 3.0]));
        assert!(root["nodes"][1].get("translation").is_none());
        assert_eq!(root["accessors"][0]["min"], json!([-2.0, -2.0, -4.0]));
        assert_eq!(root["accessors"][0]["max"], json!([1.0, 1.0, -1.0]));
        let position = accessor_offset(&root, 0);
        assert_eq!(
            [
                f32_at(bin, position),
                f32_at(bin, position + 4),
                f32_at(bin, position + 8)
            ],
            [-2.0, -2.0, -1.0]
        );
        let animation = &root["animations"][0];
        assert_eq!(animation["name"], "Loop");
        assert_eq!(animation["channels"].as_array().unwrap().len(), 2);
        assert_eq!(
            animation["channels"][0]["target"],
            json!({"node":0,"path":"rotation"})
        );
        assert_eq!(
            animation["channels"][1]["target"],
            json!({"node":0,"path":"translation"})
        );
        let samplers = animation["samplers"].as_array().unwrap();
        assert_eq!(samplers[0]["interpolation"], "LINEAR");
        assert_eq!(samplers[0]["input"], samplers[1]["input"]);
        let time = samplers[0]["input"].as_u64().unwrap() as usize;
        assert_eq!(root["accessors"][time]["count"], 61);
        assert_eq!(root["accessors"][time]["min"], json!([0.0]));
        assert_eq!(root["accessors"][time]["max"], json!([2.0]));
        let time_offset = accessor_offset(&root, time);
        assert_eq!(f32_at(bin, time_offset), 0.0);
        assert_eq!(f32_at(bin, time_offset + 4), 1.0 / 30.0);
        assert_eq!(f32_at(bin, time_offset + 60 * 4), 2.0);
        let rotation = accessor_offset(&root, samplers[0]["output"].as_u64().unwrap() as usize);
        assert_eq!(
            [
                f32_at(bin, rotation),
                f32_at(bin, rotation + 4),
                f32_at(bin, rotation + 8),
                f32_at(bin, rotation + 12)
            ],
            [0.0, 0.0, 0.0, 1.0]
        );
        let translation = accessor_offset(&root, samplers[1]["output"].as_u64().unwrap() as usize);
        assert_eq!(
            [
                f32_at(bin, translation),
                f32_at(bin, translation + 4),
                f32_at(bin, translation + 8)
            ],
            [4.0, 5.0, 6.0]
        );
        for view in root["bufferViews"].as_array().unwrap() {
            assert_eq!(view["byteOffset"].as_u64().unwrap() % 4, 0);
        }
    }

    #[test]
    fn static_recipe_and_partial_track_are_supported() {
        let recipe = json!({"version":1});
        let bytes = animated("静态", &[triangle()], &[], &recipe).unwrap();
        let (root, _) = decoded(&bytes);
        assert_eq!(root["asset"]["extras"]["gamegenRecipe"], recipe);
        assert!(root.get("animations").is_none());
        let track = super::super::Track {
            part: 0,
            center: [0.0; 3],
            rotations: Vec::new(),
            translations: vec![[0.0; 3]; 61],
        };
        let bytes = animated("平移", &[triangle()], &[track], &recipe).unwrap();
        let (root, _) = decoded(&bytes);
        assert_eq!(
            root["animations"][0]["channels"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            root["animations"][0]["channels"][0]["target"]["path"],
            "translation"
        );
    }

    #[test]
    fn rejects_invalid_animation_tracks() {
        let valid = super::super::Track {
            part: 0,
            center: [0.0; 3],
            rotations: vec![[0.0, 0.0, 0.0, 1.0]; 61],
            translations: Vec::new(),
        };
        let parts = [triangle()];
        let recipe = json!({});
        assert!(animated("x", &parts, &[valid.clone(), valid.clone()], &recipe).is_err());
        let mut track = valid.clone();
        track.part = 1;
        assert!(animated("x", &parts, &[track], &recipe).is_err());
        let mut track = valid.clone();
        track.rotations.pop();
        assert!(animated("x", &parts, &[track], &recipe).is_err());
        let mut track = valid.clone();
        track.rotations[0] = [0.0; 4];
        assert!(animated("x", &parts, &[track], &recipe).is_err());
        let mut track = valid.clone();
        track.center[0] = f32::INFINITY;
        assert!(animated("x", &parts, &[track], &recipe).is_err());
        let mut track = valid.clone();
        track.translations = vec![[0.0, f32::NAN, 0.0]; 61];
        assert!(animated("x", &parts, &[track], &recipe).is_err());
        let mut track = valid;
        track.rotations.clear();
        assert!(animated("x", &parts, &[track], &recipe).is_err());
    }
}
