use super::*;
use serde_json::json;

fn data() -> (Value, Vec<u8>) {
    let mut bin = Vec::new();
    for p in [[0_f32, 0., 0.], [1., 0., 0.], [0., 1., 0.]] {
        for x in p {
            bin.extend_from_slice(&x.to_le_bytes());
        }
    }
    for _ in 0..3 {
        for x in [0_f32, 0., 1.] {
            bin.extend_from_slice(&x.to_le_bytes());
        }
    }
    for x in [0_u16, 1, 2] {
        bin.extend_from_slice(&x.to_le_bytes());
    }
    bin.extend_from_slice(&[0, 0]);
    for x in [0_u32, 1, 2] {
        bin.extend_from_slice(&x.to_le_bytes());
    }
    let root = json!({
        "asset":{"version":"2.0"}, "scene":0,
        "scenes":[{"nodes":[0]}], "nodes":[{"mesh":0}],
        "meshes":[{"primitives":[
            {"attributes":{"POSITION":0,"NORMAL":1},"indices":2,"material":0},
            {"attributes":{"POSITION":0,"NORMAL":1},"indices":3,"material":0}
        ]}],
        "materials":[{"pbrMetallicRoughness":{"baseColorFactor":[0.2,0.3,0.4,1.0],"metallicFactor":0.6,"roughnessFactor":0.7}}],
        "buffers":[{"byteLength":92}],
        "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":36},{"buffer":0,"byteOffset":36,"byteLength":36},
            {"buffer":0,"byteOffset":72,"byteLength":6},{"buffer":0,"byteOffset":80,"byteLength":12}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]},
            {"bufferView":1,"componentType":5126,"count":3,"type":"VEC3"},
            {"bufferView":2,"componentType":5123,"count":3,"type":"SCALAR"},
            {"bufferView":3,"componentType":5125,"count":3,"type":"SCALAR"}]
    });
    (root, bin)
}
fn glb(root: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(root).unwrap();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let mut binary = bin.to_vec();
    while binary.len() % 4 != 0 {
        binary.push(0);
    }
    let len = 12 + 8 + json.len() + 8 + binary.len();
    let mut out = Vec::new();
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&(len as u32).to_le_bytes());
    out.extend_from_slice(&(json.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&json);
    out.extend_from_slice(&(binary.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&binary);
    out
}

#[test]
fn two_primitives_preserve_geometry_material_and_quality() {
    let (root, bin) = data();
    let bytes = glb(&root, &bin);
    let surface = decode(&bytes).unwrap();
    assert_eq!(surface.quality.primitives, 2);
    assert_eq!(surface.quality.vertices, 6);
    assert_eq!(surface.quality.triangles, 2);
    assert_eq!(surface.quality.bounds_min, [0., 0., 0.]);
    assert_eq!(surface.quality.bounds_max, [1., 1., 0.]);
    assert_eq!(surface.quality.min_triangle_area, 0.5);
    assert_eq!(surface.primitives[0].indices, [0, 1, 2]);
    assert_eq!(surface.primitives[1].indices, [0, 1, 2]);
    assert_eq!(
        surface.primitives[0].material.base_color,
        [0.2, 0.3, 0.4, 1.]
    );
    assert_eq!(
        surface.source_sha256,
        format!("sha256:{:x}", Sha256::digest(&bytes))
    );
    assert_eq!(surface, decode(&bytes).unwrap());
}

#[test]
fn reject_unsupported_content_instead_of_dropping_it() {
    let (root, bin) = data();
    let mut cases = Vec::new();
    let mut x = root.clone();
    x["nodes"][0]["translation"] = json!([1, 0, 0]);
    cases.push(x);
    let mut x = root.clone();
    x["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index":0});
    cases.push(x);
    let mut x = root.clone();
    x["buffers"][0]["uri"] = json!("file.bin");
    cases.push(x);
    let mut x = root.clone();
    x["extensionsUsed"] = json!(["KHR_draco_mesh_compression"]);
    cases.push(x);
    let mut x = root.clone();
    x["meshes"][0]["primitives"][0]["attributes"]["TEXCOORD_0"] = json!(0);
    cases.push(x);
    for x in cases {
        assert_eq!(decode(&glb(&x, &bin)).unwrap_err(), Error::Unsupported);
    }
}

#[test]
fn reject_corrupt_indices_nonfinite_and_degenerate_geometry() {
    let (root, bin) = data();
    let mut bad = bin.clone();
    bad[72..74].copy_from_slice(&9_u16.to_le_bytes());
    assert_eq!(decode(&glb(&root, &bad)).unwrap_err(), Error::Invalid);
    let mut bad = bin.clone();
    bad[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(decode(&glb(&root, &bad)).unwrap_err(), Error::Invalid);
    let mut bad = bin.clone();
    bad[74..76].copy_from_slice(&0_u16.to_le_bytes());
    assert_eq!(decode(&glb(&root, &bad)).unwrap_err(), Error::Invalid);
    let mut x = root.clone();
    x["accessors"][0]["count"] = json!(1_000_001);
    assert_eq!(decode(&glb(&x, &bin)).unwrap_err(), Error::Limit);
    let mut x = root.clone();
    x["bufferViews"][0]["byteLength"] = json!(12);
    assert_eq!(decode(&glb(&x, &bin)).unwrap_err(), Error::Invalid);
}

#[test]
fn reject_bad_header_and_duplicate_json_keys() {
    let (root, bin) = data();
    let mut bytes = glb(&root, &bin);
    bytes[8] = 0;
    assert_eq!(decode(&bytes).unwrap_err(), Error::Invalid);
    let mut d = serde_json::Deserializer::from_str(r#"{"a":1,"a":2}"#);
    assert!(Strict::deserialize(&mut d).is_err());
}
