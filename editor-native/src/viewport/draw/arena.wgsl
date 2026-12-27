// FPS 与探索世界共用深度投影，作者视口保留原有材质和坐标参考线。
// 第一个通道用光源矩阵替代相机矩阵。两个通道共享同一批模型与同一帧的关节姿态。
struct Lamp { origin:vec4f, tint:vec4f }
struct Frame { vp:mat4x4f, eye:vec4f, light:vec4f, screen:vec4f, lamps:array<Lamp,4> }
struct Model { world: mat4x4<f32>, normal: mat4x4<f32>, tint: vec4<f32> }
struct PointLight { position_radius: vec4f, color_power: vec4f }
struct Sun { vp: mat4x4<f32>, inverse: mat4x4<f32>, direction: vec4<f32>, points: array<PointLight, 4>, ambient:vec4f, direct:vec4f, fog:vec4f, climate:vec4f, ground:vec4f, weather_origin:vec4f }
@group(0) @binding(0) var<uniform> frame: Frame;
@group(1) @binding(0) var<uniform> obj: Model;
@group(3) @binding(0) var<uniform> sun: Sun;
@group(3) @binding(1) var depth_map: texture_depth_2d;
@group(3) @binding(2) var shadow_sampler: sampler_comparison;

struct Vertex { @location(0) p: vec3f, @location(1) n: vec3f }
struct Surface { @builtin(position) clip: vec4f, @location(0) world: vec3f, @location(1) normal: vec3f, @location(2) local: vec3f }
@vertex fn shadow(v: Vertex) -> @builtin(position) vec4f {
    return frame.vp * (obj.world * vec4f(v.p,1.));
}
@vertex fn surface(v: Vertex) -> Surface {
    let w = obj.world * vec4f(v.p,1.);
    return Surface(frame.vp*w,w.xyz,(obj.normal*vec4f(v.n,0.)).xyz,v.p);
}

fn srgb(c: vec3f) -> vec3f {
    let l = max(c,vec3f(0.));
    return select(l*12.92, 1.055*pow(l,vec3f(1./2.4))-0.055, l>vec3f(0.0031308));
}
fn shadow_factor(p:vec3f,n:vec3f)->f32 {
    // 接收面沿法线小幅偏移，硬件比较采样双线性过滤四个深度值。
    let clip = sun.vp * vec4f(p + n*sun.direction.w, 1.);
    let uv = clip.xy * vec2f(0.5,-0.5) + 0.5;
    let s = textureSampleCompareLevel(depth_map,shadow_sampler,uv,clip.z - 0.00012);
    return select(1.,s,all(uv>=vec2f(0.)) && all(uv<=vec2f(1.)) && clip.z>0. && clip.z<1.);
}
fn stripe(d:f32,r:f32,aa:f32)->f32 {
    return 1.-smoothstep(max(0.,r-aa),r+aa,abs(d));
}
fn seam(p:vec2f, pitch:vec2f, width:f32, aa:f32)->f32 {
    let d = abs(fract(p / pitch + 0.5) - 0.5)*pitch;
    return stripe(min(d.x,d.y),width,aa);
}

// 每个材质用 (金属度, 感知粗糙度) 描述。涂漆保留漫反射，裸金属的反射带有基色。
fn finish(key:f32) -> vec2f {
    if key==1. {return vec2f(0.,0.84);}
    if key==2. {return vec2f(0.32,0.51);}
    if key==3. {return vec2f(0.21,0.39);}
    if key==4. {return vec2f(0.44,0.33);}
    if key==6. {return vec2f(0.56,0.28);}
    return vec2f(0.,0.48);
}
fn fifth(t:f32)->f32 {
    let t2=t*t;
    return t2*t2*t;
}
fn fresnel(f0:vec3f,cosine:f32)->vec3f {
    return f0+(vec3f(1.)-f0)*fifth(1.-clamp(cosine,0.,1.));
}
// GGX 法线分布和高度相关的 Smith 遮蔽。V 已包含分母 4(N·V)(N·L)，不要重复除。
fn lighting(base:vec3f, n:vec3f,v:vec3f,l:vec3f, surface:vec2f, visibility:f32)->vec3f {
    let metal=surface.x;
    let rough=clamp(surface.y,0.18,1.);
    let alpha=rough*rough;
    let a2=alpha*alpha;
    let nv=clamp(dot(n,v),0.001,1.);
    let nl=clamp(dot(n,l),0.,1.);
    let h=(l+v)*inverseSqrt(max(dot(l+v,l+v),0.000001));
    let nh=clamp(dot(n,h),0.,1.);
    let f0=mix(vec3f(0.04),base,metal);
    let f=fresnel(f0,dot(h,v));
    let d=nh*nh*(a2-1.)+1.;
    let distribution=a2/(3.14159265*d*d);
    let ggxv=nl*sqrt(nv*nv*(1.-a2)+a2);
    let ggxl=nv*sqrt(nl*nl*(1.-a2)+a2);
    let smith=0.5/max(ggxv+ggxl,0.00001);
    let diffuse=base*(1.-metal);
    let spec=f*distribution*smith;
    let direct=((vec3f(1.)-f)*diffuse/3.14159265+spec)*vec3f(3.96,3.53,3.12)*nl*visibility;

    // 解析天空和地面的近似反射。粗糙面压低高频亮带，没有依赖外部环境贴图。
    let bounce=mix(vec3f(0.24,0.19,0.15),vec3f(0.43,0.56,0.72),clamp(0.5*n.y+0.5,0.,1.));
    let dir=reflect(-v,n);
    let env=mix(vec3f(0.18,0.14,0.11),vec3f(0.37,0.59,0.87),smoothstep(-rough*0.65,rough*0.65,dir.y));
    let sky=env+vec3f(0.7,0.67,0.58)*(1.-rough)*(1.-smoothstep(0.,0.06+0.38*rough,abs(dir.y-0.12)));
    let fr=f0+(max(vec3f(1.-rough),f0)-f0)*fifth(1.-nv);
    return direct+diffuse*(vec3f(1.)-fr)*bounce+fr*sky*(1.-0.65*rough);
}

// 本地点光使用同一套材质 BRDF，半径外严格为零；不改变太阳阴影或环境项。
fn point_light(base:vec3f,n:vec3f,v:vec3f,p:vec3f,surface:vec2f,source:PointLight,i:u32)->vec3f {
    let radius=source.position_radius.w;
    if radius<=0. || source.color_power.w<=0. { return vec3f(0.); }
    let delta=source.position_radius.xyz-p;
    let d2=dot(delta,delta);
    let edge=max(1.-d2/(radius*radius),0.);
    if edge<=0. { return vec3f(0.); }
    let l=delta*inverseSqrt(max(d2,0.000001));
    let nl=max(dot(n,l),0.);
    let nv=clamp(dot(n,v),0.001,1.);
    let rough=clamp(surface.y,0.18,1.);
    let alpha=rough*rough;
    let a2=alpha*alpha;
    let h=(l+v)*inverseSqrt(max(dot(l+v,l+v),0.000001));
    let nh=clamp(dot(n,h),0.,1.);
    let f0=mix(vec3f(0.04),base,surface.x);
    let f=fresnel(f0,dot(h,v));
    let d=nh*nh*(a2-1.)+1.;
    let distribution=a2/(3.14159265*d*d);
    let ggxv=nl*sqrt(nv*nv*(1.-a2)+a2);
    let ggxl=nv*sqrt(nl*nl*(1.-a2)+a2);
    let smith=0.5/max(ggxv+ggxl,0.00001);
    let diffuse=base*(1.-surface.x);
    let brdf=(vec3f(1.)-f)*diffuse/3.14159265+f*distribution*smith;
    return point_visibility(i,p,n,delta)*brdf*source.color_power.rgb*source.color_power.w*nl*edge*edge/(1.+0.35*d2);
}

@fragment fn lit(v: Surface) -> @location(0) vec4f {
    let p = v.world;
    let delta = frame.eye.xyz-p;
    let distance = max(length(delta),0.001);
    let view = delta/distance;
    let n = normalize(select(-v.normal,v.normal,dot(v.normal,view)>=0.));
    let l = sun.direction.xyz;
    let key = obj.tint.a;
    let hand = key>=6.;
    let emissive = key==5. || key==7.;
    let aa = clamp(max(length(dpdx(p)),length(dpdy(p)))*0.68,0.001,0.13);
    var albedo = obj.tint.rgb;
    var glow = vec3f(0.);
    var material=finish(key);
    // 一米和两米世界刻度的混凝土接缝，远处逐渐退掉细节，避免移动时高频闪烁。
    let near = 1.-smoothstep(0.018,0.095,aa);
    if key==1. {
        let tile = floor(p.xz/2.);
        let tint = fract(dot(tile,vec2f(0.219,0.417)));
        let joint = seam(p.xz,vec2f(2.),0.012,aa);
        let edge = seam(p.xz+vec2f(0.024),vec2f(2.),0.016,aa);
        albedo = mix(vec3f(0.39,0.45,0.49),vec3f(0.54,0.56,0.55),tint*0.45);
        albedo *= (1.+near*(0.12*edge-0.34*joint));
        material.y+=near*0.07*(tint-0.5);
        let lane = stripe(abs(p.x)-3.92,0.048,aa);
        let dash = stripe(abs(p.x)-3.72,0.035,aa)*step(0.6,fract(p.z*0.5));
        let ring = stripe(length(p.xz)-2.48,0.057,aa);
        let tick = stripe(abs(p.x)-0.45,0.25,aa)*stripe(abs(p.z)-2.75,0.045,aa);
        albedo = mix(albedo,vec3f(0.97,0.72,0.27),max(max(lane,dash),max(ring,tick))*0.90);
        albedo = mix(albedo,vec3f(0.26,0.33,0.38),smoothstep(5.,5.2,abs(p.x))*0.7);
    } else if key==2. || key==3. {
        let wall = key==2.;
        let u = select(p.z,p.x,abs(n.z)>0.5);
        let uv = vec2f(u,p.y);
        let metal = seam(uv,vec2f(3.,1.4),0.023,aa);
        material=mix(material,vec2f(0.72,0.28),metal*near);
        let band = stripe(p.y-1.08,0.16,aa);
        let dash = step(0.52,fract((u+p.y)*1.7));
        let foot = 1.-smoothstep(0.,0.46,p.y);
        if wall {
            albedo = mix(vec3f(0.20,0.30,0.38), vec3f(0.50,0.60,0.65), smoothstep(0.7,2.5,p.y));
            let support = stripe((fract(u/3.+0.5)-0.5)*3.,0.115,aa);
            albedo *= (1.-0.42*support-0.29*metal-0.26*foot);
            albedo = mix(albedo,vec3f(0.79,0.44,0.15),band*0.65);
            let strip = stripe(p.y-1.38,0.024,aa)*step(0.08,fract(u/3.));
            glow = vec3f(0.12,0.63,0.77)*strip;
        } else {
            let rib = stripe(fract(u+0.5)-0.5,0.045,aa);
            let trim = max(foot,band*dash);
            albedo = mix(vec3f(0.82,0.43,0.14),vec3f(0.12,0.17,0.19),max(trim,0.6*rib));
            albedo *= (1.-0.28*metal);
        }
    }
    let vis=select(shadow_factor(p,n),1.,hand);
    let base=select(albedo/12.92,pow((albedo+0.055)/1.055,vec3f(2.4)),albedo>vec3f(0.04045));
    var surface_base=base;
    var daylight=1.;
    var flash=0.;
    if !hand {
        surface_base=ground_tint(base,p,n,view);
        daylight=cloud_shade(p)*(1.-sun.climate.w*0.32);
        flash=sun.ground.z;
    }
    var linear=lighting(surface_base,n,view,l,material,vis)*daylight+surface_base*flash+glow;
    for (var i=0u; i<4u; i+=1u) {
        linear+=point_light(surface_base,n,view,p,material,sun.points[i],i);
    }
    if emissive {linear+=base*1.35;}
    // 仅压缩高光，保留低亮区域的线性细节。全程只有最后一步转成 sRGB。
    let peak=max(linear.r,max(linear.g,linear.b));
    if peak>0.72 {
        linear*= (0.72+0.28*(1.-exp(-(peak-0.72)/0.28)))/peak;
    }
    let fog = 1.-exp(-(0.00032+sun.climate.z*0.004)*distance*distance);
    return vec4f(srgb(mix(linear,vec3f(0.42,0.58,0.69),fog)),1.);
}

struct Sky { @builtin(position) p:vec4f, @location(0) ray:vec3f }
@vertex fn sky_vertex(@builtin(vertex_index) index:u32)->Sky {
    let xy = vec2f(f32((index<<1u)&2u),f32(index&2u))*2.-1.;
    let far = sun.inverse * vec4f(xy,1.,1.);
    return Sky(vec4f(xy,1.,1.),far.xyz-frame.eye.xyz*far.w);
}
@fragment fn sky_color(v:Sky)->@location(0) vec4f {
    let d=normalize(v.ray);
    if sun.ambient.w>0. {
        let t=smoothstep(0.,0.85,d.y);
        let disc=pow(max(0.,dot(d,sun.direction.xyz)),380.);
        return vec4f(weather_sky(mix(sun.fog.xyz,sun.fog.xyz*vec3f(0.36,0.57,0.86),t)+sun.direct.xyz*disc,d),1.);
    }
    let horizon=vec3f(0.84,0.82,0.72);
    var c=mix(horizon,vec3f(0.09,0.34,0.65),smoothstep(-0.06,0.63,d.y));
    let light=clamp(dot(d,sun.direction.xyz),0.,1.);
    c += vec3f(1.,0.80,0.52)*(0.38*pow(light,14.)+1.6*pow(light,500.));
    // 远景仅随相机方向变化，不参与命中或导航。
    let a = d.x*6. + d.z*3.;
    let ridge = 0.105+0.045*sin(a*2.)+0.018*sin(a*5.)+0.009*sin(a*17.);
    c = mix(c,vec3f(0.35,0.49,0.59),1.-smoothstep(ridge,ridge+0.002,d.y));
    let low = 0.069+0.021*sin(a*3.)+0.015*cos(a*8.);
    c = mix(c,vec3f(0.22,0.35,0.42),1.-smoothstep(low,low+0.002,d.y));
    return vec4f(weather_sky(srgb(c),d),1.);
}
