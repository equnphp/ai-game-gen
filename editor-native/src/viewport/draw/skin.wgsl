// 每个顶点写入独占的六个标量。两个 vec3 作为存储结构会产生额外对齐，不能直接当作 24 字节的顶点。
struct Source {
    position: vec3f,
    dst: u32,
    normal: vec4f,
    joints: vec4u,
    weights: vec4f,
}
struct Bone { transform: mat4x4f, normal: mat4x4f }
@group(0) @binding(0) var<storage,read> input_verts: array<Source>;
@group(0) @binding(1) var<storage,read> palette: array<Bone>;
@group(0) @binding(2) var<storage,read_write> stream: array<f32>;

@compute @workgroup_size(64)
fn skin(@builtin(global_invocation_id) id:vec3u){
    if id.x >= arrayLength(&input_verts) { return; }
    let src=input_verts[id.x];
    var p=vec3f(0.);
    var n=vec3f(0.);
    for(var k=0u;k<4u;k++){
        let w=src.weights[k];
        if w>0. {
            let b=palette[src.joints[k]];
            p+=(b.transform*vec4f(src.position,1.)).xyz*w;
            n+=(b.normal*src.normal).xyz*w;
        }
    }
    let n2=dot(n,n);
    if n2>1.4210855e-14 {n=n*inverseSqrt(n2);} else {n=src.normal.xyz;}
    let offset=6u*src.dst;
    stream[offset]=p.x;
    stream[offset+1u]=p.y;
    stream[offset+2u]=p.z;
    stream[offset+3u]=n.x;
    stream[offset+4u]=n.y;
    stream[offset+5u]=n.z;
}
