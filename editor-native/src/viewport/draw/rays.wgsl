// 预序 BVH。节点未命中时直接跳过整个子树，叶子中最多四个双面三角形。
struct Node { lo:vec3f, end:u32, hi:vec3f, leaf:u32 }
struct Face { a:vec4f, e:vec4f, f:vec4f, color:vec4f }
@group(2) @binding(0) var<uniform> sun:Sun;
@group(2) @binding(1) var<storage,read> nodes:array<Node>;
@group(2) @binding(2) var<storage,read> faces:array<Face>;
@group(2) @binding(3) var cover_depth:texture_depth_2d;

struct Receiver { @builtin(position) clip:vec4f, @location(0) p:vec3f, @location(1) n:vec3f }
@vertex fn project_receiver(@location(0) p:vec3f,@location(1) n:vec3f)->Receiver{
    let w=obj.world*vec4f(p,1.);
    return Receiver(frame.vp*w,w.xyz,(obj.normal*vec4f(n,0.)).xyz);
}

// 零方向只允许原点在该轴盒内，避免 0 * infinity 破坏平行射线。
fn overlaps(box:Node,o:vec3f,inv:vec3f,parallel:vec3<bool>,limit:f32)->bool{
    if any(parallel & ((o<box.lo) | (o>box.hi))){return false;}
    let a=(box.lo-o)*inv;
    let b=(box.hi-o)*inv;
    let start=select(min(a,b),vec3f(0.),parallel);
    let stop=select(max(a,b),vec3f(limit),parallel);
    return max(max(start.x,start.y),max(start.z,0.))<=min(min(stop.x,stop.y),min(stop.z,limit));
}

fn intersect(face:Face,o:vec3f,d:vec3f,limit:f32)->f32{
    let h=cross(d,face.f.xyz);
    let det=dot(face.e.xyz,h);
    if abs(det)<1e-7 {return limit;}
    let t=o-face.a.xyz;
    let u=dot(t,h)/det;
    if u<0. || u>1. {return limit;}
    let q=cross(t,face.e.xyz);
    let v=dot(d,q)/det;
    let distance=dot(face.f.xyz,q)/det;
    return select(limit,distance,v>=0. && u+v<=1. && distance>0.008 && distance<limit);
}

// index 为 0 表示无命中，负数表示预算用尽，禁止用未完成遍历的近似交点。
struct Hit { distance:f32, index:i32 }
fn trace(o:vec3f,d:vec3f,limit:f32,shadow:bool)->Hit {
    let parallel=abs(d)<vec3f(1e-7);
    let inv=1./select(d,vec3f(1.),parallel);
    var best=Hit(limit,0);
    var steps=0u;
    for(var tree=0u;tree<2u;tree++){
        let base=tree*sun.trees.z;
        let count=sun.trees[tree];
        var i=0u;
        while i<count {
            if steps>=112u {return Hit(limit,-1);}
            steps++;
            let node=nodes[base*2u+i];
            if !overlaps(node,o,inv,parallel,best.distance) {i=node.end;continue;}
            i++;
            let first=base+(node.leaf>>8u);
            for(var j=0u;j<(node.leaf&255u);j++){
                let index=first+j;
                let face=faces[index];
                // 与投影贴图一致，地表只接收太阳阴影，不让贴地装饰遮住自己。
                if shadow && face.a.w<=1. {continue;}
                let dist=intersect(face,o,d,best.distance);
                if dist<best.distance {
                    best=Hit(dist,i32(index)+1);
                    if shadow {return best;}
                }
            }
        }
    }
    return best;
}

fn reflected(o:vec3f,d:vec3f,explore:bool)->vec3f{
    let hit=trace(o,d,16.,false);
    if hit.index<=0 {return vec3f(-1.);}
    let face=faces[u32(hit.index-1)];
    let p=o+d*hit.distance;
    let normal=normalize(cross(face.e.xyz,face.f.xyz));
    let n=select(normal,-normal,dot(normal,d)>0.);
    let key=face.a.w;
    var base=face.color.rgb;
    var glow=vec3f(0.);
    if !explore {
        let coat=arena_paint(p,n,vec4f(base,key),0.028);
        base=coat.albedo;
        glow=coat.glow;
    }
    let direct=max(0.,dot(n,sun.direction.xyz))*(1.-0.32*sun.climate.w);
    let illumination=sun.ambient.rgb+sun.direct.rgb*direct+select(0.,0.85,key==5.);
    return glow+pow(max(base,vec3f(0.)),vec3f(2.2))*illumination;
}

// 颜色保存单次反射辐亮度，透明度的绝对值保存眼距，负号标记近场日照遮挡。
@fragment fn trace_receiver(v:Receiver)->@location(0) vec4f{
    let delta=frame.eye.xyz-v.p;
    let distance=length(delta);
    let explore=sun.ambient.w>0.;
    let key=obj.tint.w;
    if distance<0.01 || length(v.p-sun.weather_origin.xyz)>12. {return vec4f(0.);}
    let view=normalize(select(delta,-sun.inverse[2].xyz,frame.eye.w==0.));
    // 起点必须偏向观察者所在的半空间，否则会先命中接收面自己。
    let n=normalize(select(-v.n,v.n,dot(v.n,view)>=0.));
    let start=v.p+n*0.038;
    var sign_depth=distance;
    if sun.direction.y>0. && dot(n,sun.direction.xyz)>0.01 {
        let hit=trace(start,sun.direction.xyz,5.,true);
        if hit.index>0 {sign_depth=-distance;}
    }
    let wet=sun.ground.x>0. && n.y>=0.78 && (!explore || key==3.) && exposure_at(v.p)>0.;
    let polished=!explore && key>=2. && key<=4.;
    var bounce=vec3f(-1.);
    if wet || polished {bounce=reflected(start,reflect(-view,n),explore);}
    return vec4f(bounce,sign_depth);
}
