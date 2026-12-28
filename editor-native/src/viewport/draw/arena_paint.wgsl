// 同一套涂装计算供主画面和水面镜像使用，不能把墙面、掩体简化为原始网格色。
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

struct Paint { albedo:vec3f, glow:vec3f, material:vec2f }
fn pixel_width(p:vec3f)->f32 {
    return clamp(max(length(dpdx(p)),length(dpdy(p)))*0.68,0.001,0.13);
}
fn arena_paint(p:vec3f,n:vec3f,tint:vec4f,aa:f32)->Paint {
    if district_enabled(tint) { return district_paint(p,n,tint,aa); }
    let key=tint.a;
    var albedo = tint.rgb;
    var glow = vec3f(0.);
    var material=finish(key);
    if key==4.25 { material=vec2f(0.015,0.87); }
    if key==4.5 { material=vec2f(0.0,0.55); }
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
    return Paint(albedo,glow,material);
}
