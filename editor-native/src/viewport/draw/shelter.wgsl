// 顶视深度和水面倒影在两个独立附件写入，拒绝相机空间手持物和水面以下几何。
struct Views {roof:mat4x4f, mirror:mat4x4f, plane:vec4f, ambient:vec4f, sun:vec4f}
struct Object {model:mat4x4f, normal:mat4x4f, tint:vec4f}
@group(0) @binding(0) var<uniform> view:Views;
@group(1) @binding(0) var<uniform> item:Object;
struct Surface {@builtin(position) clip:vec4f,@location(0) world:vec3f,@location(1) normal:vec3f}
@vertex fn roof_vertex(@location(0) p:vec3f)->@builtin(position) vec4f{
    return view.roof*item.model*vec4f(p,1.);
}
@vertex fn mirror_vertex(@location(0) p:vec3f,@location(1) n:vec3f)->Surface{
    let w=item.model*vec4f(p,1.);
    return Surface(view.mirror*w,w.xyz,(item.normal*vec4f(n,0.)).xyz);
}
@fragment fn mirror_color(s:Surface)->@location(0) vec4f{
    let n=normalize(s.normal);
    let coat=arena_paint(s.world,n,item.tint,pixel_width(s.world));
    if s.world.y<view.plane.w+0.012 { discard; }
    let direct=max(0.,dot(n,view.plane.xyz));
    let explore=view.ambient.w>0.;
    let base=pow(max(select(coat.albedo,item.tint.rgb,explore),vec3f(0.)),vec3f(2.2));
    let glow=select(0.,0.82,item.tint.w>=8. || item.tint.w==5.);
    return vec4f(base*(view.ambient.rgb+view.sun.rgb*direct+glow)+select(coat.glow,vec3f(0.),explore),1.);
}
