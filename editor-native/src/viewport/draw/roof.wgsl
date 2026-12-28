// 粗细两个通道严格共用相同的屋顶遮挡口径。
fn exposure_at(p:vec3f)->f32 {
    let q=sun.roof*vec4f(p,1.);
    let uv=q.xy*vec2f(0.5,-0.5)+0.5;
    if any(uv<vec2f(0.)) || any(uv>=vec2f(1.)) {return 1.;}
    let z=textureLoad(cover_depth,vec2i(uv*vec2f(textureDimensions(cover_depth))),0);
    // 给同一曲面约五厘米容差，避免屋顶顶面和斜坡遮住自身。
    return 1.-smoothstep(0.00018,0.00038,q.z-z);
}
