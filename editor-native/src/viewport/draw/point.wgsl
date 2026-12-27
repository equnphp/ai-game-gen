// 每层只对应一盏灯，面顺序 +X -X +Y -Y +Z -Z。比较过滤限制在当前面的半像素内。
@group(2) @binding(0) var<uniform> point_vp:array<mat4x4f,24>;
@group(2) @binding(1) var point_maps:texture_depth_2d_array;
@group(2) @binding(2) var point_filter:sampler_comparison;

fn point_visibility(i:u32, p:vec3f, n:vec3f, delta:vec3f)->f32 {
    if dot(n,delta)<=0. {return 0.;}
    let pixel=1./f32(textureDimensions(point_maps).y);
    let offset=n*max(0.001,length(delta)*pixel*0.72);
    let d=offset-delta;
    let a=abs(d);
    var axis=select(0u,1u,a.y>a.x);
    axis=select(axis,2u,a.z>a[axis]);
    let face=axis*2u+select(0u,1u,d[axis]<0.);
    let clip=point_vp[i*6u+face]*vec4f(p+offset,1.);
    if clip.w<=0. || clip.z<=0. || clip.z>=clip.w {return 1.;}
    let uv=clamp(clip.xy/clip.w*vec2f(0.5,-0.5)+0.5,vec2f(pixel*0.5),vec2f(1.-pixel*0.5));
    let texel=vec2f((f32(face)+uv.x)/6.,uv.y);
    return textureSampleCompareLevel(point_maps,point_filter,texel,i32(i),clip.z/clip.w-0.000002);
}
