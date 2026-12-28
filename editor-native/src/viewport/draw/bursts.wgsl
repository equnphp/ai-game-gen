// 落点贴面裁切后仍在原始圆心的局部坐标中着色，避免在墙角拉伸整张弹痕。
struct Frame {vp:mat4x4f,eye:vec4f,light:vec4f,screen:vec4f}
@group(0) @binding(0) var<uniform> frame:Frame;
struct In {
    @location(0) anchor:vec4f, @location(1) u:vec4f, @location(2) v:vec4f,
    @location(3) bounds:vec4f, @location(4) tint:vec4f,
}
struct Out {
    @builtin(position) pos:vec4f, @location(0) uv:vec2f,
    @location(1) params:vec3f, @location(2) color:vec3f,
}
@vertex fn quad(i:In,@builtin(vertex_index) idx:u32)->Out{
    let corners=array<vec2f,6>(vec2f(0.,0.),vec2f(1.,0.),vec2f(1.,1.),
                               vec2f(0.,0.),vec2f(1.,1.),vec2f(0.,1.));
    let uv=mix(i.bounds.xy,i.bounds.zw,corners[idx]);
    let p=i.anchor.xyz+i.u.xyz*uv.x+i.v.xyz*uv.y;
    return Out(frame.vp*vec4f(p,1.),uv,vec3f(i.anchor.w,i.u.w,i.v.w),i.tint.xyz);
}
@fragment fn shade(i:Out)->@location(0) vec4f {
    let kind=i.params.x;
    let q=i.uv;
    let r=length(q);
    var a=i.params.y;
    var rgb=i.color;
    if kind<1.5 {
        // 金属凹痕有亮边，混凝土破口的缺边沿固定方向变化，静止帧不抖动。
        let rough=sin(q.x*12.+i.params.z)*sin(q.y*15.-i.params.z);
        let d=r+select(0.09,0.035,kind>0.5)*rough;
        let rim=smoothstep(0.34,0.48,d)*(1.-smoothstep(0.50,0.65,d));
        rgb=mix(rgb*0.13,rgb*(0.83+0.46*q.y+0.22*rough),rim);
        a*=1.-smoothstep(0.48,0.96,d);
    } else if kind<2.5 {
        a*=(1.-smoothstep(0.05,0.9,abs(q.y)))*smoothstep(-1.,0.7,q.x)*(1.-smoothstep(0.6,1.,q.x));
        rgb=mix(rgb,vec3f(1.,0.98,0.79),0.60*smoothstep(0.,0.85,q.x));
    } else if kind<3.5 {
        a*=1.-smoothstep(0.56,0.92,abs(q.y)+0.37*abs(q.x));
    } else if kind>5.5 {
        // 枪焰中心由白转橙，外围四向衰减。只用本发固定步作为形状种子。
        let spikes=pow(abs(q.x*q.x-q.y*q.y)/max(r*r,0.0001),6.);
        let edge=0.52+0.4*spikes+0.055*sin(31.*q.y+14.*q.x+i.params.z);
        let t=r/edge;
        rgb=mix(vec3f(1.,1.,0.92),rgb,smoothstep(0.07,0.57,t));
        a*=(1.-smoothstep(0.1,1.,t))*(1.-0.4*t);
    } else if kind>4.5 {
        // 雾气不使用火星的白色亮芯。
        a*=1.-smoothstep(0.,1.,r);
    } else {
        rgb=mix(rgb,vec3f(1.),1.-smoothstep(0.07,0.36,r));
        a*=(1.-smoothstep(0.,1.,r))*(1.-0.85*r);
    }
    return vec4f(rgb,clamp(a,0.,1.));
}
