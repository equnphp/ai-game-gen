// 两组天气参数分别保存降水、能见度和地表记忆。相位只来自已提交的模拟时间。
fn cloud_field(s:vec2f)->f32 {
    let angle=sun.weather_origin.w*(6.2831853/128.);
    let uv=s+vec2f(sin(angle)*sun.ground.w*2.,cos(angle)*1.35);
    let low=sin(uv.x+0.7*cos(uv.y))+cos(uv.y*1.57+0.3*sin(uv.x));
    let high=sin(dot(uv,vec2f(3.,2.))+angle)*cos(dot(uv,vec2f(1.9,-4.)));
    return smoothstep(-1.1,1.25,low+0.36*high);
}

fn weather_sky(source:vec3f,d:vec3f)->vec3f {
    if sun.climate.w<=0. {return source;}
    // 分高度合成有各自厚度和漂移的云层，远端自然回落到地平线雾色。
    let plane=d.xz/max(0.18,d.y+0.32);
    var amount=0.;
    var scatter=0.;
    for(var layer=0u;layer<4u;layer++){
        let h=f32(layer);
        let thickness=cloud_field(plane*(0.89+0.19*h)+vec2f(0.39*h,-0.17*h));
        let density=smoothstep(0.1,0.89,thickness+sun.climate.w*0.18)*0.46;
        scatter+=(1.-amount)*density*(0.27+0.18*h);
        amount+=(1.-amount)*density;
    }
    let cover=sun.climate.w*(0.47+0.52*amount);
    let horizon=select(vec3f(0.65,0.71,0.78),sun.fog.xyz,sun.ambient.w>0.);
    let glow=pow(max(0.,dot(d,sun.direction.xyz)),10.);
    let overcast=horizon*(0.94-0.37*amount+0.49*glow*scatter);
    let sky=mix(mix(source,overcast,cover),horizon,sun.climate.z*0.77);
    return sky+sun.ground.z*vec3f(0.48,0.56,0.63);
}

fn cloud_shade(p:vec3f)->f32 {
    if sun.climate.w<=0. {return 1.;}
    return 1.-0.29*sun.climate.w*cloud_field(p.xz*0.21);
}

// 朝天的表面才积雪。湿润压暗漫反射、增强掠射反光，旧积雪随天气采样逐渐消退。
fn ground_tint(base:vec3f,p:vec3f,n:vec3f,v:vec3f)->vec3f {
    if sun.ground.x+sun.ground.y<=0. {return base;}
    let exposure=smoothstep(0.14,0.93,n.y)*exposure_at(p);
    let variation=0.83+0.17*sin(dot(p.xz,vec2f(3.1,0.6)))*cos(dot(p.xz,vec2f(-1.5,2.7)));
    let wet=sun.ground.x*exposure*variation;
    let fresnel=pow(1.-clamp(dot(n,v),0.,1.),4.);
    let damp=base*(1.-0.36*wet)+wet*fresnel*vec3f(0.18,0.25,0.33);
    let snow=sun.ground.y*exposure*variation;
    return mix(damp,vec3f(0.75,0.84,0.93),snow);
}

struct Drop {
    @builtin(position) clip:vec4f,
    @location(0) disk:vec2f,
    @location(1) light:vec4f,
}
fn hash_drop(n:u32)->f32 {
    var s=(n^0x71230abdu)*0x7feb352du;
    s=(s^(s>>15u))*0x846ca68bu;
    return f32((s^(s>>16u))&65535u)/65536.;
}

// 在角色附近循环的真实三维粒子。雨丝与雪花共用一个深度只读通道，墙后粒子被正常遮挡。
@vertex fn falling(@builtin(vertex_index) vertex:u32,@builtin(instance_index) index:u32)->Drop {
    let snow=index>=1024u;
    let corner=array<vec2f,6>(vec2f(-1.,-1.),vec2f(1.,-1.),vec2f(-1.,1.),vec2f(-1.,1.),vec2f(1.,-1.),vec2f(1.,1.))[vertex];
    let id=index*5u;
    let time=sun.weather_origin.w;
    let center=sun.weather_origin.xyz;
    let speed=select(142.,13.,snow)+floor(hash_drop(id+3u)*select(44.,11.,snow));
    let t=fract(hash_drop(id+2u)+time*(speed/128.));
    let wind=sun.ground.w;
    let drift=wind*select(2.4,4.1,snow)*(t-0.5)+select(0.,sin(t*12.566+f32(id))*0.24,snow);
    let pos=vec3f(hash_drop(id)*20.+drift,(1.-t)*10.,hash_drop(id+1u)*20.);
    let span=vec3f(20.,10.,20.);
    let local=(fract((pos-center)/span+0.5)-0.5)*span;
    let distance=length(local.xz);
    let fade=(1.-smoothstep(8.,10.,distance))*(1.-smoothstep(4.,5.,abs(local.y)))
        *smoothstep(0.,0.08,t)*(1.-smoothstep(0.92,1.,t));
    let p=center+local;
    let width=select(0.009,0.034,snow)*(0.7+0.65*hash_drop(id+4u));
    let right=normalize(vec3f(frame.vp[0].x,frame.vp[1].x,frame.vp[2].x));
    let up=normalize(vec3f(frame.vp[0].y,frame.vp[1].y,frame.vp[2].y));
    let streak=select(vec3f(-wind*0.027,0.115,0.),up*width,snow);
    let clip=frame.vp*vec4f(p+right*(width*corner.x)+streak*corner.y,1.);
    let alpha=exposure_at(p)*fade*select(0.47,0.86,snow)*smoothstep(0.45,1.75,length(p-frame.eye.xyz));
    let rgb=select(vec3f(0.65,0.82,0.95),vec3f(0.96,0.98,1.),snow);
    return Drop(clip,corner,vec4f(rgb,alpha));
}
@fragment fn precip(d:Drop)->@location(0) vec4f {
    return vec4f(d.light.rgb,d.light.a*(1.-smoothstep(0.35,1.,dot(d.disk,d.disk))));
}
