//! 仅解码本配方编码器的固定 GLB 结构；不作为通用第三方导入器。
use super::{Form, Material, Mesh, Model, Part, Track, glb, motion};
use crate::core_host::wire;
use serde_json::Value;

const INVALID: &str = "MODEL_GLB_LAYOUT";
const MISMATCH: &str = "MODEL_CONTENT_MISMATCH";
const LIMIT: &str = "MODEL_GLB_LIMIT";
const MAX_FILE: usize = 4 * 1024 * 1024;
const MAX_JSON: usize = 256 * 1024;
const EPSILON: f64 = 0.00001;
const FRAMES: usize = 61;

fn word(bytes: &[u8], offset: usize) -> Result<u32, &'static str> {
    let end = offset.checked_add(4).ok_or(INVALID)?;
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..end)
            .ok_or(INVALID)?
            .try_into()
            .map_err(|_| INVALID)?,
    ))
}

fn chunks(bytes: &[u8]) -> Result<(Value, &[u8]), &'static str> {
    if bytes.len() > MAX_FILE {
        return Err(LIMIT);
    }
    if bytes.get(..4) != Some(&b"glTF"[..])
        || word(bytes, 4)? != 2
        || usize::try_from(word(bytes, 8)?).map_err(|_| INVALID)? != bytes.len()
        || bytes.get(16..20) != Some(&b"JSON"[..])
    {
        return Err(INVALID);
    }
    let json_len = usize::try_from(word(bytes, 12)?).map_err(|_| INVALID)?;
    if json_len == 0 || json_len > MAX_JSON || json_len % 4 != 0 {
        return Err(INVALID);
    }
    let json_end = 20usize.checked_add(json_len).ok_or(INVALID)?;
    let bin_start = json_end.checked_add(8).ok_or(INVALID)?;
    if bytes.get(json_end.checked_add(4).ok_or(INVALID)?..bin_start) != Some(&b"BIN\0"[..]) {
        return Err(INVALID);
    }
    let bin_len = usize::try_from(word(bytes, json_end)?).map_err(|_| INVALID)?;
    if bin_len % 4 != 0 || bin_start.checked_add(bin_len) != Some(bytes.len()) {
        return Err(INVALID);
    }
    // 现有严格解析器拒绝重复键、NUL 和超深 JSON，避免同一 GLB 被不同读取器解释成不同结构。
    let root =
        wire::parse(bytes.get(20..json_end).ok_or(INVALID)?, MAX_JSON).map_err(|_| INVALID)?;
    Ok((root, bytes.get(bin_start..).ok_or(INVALID)?))
}

fn same_json(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, value)| b.get(key).is_some_and(|other| same_json(value, other)))
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same_json(x, y))
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() => {
            matches!((a.as_f64(), b.as_f64()), (Some(x), Some(y)) if x.is_finite() && y.is_finite() && (x-y).abs() <= EPSILON)
        }
        // 数组长度、索引、偏移等整数绝不能用浮点容差放宽。
        (Value::Number(a), Value::Number(b)) => a == b,
        _ => expected == actual,
    }
}

fn index(value: &Value) -> Result<usize, &'static str> {
    usize::try_from(value.as_u64().ok_or(INVALID)?).map_err(|_| INVALID)
}

fn array<'a>(value: &'a Value, key: &str) -> Result<&'a [Value], &'static str> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or(INVALID)
}

fn view<'a>(
    root: &Value,
    bin: &'a [u8],
    accessor: usize,
    components: usize,
) -> Result<(&'a [u8], usize), &'static str> {
    let a = array(root, "accessors")?.get(accessor).ok_or(INVALID)?;
    let count = index(a.get("count").ok_or(INVALID)?)?;
    let bytes = count
        .checked_mul(components)
        .and_then(|n| n.checked_mul(4))
        .ok_or(INVALID)?;
    let view_id = index(a.get("bufferView").ok_or(INVALID)?)?;
    let b = array(root, "bufferViews")?.get(view_id).ok_or(INVALID)?;
    let offset = index(b.get("byteOffset").ok_or(INVALID)?)?;
    let length = index(b.get("byteLength").ok_or(INVALID)?)?;
    if bytes != length || offset % 4 != 0 {
        return Err(INVALID);
    }
    let end = offset.checked_add(length).ok_or(INVALID)?;
    Ok((bin.get(offset..end).ok_or(INVALID)?, count))
}

fn f32_at(bytes: &[u8], offset: usize) -> Result<f32, &'static str> {
    let value = f32::from_bits(word(bytes, offset)?);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(INVALID)
    }
}

fn floats<const N: usize>(bytes: &[u8], count: usize) -> Result<Vec<[f32; N]>, &'static str> {
    let mut out = Vec::new();
    out.try_reserve_exact(count).map_err(|_| LIMIT)?;
    for row in 0..count {
        let mut value = [0.; N];
        for (axis, component) in value.iter_mut().enumerate() {
            let offset = row
                .checked_mul(N)
                .and_then(|x| x.checked_add(axis))
                .and_then(|x| x.checked_mul(4))
                .ok_or(INVALID)?;
            *component = f32_at(bytes, offset)?;
        }
        out.push(value);
    }
    Ok(out)
}

fn component(value: &Value) -> Result<f32, &'static str> {
    let number = value.as_f64().ok_or(INVALID)?;
    let result = number as f32;
    if !number.is_finite() || !result.is_finite() {
        return Err(INVALID);
    }
    Ok(result)
}

fn vector<const N: usize>(value: &Value) -> Result<[f32; N], &'static str> {
    let values = value.as_array().ok_or(INVALID)?;
    if values.len() != N {
        return Err(INVALID);
    }
    let mut out = [0.; N];
    for (result, value) in out.iter_mut().zip(values) {
        *result = component(value)?;
    }
    Ok(out)
}

fn close(a: f32, b: f32) -> bool {
    a.is_finite() && b.is_finite() && (f64::from(a) - f64::from(b)).abs() <= EPSILON
}

fn compare_binary(
    root: &Value,
    expected: &[u8],
    actual: &[u8],
    parts: usize,
) -> Result<(), &'static str> {
    if expected.len() != actual.len() || expected.len() % 4 != 0 {
        return Err(MISMATCH);
    }
    let views = array(root, "bufferViews")?;
    let mut ranges = Vec::new();
    ranges.try_reserve_exact(parts).map_err(|_| LIMIT)?;
    for i in 0..parts {
        let id = i
            .checked_mul(3)
            .and_then(|n| n.checked_add(2))
            .ok_or(INVALID)?;
        let v = views.get(id).ok_or(INVALID)?;
        let start = index(v.get("byteOffset").ok_or(INVALID)?)?;
        let end = start
            .checked_add(index(v.get("byteLength").ok_or(INVALID)?)?)
            .ok_or(INVALID)?;
        if start % 4 != 0
            || end > expected.len()
            || end % 4 != 0
            || ranges
                .last()
                .is_some_and(|&(_, previous_end)| start < previous_end)
        {
            return Err(INVALID);
        }
        ranges.push((start, end));
    }
    let mut current = 0;
    for offset in (0..expected.len()).step_by(4) {
        while current < ranges.len() && offset >= ranges[current].1 {
            current += 1;
        }
        if current < ranges.len() && offset >= ranges[current].0 {
            if word(expected, offset)? != word(actual, offset)? {
                return Err(MISMATCH);
            }
        } else if !close(f32_at(expected, offset)?, f32_at(actual, offset)?) {
            return Err(MISMATCH);
        }
    }
    Ok(())
}

/// 在所有结构和分量通过后一次替换，失败时保持原模型和轨道不变。
pub(super) fn decode(model: &mut Model) -> Result<(), &'static str> {
    let (root, bin) = chunks(&model.glb)?;
    // 重新从原配方构造比较基线，不能信任调用前 model.parts 中的临时预览数据。
    let expected_parts = model
        .recipe
        .parts
        .iter()
        .map(Form::build)
        .collect::<Result<Vec<_>, _>>()?;
    let expected_tracks = motion::tracks(&model.recipe)?;
    let recipe = serde_json::to_value(&model.recipe).map_err(|_| INVALID)?;
    let expected_glb = glb::animated(
        &model.recipe.name,
        &expected_parts,
        &expected_tracks,
        &recipe,
    )?;
    let (expected_root, expected_bin) = chunks(&expected_glb)?;
    if !same_json(&expected_root, &root) {
        return Err(MISMATCH);
    }
    compare_binary(&expected_root, expected_bin, bin, expected_parts.len())?;
    let nodes = array(&root, "nodes")?;
    let materials = array(&root, "materials")?;
    let mut parts = Vec::new();
    parts
        .try_reserve_exact(expected_parts.len())
        .map_err(|_| LIMIT)?;
    let mut triangles = 0usize;
    for (i, expected) in expected_parts.iter().enumerate() {
        let base = i.checked_mul(3).ok_or(INVALID)?;
        let (positions_bytes, count) = view(&root, bin, base, 3)?;
        let (normals_bytes, normal_count) = view(&root, bin, base + 1, 3)?;
        let (indices_bytes, index_count) = view(&root, bin, base + 2, 1)?;
        if count != expected.mesh.positions.len()
            || normal_count != count
            || index_count != expected.mesh.indices.len()
            || index_count % 3 != 0
        {
            return Err(MISMATCH);
        }
        let mut positions = floats::<3>(positions_bytes, count)?;
        let normals = floats::<3>(normals_bytes, count)?;
        let node = nodes.get(i).ok_or(INVALID)?;
        let center = node
            .get("translation")
            .map(vector::<3>)
            .transpose()?
            .unwrap_or([0.; 3]);
        let accessor = array(&root, "accessors")?.get(base).ok_or(INVALID)?;
        let declared_min = vector::<3>(accessor.get("min").ok_or(INVALID)?)?;
        let declared_max = vector::<3>(accessor.get("max").ok_or(INVALID)?)?;
        let mut low = [f32::INFINITY; 3];
        let mut high = [f32::NEG_INFINITY; 3];
        for (point, original) in positions.iter_mut().zip(&expected.mesh.positions) {
            for axis in 0..3 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
                point[axis] += center[axis];
                if !close(point[axis], original[axis]) {
                    return Err(MISMATCH);
                }
            }
        }
        if (0..3).any(|axis| {
            !close(low[axis], declared_min[axis]) || !close(high[axis], declared_max[axis])
        }) {
            return Err(MISMATCH);
        }
        let mut indices = Vec::new();
        indices.try_reserve_exact(index_count).map_err(|_| LIMIT)?;
        for offset in (0..indices_bytes.len()).step_by(4) {
            let value = word(indices_bytes, offset)?;
            if value as usize >= count {
                return Err(INVALID);
            }
            indices.push(value);
        }
        let material = materials.get(i).ok_or(INVALID)?;
        let pbr = material.get("pbrMetallicRoughness").ok_or(INVALID)?;
        let rgba = vector::<4>(pbr.get("baseColorFactor").ok_or(INVALID)?)?;
        let emission = vector::<3>(material.get("emissiveFactor").ok_or(INVALID)?)?;
        let metallic = component(pbr.get("metallicFactor").ok_or(INVALID)?)?;
        let roughness = component(pbr.get("roughnessFactor").ok_or(INVALID)?)?;
        if rgba
            .iter()
            .chain(emission.iter())
            .chain([&metallic, &roughness])
            .any(|x| !(0. ..=1.).contains(x))
            || !close(rgba[3], 1.)
        {
            return Err(INVALID);
        }
        let mesh = Mesh {
            positions,
            normals,
            indices,
        };
        super::check_mesh(&mesh)?;
        triangles = triangles.checked_add(index_count / 3).ok_or(LIMIT)?;
        parts.push(Part {
            mesh,
            material: Material {
                color: [rgba[0], rgba[1], rgba[2]],
                metallic,
                roughness,
                emission,
            },
        });
    }
    if triangles != model.triangles {
        return Err(MISMATCH);
    }

    let mut tracks = Vec::new();
    tracks
        .try_reserve_exact(expected_tracks.len())
        .map_err(|_| LIMIT)?;
    if !expected_tracks.is_empty() {
        let animations = array(&root, "animations")?;
        let animation = animations.first().ok_or(INVALID)?;
        let samplers = array(animation, "samplers")?;
        let channels = array(animation, "channels")?;
        let mut channel_index = 0;
        for expected in &expected_tracks {
            let node = nodes.get(expected.part).ok_or(INVALID)?;
            let center = vector::<3>(node.get("translation").ok_or(INVALID)?)?;
            let mut track = Track {
                part: expected.part,
                center,
                ..Default::default()
            };
            for (path, present) in [
                ("rotation", !expected.rotations.is_empty()),
                ("translation", !expected.translations.is_empty()),
            ] {
                if !present {
                    continue;
                }
                let channel = channels.get(channel_index).ok_or(INVALID)?;
                let sampler_id = index(channel.get("sampler").ok_or(INVALID)?)?;
                let sampler = samplers.get(sampler_id).ok_or(INVALID)?;
                let (times, count) =
                    view(&root, bin, index(sampler.get("input").ok_or(INVALID)?)?, 1)?;
                if count != FRAMES {
                    return Err(INVALID);
                }
                let mut previous = None;
                for frame in 0..FRAMES {
                    let time = f32_at(times, frame * 4)?;
                    if time < 0.
                        || previous.is_some_and(|p| time <= p)
                        || !close(time, frame as f32 / 30.)
                    {
                        return Err(MISMATCH);
                    }
                    previous = Some(time);
                }
                let output = index(sampler.get("output").ok_or(INVALID)?)?;
                if path == "rotation" {
                    let (data, count) = view(&root, bin, output, 4)?;
                    if count != FRAMES {
                        return Err(INVALID);
                    }
                    track.rotations = floats::<4>(data, count)?;
                    if track
                        .rotations
                        .iter()
                        .zip(&expected.rotations)
                        .any(|(a, b)| a.iter().zip(b).any(|(&x, &y)| !close(x, y)))
                    {
                        return Err(MISMATCH);
                    }
                } else {
                    let (data, count) = view(&root, bin, output, 3)?;
                    if count != FRAMES {
                        return Err(INVALID);
                    }
                    track.translations = floats::<3>(data, count)?;
                    if track
                        .translations
                        .iter()
                        .zip(&expected.translations)
                        .any(|(a, b)| a.iter().zip(b).any(|(&x, &y)| !close(x, y)))
                    {
                        return Err(MISMATCH);
                    }
                }
                channel_index += 1;
            }
            tracks.push(track);
        }
        if channel_index != channels.len() || channel_index != samplers.len() {
            return Err(INVALID);
        }
    }
    model.parts = parts;
    model.tracks = tracks;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture(animated: bool) -> Model {
        let fx = if animated {
            json!([["spin", 0, 1], ["bob", 1, 2]])
        } else {
            json!([])
        };
        super::super::compile(
            &json!({"name":"Decode",
            "parts":[["box","23499a",12,4,-3,50,60,70,"metal",0,18,0],
                     ["ball","ff8020",0,35,0,20,20,20,"glow",0,0,0]],
            "fx":fx})
            .to_string(),
        )
        .unwrap()
    }

    fn rewrite(model: &mut Model, edit: impl FnOnce(&mut Value, &mut Vec<u8>)) {
        let (mut root, bin) = chunks(&model.glb).unwrap();
        let mut bin = bin.to_vec();
        edit(&mut root, &mut bin);
        let mut json = serde_json::to_vec(&root).unwrap();
        while json.len() % 4 != 0 {
            json.push(b' ');
        }
        let total = 28 + json.len() + bin.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"glTF");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&(total as u32).to_le_bytes());
        bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"JSON");
        bytes.extend_from_slice(&json);
        bytes.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        bytes.extend_from_slice(b"BIN\0");
        bytes.extend_from_slice(&bin);
        model.glb = bytes;
    }

    fn data_offset(root: &Value, accessor: usize) -> usize {
        let view = root["accessors"][accessor]["bufferView"].as_u64().unwrap() as usize;
        root["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize
    }

    #[test]
    fn decodes_static_and_animated_parts_from_actual_binary() {
        for animated in [false, true] {
            let mut model = fixture(animated);
            let original = model.parts[0].mesh.positions[0];
            let track_count = model.tracks.len();
            // 临时预览数据不是读取结果；解码后须由实际 GLB 重建。
            model.parts[0].mesh.positions[0] = [99.; 3];
            model.tracks.clear();
            decode(&mut model).unwrap();
            assert!(
                model.parts[0].mesh.positions[0]
                    .iter()
                    .zip(original)
                    .all(|(&a, b)| close(a, b))
            );
            assert_eq!(model.tracks.len(), track_count);
            assert!(
                model
                    .tracks
                    .iter()
                    .all(|t| t.rotations.len() == FRAMES || t.translations.len() == FRAMES)
            );
        }
    }

    #[test]
    fn decodes_permitted_small_binary_change_instead_of_reusing_recipe_mesh() {
        let mut model = fixture(true);
        let mut actual = 0.;
        rewrite(&mut model, |root, bin| {
            let offset = data_offset(root, 0);
            let value = f32_at(bin, offset).unwrap() + 0.000_002;
            bin[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            actual = value + root["nodes"][0]["translation"][0].as_f64().unwrap() as f32;
        });
        decode(&mut model).unwrap();
        assert_eq!(model.parts[0].mesh.positions[0][0], actual);
    }

    #[test]
    fn decodes_actual_pivot_and_animation_components() {
        let mut model = fixture(true);
        let mut center = 0.;
        let mut rotation = 0.;
        let mut translation = 0.;
        rewrite(&mut model, |root, bin| {
            center = root["nodes"][0]["translation"][0].as_f64().unwrap() as f32 + 0.000_002;
            root["nodes"][0]["translation"][0] = json!(center);
            let rotation_accessor = root["animations"][0]["samplers"][0]["output"]
                .as_u64()
                .unwrap() as usize;
            let ro = data_offset(root, rotation_accessor);
            rotation = f32_at(bin, ro).unwrap() + 0.000_002;
            bin[ro..ro + 4].copy_from_slice(&rotation.to_le_bytes());
            let translation_accessor = root["animations"][0]["samplers"][1]["output"]
                .as_u64()
                .unwrap() as usize;
            let tr = data_offset(root, translation_accessor);
            translation = f32_at(bin, tr).unwrap() + 0.000_002;
            bin[tr..tr + 4].copy_from_slice(&translation.to_le_bytes());
        });
        model.tracks.clear();
        decode(&mut model).unwrap();
        assert_eq!(model.tracks[0].center[0], center);
        assert_eq!(model.tracks[0].rotations[0][0], rotation);
        assert_eq!(model.tracks[1].translations[0][0], translation);
    }

    #[test]
    fn rejects_structure_indices_material_and_times_without_partial_publication() {
        for case in 0..5 {
            let mut model = fixture(true);
            let before = format!("{:?}|{:?}", model.parts, model.tracks);
            rewrite(&mut model, |root, bin| match case {
                0 => root["nodes"][0]["mesh"] = json!(1),
                1 => root["materials"][0]["pbrMetallicRoughness"]["metallicFactor"] = json!(0.01),
                2 => {
                    let offset = data_offset(root, 2);
                    bin[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
                }
                3 => {
                    let input = root["animations"][0]["samplers"][0]["input"]
                        .as_u64()
                        .unwrap() as usize;
                    let offset = data_offset(root, input);
                    bin[offset..offset + 4].copy_from_slice(&0.2_f32.to_le_bytes());
                }
                _ => {
                    let offset = data_offset(root, 1);
                    bin[offset..offset + 4].copy_from_slice(&f32::NAN.to_le_bytes());
                }
            });
            assert!(decode(&mut model).is_err());
            assert_eq!(format!("{:?}|{:?}", model.parts, model.tracks), before);
        }
    }

    #[test]
    fn rejects_truncated_chunks_and_wrong_animation_binding() {
        for length in [0, 11, 19, 27] {
            let mut model = fixture(true);
            model.glb.truncate(length);
            assert!(decode(&mut model).is_err());
        }
        let mut model = fixture(true);
        rewrite(&mut model, |root, _| {
            root["animations"][0]["channels"][0]["target"]["node"] = json!(1);
        });
        assert!(decode(&mut model).is_err());
    }
}
