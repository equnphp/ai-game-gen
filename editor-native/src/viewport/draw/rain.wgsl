// 顶视图只记录雨棚、实体墙、掩体和树冠。片元屏幕深度无法挡住隐藏在屋顶下方的雨。
@group(3) @binding(3) var cover_depth:texture_depth_2d;
@group(3) @binding(4) var mirror_map:texture_2d<f32>;
@group(3) @binding(5) var wet_filter:sampler;

@group(3) @binding(6) var ray_light:texture_2d<f32>;

// 只接收本帧、同深度表面的结果。无命中、边缘或越界时使用已有镜像和阴影。
struct LightingSample { color:vec3f, coverage:f32, visibility:f32 }
fn traced(pixel:vec2f,p:vec3f,eye_distance:f32)->LightingSample{
    var out=LightingSample(vec3f(0.),0.,1.);
    if sun.trees.x+sun.trees.y==0u {return out;}
    let fade=1.-smoothstep(9.,12.,length(p-sun.weather_origin.xyz));
    if fade<=0. {return out;}
    let size=vec2f(textureDimensions(ray_light));
    let q=pixel*size/frame.screen.yz-0.5;
    let f=fract(q);
    let tolerance=clamp(eye_distance*3.5/size.y,0.085,0.42);
    for(var k=0u;k<4u;k++){
        let offset=vec2f(f32(k&1u),f32(k>>1u));
        let xy=clamp(floor(q)+offset,vec2f(0.),size-1.);
        let sample_ray=textureLoad(ray_light,vec2i(xy),0);
        if sample_ray.w==0. {continue;}
        let weight=1.-abs(offset-f);
        let depth=1.-smoothstep(tolerance*0.25,tolerance,abs(abs(sample_ray.w)-eye_distance));
        let w=weight.x*weight.y*depth*fade;
        if sample_ray.w<0. {out.visibility-=0.92*w;}
        if sample_ray.x>=0. {out.coverage+=w;out.color+=sample_ray.rgb*w;}
    }
    return out;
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

fn wet_reflection(color:vec3f,p:vec3f,n:vec3f,v:vec3f,ray:LightingSample)->vec3f {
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
    // 真实三角面命中优先。波纹处混合原有的扰动反射。
    let still=1.-clamp(length(ripple)*0.65,0.,0.65);
    reflection=reflection*(1.-ray.coverage*still)+ray.color*still;
    reflection+=highlight*select(vec3f(1.),sun.direct.xyz,outside)*shadow_factor(p,n)*0.55;
    let fresnel=pow(1.-nv,3.);
    let gloss=amount*(0.11+0.43*pool)*(0.23+0.77*fresnel);
    return mix(color,reflection,gloss)+amount*length(ripple)*vec3f(0.025,0.035,0.045);
}
