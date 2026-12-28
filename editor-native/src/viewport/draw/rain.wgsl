// 顶视图只记录雨棚、实体墙、掩体和树冠。片元屏幕深度无法挡住隐藏在屋顶下方的雨。
@group(3) @binding(3) var cover_depth:texture_depth_2d;
@group(3) @binding(4) var mirror_map:texture_2d<f32>;
@group(3) @binding(5) var wet_filter:sampler;

fn exposure_at(p:vec3f)->f32 {
    let q=sun.roof*vec4f(p,1.);
    let uv=q.xy*vec2f(0.5,-0.5)+0.5;
    if any(uv<vec2f(0.)) || any(uv>=vec2f(1.)) {return 1.;}
    let z=textureLoad(cover_depth,vec2i(uv*vec2f(textureDimensions(cover_depth))),0);
    // 给同一曲面约五厘米容差，避免屋顶顶面和斜坡遮住自身。
    return 1.-smoothstep(0.00018,0.00038,q.z-z);
}

// 雨滴激起的圆环在世界格内固定落点，包络在时间与空间边界上都连续归零。
fn rain_rings(p:vec2f)->vec2f{
    let grid=p*1.5;
    let id=floor(grid);
    let h=fract(sin(dot(id,vec2f(17.23,56.77)))*4831.3);
    let t=fract(sun.weather_origin.w*1.5+h);
    let d=fract(grid)-vec2f(0.32+0.36*h,0.32+0.36*fract(h*37.));
    let r=length(d);
    let band=1.-smoothstep(0.,0.05,abs(r-0.3*t));
    return d/max(r,0.001)*band*(1.-t)*smoothstep(0.,0.08,t);
}

fn wet_reflection(color:vec3f,p:vec3f,n:vec3f,v:vec3f)->vec3f {
    if sun.ground.x<=0. || n.y<0.78 {return color;}
    let height=abs(p.y-sun.plane.w);
    let amount=sun.ground.x*(1.-sun.ground.y)*exposure_at(p)*smoothstep(0.78,0.99,n.y);
    if amount<=0. {return color;}
    let basin=sin(p.x*2.2+p.z*1.3)+0.65*sin(p.z*3.7-p.x*0.58)+0.4*cos(dot(p.xz,vec2f(6.6,4.9)));
    let pool=smoothstep(-0.44,0.52,basin+amount-0.72);
    let ripple=rain_rings(p.xz)*sun.climate.x*pool;
    let normal=normalize(n+vec3f(ripple.x,0.,ripple.y)*0.125);
    let r=reflect(-v,normal);
    let nv=clamp(dot(normal,v),0.,1.);
    let highlight=pow(max(0.,dot(r,sun.direction.xyz)),68.);
    let outside=sun.ambient.w>0.;
    let horizon=select(vec3f(0.38,0.50,0.64),pow(sun.fog.xyz,vec3f(2.2)),outside);
    var reflection=horizon*vec3f(0.64,0.75,0.89)*(1.-0.32*sun.climate.w);
    // 镜像只在角色附近的局部水面成立，远离切平面时渐退到天空反光。
    let clip=sun.mirror*vec4f(p.x,sun.plane.w,p.z,1.);
    if clip.w>0. && height<0.66 {
        let uv=clip.xy/clip.w*vec2f(0.5,-0.5)+0.5+ripple*0.014;
        let edge=smoothstep(0.,0.055,min(min(uv.x,uv.y),min(1.-uv.x,1.-uv.y)));
        let sample_color=textureSampleLevel(mirror_map,wet_filter,uv,0.);
        reflection=mix(reflection,sample_color.rgb,edge*(1.-smoothstep(0.1,0.66,height))*sample_color.a);
    }
    reflection+=highlight*select(vec3f(1.),sun.direct.xyz,outside)*shadow_factor(p,n)*0.55;
    let fresnel=pow(1.-nv,3.);
    let gloss=amount*(0.11+0.43*pool)*(0.23+0.77*fresnel);
    return mix(color,reflection,gloss)+amount*length(ripple)*vec3f(0.025,0.035,0.045);
}
