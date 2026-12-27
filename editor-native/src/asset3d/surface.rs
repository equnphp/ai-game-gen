//! 有界 GLB 静态表面接收器；不解释贴图、动画、压缩或节点变换。
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use std::fmt;

const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_JSON: usize = 4 * 1024 * 1024;
const MAX_PRIMITIVES: usize = 256;
const MAX_VERTICES: usize = 1_000_000;
const MAX_INDICES: usize = 3_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Invalid,
    Unsupported,
    Limit,
}
type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Material {
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Primitive {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
    pub material: Material,
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Quality {
    pub primitives: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub min_triangle_area: f64,
}
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Surface {
    pub primitives: Vec<Primitive>,
    pub quality: Quality,
    pub source_sha256: String,
}

// 普通 Value 解析会覆盖重复键；严格解析防止不同消费者解释不一致。
struct Strict(Value);
impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Strict;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("JSON without duplicate keys")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Bool(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Number(v.into())))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Number(v.into())))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Number(
                    Number::from_f64(v).ok_or_else(|| E::custom("nonfinite"))?,
                )))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::String(v.into())))
            }
            fn visit_string<E: serde::de::Error>(
                self,
                v: String,
            ) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::String(v)))
            }
            fn visit_unit<E: serde::de::Error>(self) -> std::result::Result<Strict, E> {
                Ok(Strict(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(
                self,
                mut s: A,
            ) -> std::result::Result<Strict, A::Error> {
                let mut v = Vec::new();
                while let Some(Strict(x)) = s.next_element()? {
                    v.push(x);
                }
                Ok(Strict(Value::Array(v)))
            }
            fn visit_map<A: MapAccess<'de>>(
                self,
                mut s: A,
            ) -> std::result::Result<Strict, A::Error> {
                let mut v = Map::new();
                while let Some((k, Strict(x))) = s.next_entry::<String, Strict>()? {
                    if v.insert(k, x).is_some() {
                        return Err(serde::de::Error::custom("duplicate key"));
                    }
                }
                Ok(Strict(Value::Object(v)))
            }
        }
        d.deserialize_any(V)
    }
}
fn object(v: &Value) -> Result<&Map<String, Value>> {
    v.as_object().ok_or(Error::Invalid)
}
fn array<'a>(v: &'a Value, key: &str) -> Result<&'a [Value]> {
    v.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .ok_or(Error::Invalid)
}
fn idx(v: &Value) -> Result<usize> {
    usize::try_from(v.as_u64().ok_or(Error::Invalid)?).map_err(|_| Error::Limit)
}
fn opt_idx(v: &Value, key: &str, default: usize) -> Result<usize> {
    v.get(key).map(idx).unwrap_or(Ok(default))
}
fn word(b: &[u8], n: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(n..n.checked_add(4).ok_or(Error::Invalid)?)
            .ok_or(Error::Invalid)?
            .try_into()
            .map_err(|_| Error::Invalid)?,
    ))
}
fn keys(v: &Value, allowed: &[&str]) -> Result<()> {
    if object(v)?.keys().any(|k| !allowed.contains(&k.as_str())) {
        return Err(Error::Unsupported);
    }
    Ok(())
}
fn extensions(v: &Value) -> Result<()> {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if matches!(
                    k.as_str(),
                    "extensions" | "extensionsUsed" | "extensionsRequired"
                ) && !x.as_object().is_some_and(|o| o.is_empty())
                    && !x.as_array().is_some_and(|a| a.is_empty())
                {
                    return Err(Error::Unsupported);
                }
                extensions(x)?;
            }
        }
        Value::Array(a) => {
            for x in a {
                extensions(x)?;
            }
        }
        _ => (),
    }
    Ok(())
}

struct Access<'a> {
    bytes: &'a [u8],
    count: usize,
    stride: usize,
    component: usize,
}
fn access<'a>(
    root: &Value,
    bin: &'a [u8],
    index: usize,
    kind: &str,
    allowed: &[usize],
) -> Result<Access<'a>> {
    let a = array(root, "accessors")?.get(index).ok_or(Error::Invalid)?;
    keys(
        a,
        &[
            "bufferView",
            "byteOffset",
            "componentType",
            "count",
            "type",
            "min",
            "max",
            "name",
            "normalized",
            "extras",
        ],
    )?;
    if a.get("normalized")
        .is_some_and(|x| x != &Value::Bool(false))
    {
        return Err(Error::Unsupported);
    }
    if a.get("type").and_then(Value::as_str) != Some(kind) {
        return Err(Error::Invalid);
    }
    let component = idx(a.get("componentType").ok_or(Error::Invalid)?)?;
    if !allowed.contains(&component) {
        return Err(Error::Unsupported);
    }
    let width = match component {
        5123 => 2,
        5125 | 5126 => 4,
        _ => return Err(Error::Unsupported),
    };
    let elements = if kind == "VEC3" { 3 } else { 1 };
    let element = width * elements;
    let count = idx(a.get("count").ok_or(Error::Invalid)?)?;
    if count == 0 {
        return Err(Error::Invalid);
    }
    if count
        > if kind == "VEC3" {
            MAX_VERTICES
        } else {
            MAX_INDICES
        }
    {
        return Err(Error::Limit);
    }
    let view = array(root, "bufferViews")?
        .get(idx(a.get("bufferView").ok_or(Error::Invalid)?)?)
        .ok_or(Error::Invalid)?;
    keys(
        view,
        &[
            "buffer",
            "byteOffset",
            "byteLength",
            "byteStride",
            "target",
            "name",
            "extras",
        ],
    )?;
    if idx(view.get("buffer").ok_or(Error::Invalid)?)? != 0 {
        return Err(Error::Unsupported);
    }
    let view_start = opt_idx(view, "byteOffset", 0)?;
    let view_len = idx(view.get("byteLength").ok_or(Error::Invalid)?)?;
    let view_end = view_start.checked_add(view_len).ok_or(Error::Invalid)?;
    if view_end > bin.len() {
        return Err(Error::Invalid);
    }
    let offset = opt_idx(a, "byteOffset", 0)?;
    let stride = opt_idx(view, "byteStride", element)?;
    if stride < element
        || stride > 252
        || stride % width != 0
        || offset % width != 0
        || view_start % width != 0
    {
        return Err(Error::Invalid);
    }
    if kind == "SCALAR" && view.get("byteStride").is_some() {
        return Err(Error::Unsupported);
    }
    let needed = (count - 1)
        .checked_mul(stride)
        .and_then(|x| x.checked_add(element))
        .and_then(|x| x.checked_add(offset))
        .ok_or(Error::Invalid)?;
    if needed > view_len {
        return Err(Error::Invalid);
    }
    Ok(Access {
        bytes: bin
            .get(view_start + offset..view_start + needed)
            .ok_or(Error::Invalid)?,
        count,
        stride,
        component,
    })
}

fn vec3(a: &Access<'_>) -> Result<Vec<[f32; 3]>> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(a.count)
        .map_err(|_| Error::Limit)?;
    for i in 0..a.count {
        let start = i * a.stride;
        let v = std::array::from_fn(|j| {
            f32::from_le_bytes(
                a.bytes[start + j * 4..start + j * 4 + 4]
                    .try_into()
                    .unwrap_or([0; 4]),
            )
        });
        if v.iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid);
        }
        result.push(v);
    }
    Ok(result)
}
fn extrema(root: &Value, accessor: usize, vectors: &[[f32; 3]], required: bool) -> Result<()> {
    let a = array(root, "accessors")?
        .get(accessor)
        .ok_or(Error::Invalid)?;
    for (key, is_min) in [("min", true), ("max", false)] {
        let Some(declared) = a.get(key) else {
            if required {
                return Err(Error::Invalid);
            } else {
                continue;
            }
        };
        let declared = declared.as_array().ok_or(Error::Invalid)?;
        if declared.len() != 3 {
            return Err(Error::Invalid);
        }
        for k in 0..3 {
            let measured = vectors.iter().map(|v| v[k]).fold(
                if is_min {
                    f32::INFINITY
                } else {
                    f32::NEG_INFINITY
                },
                |x, y| if is_min { x.min(y) } else { x.max(y) },
            );
            let raw = declared[k].as_f64().ok_or(Error::Invalid)?;
            if !raw.is_finite() || raw as f32 != measured {
                return Err(Error::Invalid);
            }
        }
    }
    Ok(())
}
fn unit(v: &Value) -> Result<f32> {
    let f = v.as_f64().ok_or(Error::Invalid)?;
    if !f.is_finite() || !(0.0..=1.0).contains(&f) {
        return Err(Error::Invalid);
    }
    Ok(f as f32)
}
fn material(root: &Value, id: Option<usize>) -> Result<Material> {
    let mut m = Material {
        base_color: [1.; 4],
        metallic: 1.,
        roughness: 1.,
    };
    let Some(id) = id else { return Ok(m) };
    let raw = array(root, "materials")?.get(id).ok_or(Error::Invalid)?;
    keys(
        raw,
        &[
            "name",
            "pbrMetallicRoughness",
            "doubleSided",
            "alphaMode",
            "alphaCutoff",
            "emissiveFactor",
            "extras",
        ],
    )?;
    if raw
        .get("doubleSided")
        .is_some_and(|x| x != &Value::Bool(false))
        || raw
            .get("alphaMode")
            .is_some_and(|x| x.as_str() != Some("OPAQUE"))
        || raw.get("alphaCutoff").is_some()
    {
        return Err(Error::Unsupported);
    }
    if let Some(e) = raw.get("emissiveFactor") {
        let a = e.as_array().ok_or(Error::Invalid)?;
        if a.len() != 3 || a.iter().any(|x| x.as_f64() != Some(0.)) {
            return Err(Error::Unsupported);
        }
    }
    if let Some(p) = raw.get("pbrMetallicRoughness") {
        keys(p, &["baseColorFactor", "metallicFactor", "roughnessFactor"])?;
        if let Some(c) = p.get("baseColorFactor") {
            let a = c.as_array().ok_or(Error::Invalid)?;
            if a.len() != 4 {
                return Err(Error::Invalid);
            }
            for i in 0..4 {
                m.base_color[i] = unit(&a[i])?;
            }
        }
        if let Some(x) = p.get("metallicFactor") {
            m.metallic = unit(x)?;
        }
        if let Some(x) = p.get("roughnessFactor") {
            m.roughness = unit(x)?;
        }
    }
    Ok(m)
}

/// 接受单 mesh 的三角形静态 GLB；遇到无法表达的内容拒绝，绝不丢弃语义。
pub(crate) fn decode(bytes: &[u8]) -> Result<Surface> {
    if bytes.len() > MAX_FILE {
        return Err(Error::Limit);
    }
    if bytes.get(..4) != Some(b"glTF")
        || word(bytes, 4)? != 2
        || word(bytes, 8)? as usize != bytes.len()
        || bytes.get(16..20) != Some(b"JSON")
    {
        return Err(Error::Invalid);
    }
    let json_len = word(bytes, 12)? as usize;
    if json_len == 0 || json_len > MAX_JSON {
        return Err(Error::Limit);
    }
    if json_len % 4 != 0 {
        return Err(Error::Invalid);
    }
    let end = 20usize.checked_add(json_len).ok_or(Error::Invalid)?;
    let begin = end.checked_add(8).ok_or(Error::Invalid)?;
    if bytes.get(end + 4..begin) != Some(b"BIN\0") {
        return Err(Error::Invalid);
    }
    let bin_len = word(bytes, end)? as usize;
    if bin_len % 4 != 0 || begin.checked_add(bin_len) != Some(bytes.len()) {
        return Err(Error::Invalid);
    }
    let mut parser =
        serde_json::Deserializer::from_slice(bytes.get(20..end).ok_or(Error::Invalid)?);
    let root = Strict::deserialize(&mut parser)
        .map_err(|_| Error::Invalid)?
        .0;
    parser.end().map_err(|_| Error::Invalid)?;
    extensions(&root)?;
    keys(
        &root,
        &[
            "asset",
            "scene",
            "scenes",
            "nodes",
            "meshes",
            "materials",
            "buffers",
            "bufferViews",
            "accessors",
            "extras",
        ],
    )?;
    let asset = root.get("asset").ok_or(Error::Invalid)?;
    keys(
        asset,
        &["version", "minVersion", "generator", "copyright", "extras"],
    )?;
    if asset.get("version").and_then(Value::as_str) != Some("2.0")
        || asset
            .get("minVersion")
            .is_some_and(|v| v.as_str() != Some("2.0"))
    {
        return Err(Error::Unsupported);
    }
    let buffers = array(&root, "buffers")?;
    if buffers.len() != 1 {
        return Err(Error::Unsupported);
    }
    keys(&buffers[0], &["byteLength", "name", "extras"])?;
    let actual = idx(buffers[0].get("byteLength").ok_or(Error::Invalid)?)?;
    if actual > bin_len || bin_len - actual > 3 || bytes[begin + actual..].iter().any(|&v| v != 0) {
        return Err(Error::Invalid);
    }
    let bin = bytes.get(begin..begin + actual).ok_or(Error::Invalid)?;
    let scenes = array(&root, "scenes")?;
    let nodes = array(&root, "nodes")?;
    let meshes = array(&root, "meshes")?;
    if scenes.len() != 1
        || nodes.len() != 1
        || meshes.len() != 1
        || opt_idx(&root, "scene", 0)? != 0
    {
        return Err(Error::Unsupported);
    }
    keys(&scenes[0], &["name", "nodes", "extras"])?;
    let scene_nodes = array(&scenes[0], "nodes")?;
    if scene_nodes.len() != 1 || idx(&scene_nodes[0])? != 0 {
        return Err(Error::Unsupported);
    }
    keys(&nodes[0], &["name", "mesh", "extras"])?;
    if idx(nodes[0].get("mesh").ok_or(Error::Invalid)?)? != 0 {
        return Err(Error::Invalid);
    }
    keys(&meshes[0], &["name", "primitives", "extras"])?;
    let primitives = array(&meshes[0], "primitives")?;
    if primitives.is_empty() {
        return Err(Error::Invalid);
    }
    if primitives.len() > MAX_PRIMITIVES {
        return Err(Error::Limit);
    }
    let mut result = Vec::new();
    result
        .try_reserve_exact(primitives.len())
        .map_err(|_| Error::Limit)?;
    let mut quality = Quality {
        primitives: primitives.len(),
        vertices: 0,
        triangles: 0,
        bounds_min: [f32::INFINITY; 3],
        bounds_max: [f32::NEG_INFINITY; 3],
        min_triangle_area: f64::INFINITY,
    };
    for p in primitives {
        keys(p, &["attributes", "indices", "material", "mode", "extras"])?;
        if opt_idx(p, "mode", 4)? != 4 {
            return Err(Error::Unsupported);
        }
        let attributes = p.get("attributes").ok_or(Error::Invalid)?;
        keys(attributes, &["POSITION", "NORMAL"])?;
        let pos_id = idx(attributes.get("POSITION").ok_or(Error::Invalid)?)?;
        let norm_id = idx(attributes.get("NORMAL").ok_or(Error::Invalid)?)?;
        let pos = access(&root, bin, pos_id, "VEC3", &[5126])?;
        let norm = access(&root, bin, norm_id, "VEC3", &[5126])?;
        let ind = access(
            &root,
            bin,
            idx(p.get("indices").ok_or(Error::Invalid)?)?,
            "SCALAR",
            &[5123, 5125],
        )?;
        if pos.count != norm.count || ind.count % 3 != 0 {
            return Err(Error::Invalid);
        }
        quality.vertices = quality
            .vertices
            .checked_add(pos.count)
            .ok_or(Error::Limit)?;
        quality.triangles = quality
            .triangles
            .checked_add(ind.count / 3)
            .ok_or(Error::Limit)?;
        if quality.vertices > MAX_VERTICES || quality.triangles > MAX_INDICES / 3 {
            return Err(Error::Limit);
        }
        let positions = vec3(&pos)?;
        let normals = vec3(&norm)?;
        extrema(&root, pos_id, &positions, true)?;
        extrema(&root, norm_id, &normals, false)?;
        for (v, n) in positions.iter().zip(&normals) {
            let len = n.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>();
            if !len.is_finite() || (len - 1.).abs() > 0.01 {
                return Err(Error::Invalid);
            }
            for k in 0..3 {
                quality.bounds_min[k] = quality.bounds_min[k].min(v[k]);
                quality.bounds_max[k] = quality.bounds_max[k].max(v[k]);
            }
        }
        let mut indices = Vec::new();
        indices
            .try_reserve_exact(ind.count)
            .map_err(|_| Error::Limit)?;
        for i in 0..ind.count {
            let at = i * ind.stride;
            let x = if ind.component == 5123 {
                u16::from_le_bytes(
                    ind.bytes[at..at + 2]
                        .try_into()
                        .map_err(|_| Error::Invalid)?,
                ) as u32
            } else {
                u32::from_le_bytes(
                    ind.bytes[at..at + 4]
                        .try_into()
                        .map_err(|_| Error::Invalid)?,
                )
            };
            if x as usize >= positions.len() {
                return Err(Error::Invalid);
            }
            indices.push(x);
        }
        for tri in indices.chunks_exact(3) {
            let a = positions[tri[0] as usize];
            let b = positions[tri[1] as usize];
            let c = positions[tri[2] as usize];
            let u = std::array::from_fn::<_, 3, _>(|i| f64::from(b[i]) - f64::from(a[i]));
            let v = std::array::from_fn::<_, 3, _>(|i| f64::from(c[i]) - f64::from(a[i]));
            let cross = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let area = cross.iter().map(|x| x * x).sum::<f64>().sqrt() / 2.;
            if !area.is_finite() || area == 0. {
                return Err(Error::Invalid);
            }
            quality.min_triangle_area = quality.min_triangle_area.min(area);
        }
        let mat = material(&root, p.get("material").map(idx).transpose()?)?;
        result.push(Primitive {
            positions,
            normals,
            indices,
            material: mat,
        });
    }
    Ok(Surface {
        primitives: result,
        quality,
        source_sha256: format!("sha256:{:x}", Sha256::digest(bytes)),
    })
}

#[cfg(test)]
#[path = "surface_tests.rs"]
mod tests;
