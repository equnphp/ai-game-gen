// 角色材质共用物件常量的 tint.a。4.25 织物，4.5 皮肤，4.625 眼球，4.75 毛发。
// 当前网格只有位置和法线。纹理以部件局部米制坐标生成，不随相机或角色世界位移游动。
// 日光、局部灯共享直射响应。灯光颜色、距离衰减和遮挡仍由调用方统一处理。
struct ActorFinish {
    normal:vec3f,
    albedo:vec3f,
    material:vec2f,
    tangent:vec3f,
    fiber_shift:f32,
    key:f32,
}

// 顶点法线插值可在共边处相互抵消。普通归一化零向量的结果未定义，先检查长度再求倒数。
fn actor_unit(axis:vec3f,fallback:vec3f)->vec3f {
    let len2=dot(axis,axis);
    if len2>1e-12 && len2<1e30 {return axis*inverseSqrt(len2);}
    return fallback;
}

fn actor_finish(input_key:f32,p:vec3f,n:vec3f,coat:Paint,footprint:f32)->ActorFinish {
    var key=input_key;
    // 头部深色网格同时含眉毛、鬓角、瞳孔与头巾，沿用局部米制空间分开受光。
    if input_key==4.375 {
        let dx=abs(p.x-0.01);
        let eyebrow=p.z>0.119 && p.y>1.683 && p.y<1.70;
        let temple=dx>0.062 && p.z>0.04 && p.z<0.075 && p.y>1.647 && p.y<1.712;
        let pupil=p.y>=1.664 && p.y<=1.683 && abs(dx-0.0318)<0.008 && p.z>0.128;
        key=select(select(4.25,4.625,pupil),4.75,eyebrow||temple);
    }
    var out=ActorFinish(n,coat.albedo,coat.material,vec3f(0.),0.,key);
    if key==4.625 {
        // 角膜薄层的镜面，保留眼白和虹膜的网格基色。
        out.material=vec2f(0.,0.23);
    } else if key==4.5 {
        // 只对能覆盖数个像素的局部微起伏调制粗糙度，远处恢复平均值。
        out.material=vec2f(0.,0.50);
        let detail=1.-smoothstep(0.001,0.0035,footprint);
        if detail>0. {
            let u=dot(p,vec3f(731.,197.,467.));
            let v=dot(p,vec3f(-431.,589.,523.));
            let grain=sin(u)*sin(v)*detail;
            out.material.y+=grain*0.064;
            out.albedo*=1.+grain*0.025;
        }
    } else if key==4.25 || key==4.75 {
        // 为无切线网格建立局部纤维方向。纵向接近法线时，改用额前到后脑方向。
        let up=obj.world[1].xyz;
        let longitudinal=up-n*dot(n,up);
        let back=obj.world[2].xyz;
        let across=back-n*dot(n,back);
        let axis=select(longitudinal,across,dot(longitudinal,longitudinal)<0.04*dot(up,up));
        let fallback_axis=select(vec3f(0.,1.,0.),vec3f(0.,0.,1.),abs(n.y)>0.9);
        let t=actor_unit(axis,actor_unit(cross(n,fallback_axis),vec3f(1.,0.,0.)));
        let b=cross(t,n);
        out.tangent=t;
        let detail=1.-smoothstep(0.001,0.003,footprint);
        if key==4.75 {
            out.material=vec2f(0.,0.63);
            if detail>0. {
                let strand=sin(dot(p,vec3f(961.,42.,697.)))*detail;
                out.fiber_shift=0.041*strand;
                out.albedo*=1.+strand*0.075;
            }
        } else {
            out.material=vec2f(0.,0.83);
            if detail>0. {
                // 经纬纱交错，贴身和折叠处扰动高光，衣料仍按绝缘体处理。
                let warp=sin(dot(p,vec3f(1036.,39.,711.)));
                let weft=sin(dot(p,vec3f(-172.,1082.,180.)));
                let weave=warp*weft*detail;
                out.material.y+=0.065*weave;
                out.albedo*=1.+0.064*weave;
                out.normal=actor_unit(n+0.092*detail*(warp*b+weft*t),n);
            }
        }
    }
    return out;
}

// 结果已含余弦权重。这里只替换角色的直射项，不叠加第二份日光或环境光。
fn actor_direct(key:f32,coat:ActorFinish,n:vec3f,v:vec3f,l:vec3f,h:vec3f,
                diffuse:vec3f,spec:vec3f)->vec3f {
    let nl=clamp(dot(n,l),0.,1.);
    if key==4.5 {
        // 分色环绕漫反射近似浅层散射。红光扩散范围更大，按各通道能量归一。
        // 背面和被遮挡面不透灯，镜面仍保留原法线方向。
        let wrap=vec3f(0.33,0.159,0.083);
        let scattered=(vec3f(nl)+wrap)/(vec3f(1.)+2.*wrap);
        return diffuse*scattered*smoothstep(0.,0.09,nl)+spec*nl*0.76;
    }
    if key==4.75 {
        // 沿发丝切线求双峰各向异性光泽。两个错开的小峰近似表面反射和染色内反射。
        let th=dot(coat.tangent,h)+coat.fiber_shift;
        let r=th-0.065;
        let trt=th+0.155;
        let lobes=exp2(-vec2f(79.,24.)*vec2f(r*r,trt*trt));
        let tangent_light=dot(coat.tangent,l);
        let fiber=sqrt(max(0.,1.-tangent_light*tangent_light));
        let glint=vec3f(0.062)*lobes.x+diffuse*(0.44*lobes.y);
        let half_ok=clamp(dot(h,h),0.,1.);
        return (diffuse*(0.72+0.28*fiber)+spec*0.18+glint*fiber*half_ok)*nl;
    }
    if key==4.25 {
        // 纱线边缘在斜视角反光，布面仍以漫反射为主。
        let sheen=fifth(1.-clamp(dot(v,h),0.,1.));
        return (diffuse+0.48*spec+sheen*(vec3f(0.031)+0.21*diffuse))*nl;
    }
    return (diffuse+spec)*nl;
}
