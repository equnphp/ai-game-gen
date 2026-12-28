// 探索世界的日照和步数来自同一个已提交帧。太阳使用深度比较，每个局部灯只衰减自己的直射分量。
@fragment fn terrain_lit(v:Surface) -> @location(0) vec4f {
    let delta=frame.eye.xyz-v.world;
    let n=normalize(select(-v.normal,v.normal,dot(v.normal,delta)>=0.));
    let key=obj.tint.a;
    let actor=vec2f(frame.light.w,frame.screen.w);
    let base=ground_tint(pow(max(obj.tint.rgb,vec3f(0.)),vec3f(2.2)),v.world,n,normalize(delta));
    let sun_dot=max(dot(n,sun.direction.xyz),0.);
    let ray=traced(v.clip.xy,v.world,length(delta));
    let direct=sun.direct.xyz*sun_dot*min(shadow_factor(v.world,n),ray.visibility)*cloud_shade(v.world);
    var color=base*(sun.ambient.xyz*(0.84+0.16*n.y)+direct);
    if key==2. {
        // 相机与主角之间仍保留窄视线通道；不改变实际地形或碰撞。
        let axis=frame.eye.xz-actor;
        let t=dot(v.world.xz-actor,axis)/max(0.001,dot(axis,axis));
        if t>0.06 && t<1.05 && length(v.world.xz-actor-axis*t)<0.63 {discard;}
    }
    if key==3. {
        let local=v.world.xz-actor;
        let contact=smoothstep(0.12,0.53,length((local+vec2f(0.07,0.09))*vec2f(1.,1.3)));
        let pattern=sin(v.world.x*0.52+v.world.z*0.87)*cos(v.world.z*1.09);
        color*=mix(0.46,1.,contact)*(1.+0.09*pattern);
    }
    if key>=8. {color+=base*0.88;}
    let emitter=floor(key/8.);
    for (var i=0u;i<4u;i++){
        let bulb=frame.lamps[i];
        if bulb.origin.w>0. && bulb.tint.w!=emitter {
            let diff=bulb.origin.xyz-v.world;
            let d2=max(0.0001,dot(diff,diff));
            let scale=max(0.,1.-d2/32.);
            let facing=max(0.,dot(n,diff*inverseSqrt(d2)));
            if scale<=0. || facing<=0. {continue;}
            color+=point_visibility(i,v.world,n,diff)*(base+vec3f(0.045))*bulb.tint.xyz*bulb.origin.w*facing*scale*scale/(0.64+d2);
        }
    }
    if key==3. {color=wet_reflection(color,v.world,n,normalize(delta),ray);}
    // 等距镜头按角色到地块的平面距离算雾，避免把相机高度当成地表能见距离。
    let travel=select(length(v.world.xz-actor),length(delta),frame.eye.w<0.);
    let fog=max(select(0.,smoothstep(12.,30.,travel),frame.eye.w<0.),1.-exp(-0.009*sun.climate.z*travel*travel));
    return vec4f(mix(srgb(min(color,vec3f(1.))),sun.fog.xyz,fog),1.);
}
