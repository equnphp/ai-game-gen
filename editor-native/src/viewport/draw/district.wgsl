// 静态环境专用材质。主通道、镜像和近场反射共用同一套世界米制纹理。
// 只复用 1..3 号材质空闲的 tint.rgb，保留材质号、阴影与命中表面分类。
fn district_enabled(tint:vec4f)->bool {
    return tint.a>=1. && tint.a<=3. &&
        ((tint.r>=0.9375 && tint.r<=0.953125) || (tint.r>=0.96875 && tint.r<=0.984375));
}

fn district_seed(q:vec2f)->f32 {
    let v=fract(q.xyx*vec3f(0.1031,0.1030,0.0973));
    let t=v+vec3f(dot(v,v.yzx+vec3f(33.33)));
    return fract((t.x+t.y)*t.z);
}

// 二维插值噪声只用于大面积漫反射变化，不做屏幕空间随机抖动。
fn district_stain(q:vec2f)->f32 {
    let i=floor(q);
    let f=fract(q);
    let t=f*f*(3.-2.*f);
    let a=mix(district_seed(i),district_seed(i+vec2f(1.,0.)),t.x);
    let b=mix(district_seed(i+vec2f(0.,1.)),district_seed(i+vec2f(1.)),t.x);
    return mix(a,b,t.y);
}

// 交错砌缝两侧分开压暗、提亮，远处按像素足迹退掉窄缝。
fn district_stone(q:vec2f, pitch:vec2f, aa:f32)->f32 {
    let row=floor(q.y/pitch.y);
    let r=q+vec2f(fract(row*0.5)*pitch.x,0.);
    let tile=district_seed(floor(r/pitch));
    let detail=1.-smoothstep(0.018,0.092,aa);
    let joints=seam(r,pitch,0.012,aa);
    let lip=seam(r-vec2f(0.021),pitch,0.009,aa);
    return 0.91+0.15*tile+detail*(0.13*lip-0.31*joints);
}

fn district_ground(q:vec2f, port:bool, aa:f32)->Paint {
    let patina=district_stain(q*0.58);
    let detail=1.-smoothstep(0.018,0.09,aa);
    let grain=district_seed(floor(q*31.))-0.5;
    var c=vec3f(0.);
    if port {
        let line=seam(q,vec2f(3.2,2.4),0.012,aa);
        let slab=district_seed(floor(q/vec2f(3.2,2.4)));
        c=mix(vec3f(0.32,0.36,0.39),vec3f(0.52,0.54,0.54),0.53*patina+0.46*slab);
        c*=1.-detail*line*0.32;
        let u=(fract(q.x/9.6+0.5)-0.5)*9.6;
        let edge=stripe(abs(u)-0.23,0.044,aa);
        let drain=stripe(u,0.128,aa);
        let grate=stripe((fract(q.y*7.)-0.5)/7.,0.023,aa);
        c=mix(c,vec3f(0.10,0.13,0.14),drain*(0.50+0.44*detail*grate));
        c=mix(c,vec3f(0.92,0.69,0.25),edge*clamp(1.16-patina+grain*detail,0.,1.));
    } else {
        c=mix(vec3f(0.61,0.50,0.39),vec3f(0.82,0.74,0.60),patina);
        let dust=smoothstep(0.56,0.89,patina);
        c*=mix(district_stone(q,vec2f(1.24,0.83),aa),1.,dust);
    }
    return Paint(c+vec3f(0.07*detail*grain),vec3f(0.),vec2f(0.,0.77+0.17*patina));
}

// u 是当前墙面上相对于开间中心的水平距离，y 是实际高度。拱廊为封闭门扇，
// 所有明暗都只影响表面，避免添加能被误认为可通行的开口。
fn district_arch(uv:vec2f, span:f32, h:f32, seed:f32, aa:f32)->vec3f {
    let detail=1.-smoothstep(0.025,0.105,aa);
    let x=abs(uv.x);
    let y=uv.y;
    let sill=select(0.94,0.02,seed<0.39);
    let radius=min(span*0.27,select(0.59,0.82,seed<0.39));
    let rise=min(1.94,h-0.53-radius);
    let curve=length(vec2f(x,max(y-rise,0.)))-radius;
    let shape=max(curve,sill-y);
    let surround=1.-smoothstep(0.14-aa,0.14+aa,shape);
    let inner=1.-smoothstep(-aa,aa,shape);
    let border=1.-smoothstep(0.015,0.15,abs(shape-0.175));
    let base=1.-smoothstep(0.51-aa,0.51+aa,y);
    let stone=district_stone(uv,vec2f(0.78,0.37),aa);
    var c=mix(vec3f(0.68,0.48,0.33),vec3f(0.88,0.77,0.57),seed);
    c*=mix(1.,stone,0.26+0.74*base);
    c=mix(c,c*vec3f(0.60,0.60,0.60),base*0.86);
    c*=1.-0.18*border;
    let cap=stripe(h-y-0.14,0.09,aa);
    let cap_shadow=1.-smoothstep(0.16,0.55,h-y);
    c*=1.-0.34*cap_shadow+0.36*cap-0.23*stripe(h-y-0.29,0.024,aa);
    let rim=vec3f(0.88,0.78,0.61)*(0.98-0.26*stripe(shape-0.027,0.023,aa));
    c=mix(c,rim,surround);
    let plank=stripe((fract(x*6.5)-0.5)/6.5,0.012,aa);
    let brace=max(stripe(y-0.38,0.039,aa),stripe(y-1.49,0.042,aa));
    let seam_middle=stripe(x,0.022,aa);
    var wood=mix(vec3f(0.14,0.29,0.29),vec3f(0.39,0.22,0.14),step(0.58,seed));
    let slat=stripe((fract(y*9.)-0.5)/9.,0.022,aa);
    wood*=1.-detail*select(0.43*slat,0.39*plank,seed<0.39);
    wood=mix(wood,vec3f(0.075,0.085,0.075),max(brace,seam_middle)*0.79);
    wood*=0.56+0.44*smoothstep(0.,0.17,-shape);
    return mix(c,wood,inner);
}

// 码头仓库横向高窗、金属折边板、立柱和带警示色的混凝土勒脚。
fn district_hangar(uv:vec2f, span:f32, h:f32, seed:f32, aa:f32)->vec3f {
    let x=abs(uv.x);
    let y=uv.y;
    let detail=1.-smoothstep(0.021,0.10,aa);
    let ridge=(fract(uv.x*4.)-0.5)*0.25;
    let post=stripe(x-span*0.5,0.084,aa);
    let base=1.-smoothstep(0.48-aa,0.48+aa,y);
    var c=mix(vec3f(0.19,0.35,0.39),vec3f(0.43,0.54,0.57),seed);
    c*=1.+detail*(0.18*stripe(ridge+0.032,0.019,aa)-0.29*stripe(ridge,0.024,aa));
    c=mix(c,vec3f(0.22,0.24,0.23),base);
    c=mix(c,vec3f(0.13,0.17,0.20),max(post,stripe(h-y-0.10,0.095,aa)));
    c=mix(c,vec3f(0.88,0.61,0.17),stripe(y-0.57,0.049,aa));
    let glazing=vec2f(uv.x,y-(h-0.82));
    let edge=max(x-span*0.37,abs(glazing.y)-0.39);
    let win=1.-smoothstep(-aa,aa,edge);
    let bars=max(seam(glazing,vec2f(span*0.24,0.39),0.024,aa),stripe(edge,0.048,aa));
    let pane=mix(vec3f(0.12,0.20,0.26),vec3f(0.55,0.64,0.66),smoothstep(-0.42,0.47,glazing.y+glazing.x*0.18));
    return mix(c,mix(pane,vec3f(0.09,0.12,0.14),bars),win);
}

fn district_crate(q:vec2f, size:vec2f, port:bool, aa:f32)->vec3f {
    let edge=min(min(q.x,q.y),min(size.x-q.x,size.y-q.y));
    let detail=1.-smoothstep(0.023,0.11,aa);
    let stripe_x=abs(q.x-size.x*0.5);
    let strap=stripe(stripe_x-size.x*0.34,0.041,aa);
    let rim=1.-smoothstep(0.059-aa,0.059+aa,edge);
    let slat=(fract(q.y*5.)-0.5)*0.2;
    let rib=(fract(q.x*5.)-0.5)*0.2;
    var c=vec3f(0.);
    if port {
        c=vec3f(0.63,0.24,0.13)*(1.-0.28*stripe(rib,0.043,aa)*detail);
        c+=vec3f(0.09*stripe(rib+0.05,0.017,aa)*detail);
    } else {
        let grain=0.5+detail*(district_seed(floor(q*vec2f(2.,25.)))-0.5);
        c=vec3f(0.58,0.40,0.23)*(0.92+0.18*grain-detail*0.34*stripe(slat,0.013,aa));
        let brace=stripe((q.x/size.x-q.y/size.y)*min(size.x,size.y),0.041,aa);
        c=mix(c,vec3f(0.72,0.55,0.34),brace);
    }
    c=mix(c,vec3f(0.13,0.16,0.17),max(rim,strap)*0.87);
    let bolts=strap*stripe((fract(q.y*3.)-0.5)/3.,0.016,aa);
    return c+vec3f(detail*bolts*0.32);
}

fn district_paint(p:vec3f,n:vec3f,tint:vec4f,aa:f32)->Paint {
    let port=tint.r>=0.96875;
    if tint.a==1. { return district_ground(p.xz,port,aa); }
    let h=max(0.02,(tint.r-select(0.9375,0.96875,port))*512.);
    let packed_axes=tint.gb*4096.;
    let origin=floor(packed_axes)/64.-32.;
    let size=max(fract(packed_axes)*64.,vec2f(0.02));
    let side=abs(n.z)>abs(n.x);
    let w=select(size.y,size.x,side);
    let u=select(p.z-origin.y,p.x-origin.x,side);
    let roof=abs(n.y)>0.5;
    let q=select(vec2f(u,p.y),p.xz-origin,roof);
    let area=select(vec2f(w,h),size,roof);
    var c=vec3f(0.);
    var mat=vec2f(0.,0.85);
    if h<2.65 {
        c=district_crate(q,area,port,aa);
        mat=select(vec2f(0.03,0.67),vec2f(0.32,0.49),port);
    } else if w<1.85 || roof {
        c=select(vec3f(0.73,0.61,0.44),vec3f(0.32,0.42,0.44),port);
        c*=district_stone(q,vec2f(0.89,0.39),aa);
    } else {
        let count=max(1.,round(w/3.85));
        let span=w/count;
        let bay=floor(u/span);
        let uv=vec2f(u-(bay+0.5)*span,p.y);
        let seed=district_seed(origin+vec2f(bay,select(0.,1.,side)));
        if port {
            c=district_hangar(uv,span,h,seed,aa);
            mat=vec2f(0.24,0.49);
        } else {
            c=district_arch(uv,span,h,seed,aa);
        }
    }
    let near=1.-smoothstep(0.022,0.094,aa);
    let scuff=district_stain(q*vec2f(3.,1.3));
    let dirt=1.-smoothstep(0.,0.34+0.35*scuff,p.y);
    c*=0.94+0.12*scuff-0.35*dirt;
    c+=vec3f((district_seed(floor(q*29.))-0.5)*near*0.078);
    return Paint(clamp(c,vec3f(0.01),vec3f(1.)),vec3f(0.),mat);
}
