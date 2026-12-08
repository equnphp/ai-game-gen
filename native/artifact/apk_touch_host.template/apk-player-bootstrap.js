// APK 主视口开发档（profile gg-wasm32-apk-main-touch-dev-1）启动脚本。由 compose_bootstrap.py 生成，请勿直接修改：
// 改动启动逻辑请编辑 apk-player-bootstrap.body.js，再运行 python compose_bootstrap.py --write。
// 经典脚本：无 import/export、无 eval/new Function、无内联脚本；加载顺序见 index.template.html。
// ---- 以下 WebGL 呈现器逐字节取自 artifact/h5/quad80-png.template（仅去掉行首 export），请勿在此修改 ----
// 仅供 H5 成品的整图 PNG 支路。纹理描述符由已校验的 Bundle 提供，布局与投影由 C++ 生成。
function createSpritePresenter(canvas, generation, width, height) {
  const check = (ok, code) => { if (!ok) throw new Error(code); };
  const u64 = n => typeof n === 'string' && /^(0|[1-9][0-9]{0,19})$/.test(n)
    && BigInt(n) <= 18446744073709551615n;
  const integer = (n, max) => Number.isInteger(n) && n > 0 && n <= max;
  const digest = async bytes => 'sha256:' + Array.from(
    new Uint8Array(await crypto.subtle.digest('SHA-256', bytes)), n => n.toString(16).padStart(2, '0')).join('');
  check(u64(generation) && integer(width, 16384) && integer(height, 16384), 'RENDER_TARGET_INVALID');
  const gl = canvas.getContext('webgl', {alpha:true, premultipliedAlpha:true, antialias:false,
    depth:false, stencil:false, preserveDrawingBuffer:false});
  check(gl && gl.getShaderPrecisionFormat(gl.FRAGMENT_SHADER, gl.HIGH_FLOAT)?.precision > 0, 'RENDER_PROFILE_UNSUPPORTED');
  const w = gl.drawingBufferWidth, h = gl.drawingBufferHeight;
  check(w > 0 && h > 0 && w*h <= 4194304 && Math.max(w,h) <= gl.getParameter(gl.MAX_TEXTURE_SIZE), 'RENDER_TARGET_INVALID');
  const ratio = Math.min(w/width,h/height);
  const vw = Math.max(1,Math.round(width*ratio)), vh = Math.max(1,Math.round(height*ratio));
  const vx = Math.floor((w-vw)/2), vy = h-Math.floor((h-vh)/2)-vh;
  const textures = new Map(), programs = [], buffers = [], targets = [];
  let busy = false, closed = false, bytesUsed = 0, lastId = -1n;
  const active = () => check(!closed && !gl.isContextLost() &&
    gl.drawingBufferWidth === w && gl.drawingBufferHeight === h, 'RENDER_CONTEXT_STALE');
  const glOK = () => check(gl.getError() === gl.NO_ERROR, 'RENDER_GL_FAILED');
  const onLoss = event => { event.preventDefault(); release(); };
  function release() {
    if (closed) return;
    closed = true;
    canvas.removeEventListener('webglcontextlost', onLoss);
    for (const entry of textures.values()) gl.deleteTexture(entry.texture);
    for (const target of targets) { gl.deleteFramebuffer(target.fbo); gl.deleteTexture(target.texture); }
    for (const buffer of buffers) gl.deleteBuffer(buffer);
    for (const program of programs) gl.deleteProgram(program);
    textures.clear();
  }
  function program(vertex, fragment) {
    const p = gl.createProgram();
    check(p, 'RENDER_GL_FAILED');
    programs.push(p);
    for (const [kind, source] of [[gl.VERTEX_SHADER,vertex],[gl.FRAGMENT_SHADER,fragment]]) {
      const shader = gl.createShader(kind);
      check(shader, 'RENDER_GL_FAILED');
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      const compiled = gl.getShaderParameter(shader,gl.COMPILE_STATUS);
      if (compiled) gl.attachShader(p,shader);
      gl.deleteShader(shader);
      check(compiled, 'RENDER_SHADER_COMPILE');
    }
    gl.bindAttribLocation(p,0,'p'); gl.bindAttribLocation(p,1,'uv');
    gl.linkProgram(p);
    check(gl.getProgramParameter(p,gl.LINK_STATUS),'RENDER_PROGRAM_LINK');
    return p;
  }
  function texture() {
    const t = gl.createTexture();
    check(t, 'RENDER_GL_FAILED');
    gl.bindTexture(gl.TEXTURE_2D,t);
    for (const prop of [gl.TEXTURE_MIN_FILTER,gl.TEXTURE_MAG_FILTER]) gl.texParameteri(gl.TEXTURE_2D,prop,gl.NEAREST);
    for (const prop of [gl.TEXTURE_WRAP_S,gl.TEXTURE_WRAP_T]) gl.texParameteri(gl.TEXTURE_2D,prop,gl.CLAMP_TO_EDGE);
    return t;
  }
  function buffer() {
    const b = gl.createBuffer();
    check(b,'RENDER_GL_FAILED'); buffers.push(b); return b;
  }
  let scene, blit, vertices, indices, screen, tint, front, back;
  try {
    scene = program('attribute vec2 p,uv;uniform vec2 size;varying highp vec2 tc;void main(){tc=uv;gl_Position=vec4(p/size*vec2(2.,-2.)+vec2(-1.,1.),0.,1.);}',
      'precision highp float;varying vec2 tc;uniform sampler2D img;uniform vec4 tint;void main(){vec4 c=texture2D(img,tc)*tint;gl_FragColor=vec4(c.rgb*c.a,c.a);}');
    blit = program('attribute vec2 p;varying highp vec2 tc;void main(){tc=(p+1.)*.5;gl_Position=vec4(p,0.,1.);}',
      'precision highp float;varying vec2 tc;uniform sampler2D img;void main(){gl_FragColor=texture2D(img,tc);}');
    vertices=buffer(); indices=buffer(); screen=buffer();
    gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,indices);
    gl.bufferData(gl.ELEMENT_ARRAY_BUFFER,new Uint16Array([0,1,2,0,2,3]),gl.STATIC_DRAW);
    gl.bindBuffer(gl.ARRAY_BUFFER,screen);
    gl.bufferData(gl.ARRAY_BUFFER,new Float32Array([-1,-1,1,-1,-1,1,1,1]),gl.STATIC_DRAW);
    gl.useProgram(scene); gl.uniform2f(gl.getUniformLocation(scene,'size'),width,height);
    tint=gl.getUniformLocation(scene,'tint');
    gl.pixelStorei(gl.UNPACK_ALIGNMENT,1); gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL,false);
    gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL,false); gl.pixelStorei(gl.UNPACK_COLORSPACE_CONVERSION_WEBGL,gl.NONE);
    for (let i=0;i<2;i++) {
      const target={texture:texture(),fbo:null}; targets.push(target);
      gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,w,h,0,gl.RGBA,gl.UNSIGNED_BYTE,null);
      target.fbo=gl.createFramebuffer(); check(target.fbo,'RENDER_GL_FAILED');
      gl.bindFramebuffer(gl.FRAMEBUFFER,target.fbo);
      gl.framebufferTexture2D(gl.FRAMEBUFFER,gl.COLOR_ATTACHMENT0,gl.TEXTURE_2D,target.texture,0);
      check(gl.checkFramebufferStatus(gl.FRAMEBUFFER)===gl.FRAMEBUFFER_COMPLETE,'RENDER_FRAMEBUFFER_INCOMPLETE');
    }
    [front,back]=targets;
    gl.bindFramebuffer(gl.FRAMEBUFFER,null); glOK();
    canvas.addEventListener('webglcontextlost',onLoss);
  } catch (error) { release(); throw error; }

  async function loadTexture(key, descriptor, bytes) {
    active(); check(!busy,'RENDER_BUSY'); busy=true;
    try {
      const d=descriptor, size=d.sourceSize, level=d.levels[0];
      check(/^sha256:[0-9a-f]{64}$/.test(key) && d.descriptorVersion==='gg-texture-rgba8-1' &&
        d.colorSpace==='srgb' && d.alphaMode==='straight' && d.filter==='nearest' && d.wrap==='clamp' && d.mipmaps===false &&
        d.levels.length===1 && level.level===0 && size.width===level.size.width && size.height===level.size.height &&
        integer(size.width,2048) && integer(size.height,2048),'RENDER_TEXTURE_INVALID');
      check(bytes instanceof Uint8Array && bytes.length===size.width*size.height*4 &&
        level.block.bytes===String(bytes.length),'RENDER_TEXTURE_SIZE_MISMATCH');
      // 异步摘要与随后上传必须针对同一份不可变像素。
      const pixels=bytes.slice();
      check(await digest(pixels)===level.block.hash,'HASH_MISMATCH'); active();
      const previous=textures.get(key);
      const receipt={textureKey:key,contextGeneration:generation,allocationBytes:String(pixels.length)};
      if (previous) {
        check(previous.hash===level.block.hash && previous.width===size.width && previous.height===size.height,
          'RENDER_TEXTURE_KEY_MISMATCH');
        return {...receipt,state:'already_ready'};
      }
      check(textures.size<2048 && bytesUsed+pixels.length<=128*1024*1024,'RENDER_TEXTURE_LIMIT');
      const t=texture();
      try {
        gl.texImage2D(gl.TEXTURE_2D,0,gl.RGBA,size.width,size.height,0,gl.RGBA,gl.UNSIGNED_BYTE,pixels);
        glOK();
      } catch (error) { gl.deleteTexture(t); throw error; }
      textures.set(key,{texture:t,hash:level.block.hash,width:size.width,height:size.height,bytes:pixels.length});
      bytesUsed+=pixels.length;
      return {...receipt,state:'ready'};
    } finally { busy=false; }
  }

  async function submit(raw) {
    active(); check(!busy,'RENDER_BUSY'); busy=true;
    try {
      const f=structuredClone(raw), g=f.geometry, clip=f.clips[0], plane=f.inputPlaneFromViewport;
      check(f.targetId==='main' && f.contextGeneration===generation && u64(f.frameId) && BigInt(f.frameId)>lastId &&
        u64(f.tick) && Number.isFinite(f.alpha) && f.alpha>=0 && f.alpha<=1 &&
        f.logicalSize.width===width && f.logicalSize.height===height && /^#[0-9a-f]{8}$/.test(f.clearColor) &&
        ['a','b','c','d','tx','ty'].every(k=>Number.isFinite(plane[k])),'RENDER_FRAME_INVALID');
      check(f.clips.length===1 && clip.x===0 && clip.y===0 && clip.width===width && clip.height===height,'RENDER_CLIP_UNSUPPORTED');
      check(Array.isArray(f.textures) && f.textures.length<=2048 && f.textures.every(k=>textures.has(k)),'RENDER_TEXTURE_MISSING');
      check(g.format==='gg-quad80-le-1' && Number.isInteger(g.quadCount) && g.quadCount>=0 && g.quadCount<=8192 &&
        g.decodedBytes===80*g.quadCount && typeof g.base64==='string' && g.base64.length===4*Math.ceil(g.decodedBytes/3),'RENDER_GEOMETRY_INVALID');
      const binary=atob(g.base64);
      check(binary.length===g.decodedBytes && btoa(binary)===g.base64,'RENDER_GEOMETRY_INVALID');
      const data=Uint8Array.from(binary,c=>c.charCodeAt(0)), v=new DataView(data.buffer);
      check(await digest(data)===g.sha256,'HASH_MISMATCH'); active();
      for(let i=0;i<g.quadCount;i++) {
        const o=i*80;
        check(v.getUint16(o,true)<f.textures.length && v.getUint16(o+2,true)===0 &&
          v.getUint32(o+4,true)===i && v.getUint32(o+76,true)===0,'RENDER_GEOMETRY_INVALID');
        for(let j=0;j<16;j++){
          const n=v.getFloat32(o+8+j*4,true);
          check(Number.isFinite(n) && (j%4<2 || (n>=0 && n<=1)),'RENDER_VERTEX_RANGE');
        }
      }
      // 所有记录校验成功才写 back。裁剪仅接整视口，像素中心与设备视口边界一致。
      gl.bindFramebuffer(gl.FRAMEBUFFER,back.fbo); gl.disable(gl.SCISSOR_TEST);
      gl.disable(gl.DEPTH_TEST); gl.disable(gl.STENCIL_TEST); gl.disable(gl.CULL_FACE);
      gl.clearColor(0,0,0,0); gl.clear(gl.COLOR_BUFFER_BIT);
      const color=f.clearColor.slice(1).match(/../g).map(s=>parseInt(s,16)/255);
      gl.enable(gl.SCISSOR_TEST); gl.scissor(vx,vy,vw,vh); gl.viewport(vx,vy,vw,vh);
      gl.clearColor(color[0]*color[3],color[1]*color[3],color[2]*color[3],color[3]); gl.clear(gl.COLOR_BUFFER_BIT);
      gl.useProgram(scene); gl.activeTexture(gl.TEXTURE0); gl.enable(gl.BLEND); gl.blendFunc(gl.ONE,gl.ONE_MINUS_SRC_ALPHA);
      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER,indices); gl.bindBuffer(gl.ARRAY_BUFFER,vertices);
      gl.bufferData(gl.ARRAY_BUFFER,data,gl.STREAM_DRAW); gl.enableVertexAttribArray(0); gl.enableVertexAttribArray(1);
      for(let i=0;i<g.quadCount;i++) {
        const o=i*80;
        gl.bindTexture(gl.TEXTURE_2D,textures.get(f.textures[v.getUint16(o,true)]).texture);
        gl.vertexAttribPointer(0,2,gl.FLOAT,false,16,o+8); gl.vertexAttribPointer(1,2,gl.FLOAT,false,16,o+16);
        gl.uniform4f(tint,data[o+72]/255,data[o+73]/255,data[o+74]/255,data[o+75]/255);
        gl.drawElements(gl.TRIANGLES,6,gl.UNSIGNED_SHORT,0);
      }
      glOK();
      gl.bindFramebuffer(gl.FRAMEBUFFER,null); gl.disable(gl.SCISSOR_TEST); gl.disable(gl.BLEND);
      gl.viewport(0,0,w,h); gl.useProgram(blit); gl.bindTexture(gl.TEXTURE_2D,back.texture);
      gl.bindBuffer(gl.ARRAY_BUFFER,screen); gl.disableVertexAttribArray(1);
      gl.vertexAttribPointer(0,2,gl.FLOAT,false,0,0); gl.drawArrays(gl.TRIANGLE_STRIP,0,4); glOK();
      [front,back]=[back,front]; lastId=BigInt(f.frameId);
      return {frameId:f.frameId,status:'submitted',contextGeneration:generation,
        quadCount:g.quadCount,batchCount:g.quadCount,geometryHash:g.sha256};
    } finally { busy=false; }
  }
  function releaseTexture(key) {
    active(); check(!busy,'RENDER_BUSY');
    const entry=textures.get(key);
    if (entry) { gl.deleteTexture(entry.texture); textures.delete(key); bytesUsed-=entry.bytes; }
    return {textureKey:key,released:Boolean(entry)};
  }
  return {loadTexture,releaseTexture,submit,release};
}

// APK 主视点开发档（profile gg-wasm32-apk-main-touch-dev-1）启动脚本逻辑。compose_bootstrap.py 在其前方拼接
// H5 整图 PNG 路线共用的 WebGL 呈现器 createSpritePresenter（artifact/h5/quad80-png.template，仅去掉 export）。
// 经典脚本：无 import/export、无 eval/new Function、无内联脚本；加载顺序见 index.template.html。
// 职责：读取并核验 game-config.json 与全部资源 → 编译并实例化 WASM 胶水 → resource.read 1.0 由资源表应答 →
// Host IO 1.1 交给 WebGL 呈现器 → 每次 pump 前送出至多一个接触批 → 页面与受信宿主的生命周期。任何失败停在 FAILED。
(() => {
  'use strict';
  const root = globalThis;
  const canvas = document.querySelector('#game-canvas');
  const status = document.querySelector('#game-status');
  const encoder = new TextEncoder();
  const decoder = new TextDecoder('utf-8', {fatal: true});
  const base = new URL('.', location.href);
  const ensure = (test, code) => { if (!test) throw new Error(code); };
  const hashPattern = /^sha256:[0-9a-f]{64}$/;
  const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
  const pixelBudget = 4194304;
  const profileId = 'gg-wasm32-apk-main-touch-dev-1';
  const rulesetHash = 'sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046';
  // 主视口只向玩家 0 产生这三个主触点控件；虚拟控件与其它触点控件在准备阶段已阻断，这里再核一次。
  const primaryControls = new Set(['primary/pressed', 'primary/position/x', 'primary/position/y']);

  // 资源来自同一 APK 内的受信目录；永不接受外站、重定向或向上越出包目录。
  async function readFile(path, limit, digest) {
    ensure(/^[a-zA-Z0-9_./-]+$/.test(path) && !path.split('/').some(s => !s || s === '.' || s === '..'), 'RESOURCE_PATH');
    const response = await fetch(new URL(path, base), {mode:'same-origin', credentials:'omit', redirect:'error'});
    ensure(response.ok && response.body, 'RESOURCE_FETCH');
    const reader = response.body.getReader(), chunks = [];
    let size = 0;
    try {
      for (;;) {
        const {value, done} = await reader.read();
        if (done) break;
        size += value.byteLength;
        if (size > limit) { await reader.cancel(); throw new Error('RESOURCE_SIZE'); }
        chunks.push(value);
      }
    } finally { reader.releaseLock(); }
    const data = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) { data.set(chunk, offset); offset += chunk.byteLength; }
    if (digest) {
      ensure(size === limit, 'RESOURCE_SIZE');
      const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', data));
      const hex = Array.from(hash, n => n.toString(16).padStart(2,'0')).join('');
      ensure('sha256:' + hex === digest, 'RESOURCE_HASH');
    }
    return data;
  }

  // 与 WASM 的同步邻界：submit/result 拷贝、complete 完成包入队。
  function transport(module) {
    function bytes(data, operation) {
      const ptr = module._gg_game_alloc(data.length);
      ensure(ptr !== 0, 'GAME_ALLOC');
      try { module.HEAPU8.set(data, ptr); return operation(ptr, data.length); }
      finally { module._gg_game_free(ptr); }
    }
    function rpc(method, params) {
      const requestId = crypto.randomUUID();
      const wire = encoder.encode(JSON.stringify({protocolVersion:'1.1',requestId,method,params}));
      ensure(bytes(wire,(p,n) => module._gg_game_submit(p,n)) === 0, 'GAME_SUBMIT');
      try {
        const n = module._gg_game_result_size();
        ensure(n > 0 && n <= 8388608, 'GAME_RESULT_SIZE');
        const ptr = module._gg_game_alloc(n);
        ensure(ptr !== 0, 'GAME_ALLOC');
        try {
          ensure(module._gg_game_result_copy(ptr,n) === n, 'GAME_RESULT_COPY');
          const reply = JSON.parse(decoder.decode(module.HEAPU8.slice(ptr,ptr+n)));
          ensure(reply.requestId === requestId && reply.protocolVersion === '1.1', 'GAME_REPLY');
          ensure(reply.ok === true, reply.error?.code || 'GAME_REPLY');
          return reply.data;
        } finally { module._gg_game_free(ptr); }
      } finally { module._gg_game_result_release(); }
    }
    return {rpc, complete(reply) {
      ensure(bytes(encoder.encode(JSON.stringify(reply)),(p,n) => module._gg_game_complete(p,n)) === 0, 'RESOURCE_COMPLETION');
    }};
  }

  // resource.read 1.0：按资源表（manifest/block）做同源应答，base64 分块编码。
  function serve(packet, id, resources, complete) {
    const req = JSON.parse(decoder.decode(packet)), p = req.params;
    const identity = {protocolVersion:'1.0',epoch:req.epoch,runtimeId:req.runtimeId,requestId:req.requestId};
    ensure(req.method === 'resource.read' && p.artifactId === id && req.protocolVersion === '1.0', 'RESOURCE_REQUEST');
    const resource = resources.get(p.hash);
    if (!resource || resource.kind !== p.resourceKind) {
      complete({...identity,ok:false,error:{code:'NOT_FOUND',messageKey:'resource.NOT_FOUND',retryable:false}});
      return;
    }
    const off = Number(p.offset);
    ensure(Number.isSafeInteger(off) && off >= 0 && off <= resource.bytes.length &&
      Number.isInteger(p.maxBytes) && p.maxBytes > 0 && p.maxBytes <= 1048576, 'RESOURCE_RANGE');
    const view = resource.bytes.subarray(off,off+p.maxBytes), parts = [];
    for(let i=0; i<view.length; i+=16384) parts.push(String.fromCharCode(...view.subarray(i,i+16384)));
    complete({...identity,ok:true,data:{offset:p.offset,decodedBytes:view.length,base64:btoa(parts.join('')),eof:off+view.length===resource.bytes.length}});
  }

  // 页面输入核验：触控绑定只能是玩家 0 的主触点。可选的键盘/手柄绑定由准备阶段裁定，页面不替代它们。
  function primaryTouchInput(bundle) {
    for (const entity of Object.values(bundle.scene.entities)) for (const component of Object.values(entity.components)) {
      if (component.type !== 'input.controller' || !component.enabled) continue;
      const map = bundle.inputMaps[component.data.map.id];
      ensure(map && typeof map === 'object', 'APK_TOUCH_PRIMARY_REQUIRED');
      let touch = false;
      for (const action of Object.values(map.actions)) for (const binding of action.bindings) {
        if (binding.device !== 'touch') continue;
        ensure(primaryControls.has(binding.control), 'APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED');
        touch = true;
      }
      if (touch) ensure(component.data.player === 0, 'APK_TOUCH_PRIMARY_REQUIRED');
    }
  }
  function renderHost(artifactId, textures, resources, camera, touch) {
    let generation = 1n, presenter, released = false, lost = false;
    const gl = canvas.getContext('webgl',{alpha:true,premultipliedAlpha:true,antialias:false,
      depth:false,stencil:false,preserveDrawingBuffer:false});
    function release() {
      presenter?.release();
      presenter = undefined;
      released = true;
    }
    function contextLost() {
      presenter?.release();
      presenter=undefined;
      lost=true;
      return generation.toString();
    }
    function contextRestored() {
      ensure(lost && !released && gl && !gl.isContextLost(),'RENDER_CONTEXT_STALE');
      lost=false;
      return (++generation).toString();
    }
    async function dispatch(method, p) {
      ensure(!released || method === 'host.runtime.release','RENDER_CONTEXT_STALE');
      if (method === 'host.describe') {
        const highp = Boolean(gl && gl.getShaderPrecisionFormat(gl.FRAGMENT_SHADER,gl.HIGH_FLOAT)?.precision > 0);
        return {hostIoVersion:'1.1',hostBuild:'gg-apk-main-touch-host-1',
          renderer:{backend:highp?'webgl1':'unavailable', maxTextureSize:highp?gl.getParameter(gl.MAX_TEXTURE_SIZE):0,
            fragmentHighp:highp,maxBackbufferPixels:highp?pixelBudget:0,
            textureBudgetBytes:highp?'134217728':'0',contextGeneration:generation.toString()},
          audio:{backends:[],timingClass:'unavailable',unlocked:false,supportsPan:false,supportsStream:false},
          limits:{maxPacketBytes:2097152,maxQuads:8192,maxVoices:64}};
      }
      if (method === 'host.runtime.release') {release();return {released:true};}
      ensure(!lost,'RENDER_CONTEXT_LOST');
      if (method === 'render.target.configure') {
        const {width,height} = p.logicalSize;
        // 首支 backing store 固定为逻辑视口，缩放只影响 DOM 显示。
        ensure(p.targetId==='main' && width===camera.viewport.width && height===camera.viewport.height &&
          p.resolutionScale===1 && /^#[0-9a-f]{8}$/.test(p.letterboxColor) &&
          width*height<=pixelBudget && gl, 'RENDER_TARGET_UNSUPPORTED');
        if (!presenter) {
          canvas.width=width;canvas.height=height;
          presenter=createSpritePresenter(canvas,generation.toString(),width,height);
          // 逻辑尺寸就绪后由触控适配器负责画面居中与黑边，随后的 CSS 尺寸才是实际显示尺寸。
          touch.configure(width,height);
        }
        const {width:cssWidth,height:cssHeight}=canvas.getBoundingClientRect();
        const w=gl.drawingBufferWidth,h=gl.drawingBufferHeight;
        ensure(w===width && h===height && cssWidth>0 && cssHeight>0,'RENDER_TARGET_UNSUPPORTED');
        return {backbufferSize:{width:w,height:h},viewportPixels:{x:0,y:0,width:w,height:h},
          cssSize:{x:cssWidth,y:cssHeight},effectiveDpr:Math.min(w/cssWidth,h/cssHeight),contextGeneration:generation.toString()};
      }
      ensure(presenter,'RENDER_TARGET_UNCONFIGURED');
      if (method === 'render.texture.load') {
        ensure(p.artifactId===artifactId,'RENDER_ARTIFACT_MISMATCH');
        const descriptor=textures.get(p.textureKey);
        ensure(descriptor,'RENDER_TEXTURE_MISSING');
        const block=descriptor.levels[0].block, resource=resources.get(block.hash);
        ensure(resource?.purpose==='texture_pixels' && String(resource.bytes.length)===block.bytes,'RENDER_TEXTURE_BLOCK_MISMATCH');
        return presenter.loadTexture(p.textureKey,descriptor,resource.bytes);
      }
      if (method === 'render.texture.release') {
        ensure(hashPattern.test(p.textureKey),'RENDER_TEXTURE_INVALID');
        const result=presenter.releaseTexture(p.textureKey);
        // 合同的成功回执仅允许 released:true。
        ensure(result.released,'RENDER_TEXTURE_MISSING');
        return result;
      }
      if (method === 'render.frame.submit') return presenter.submit(p);
      throw new Error('HOST_METHOD_UNSUPPORTED');
    }
    return {dispatch,release,contextLost,contextRestored};
  }
  async function start() {
    ensure(location.protocol==='https:' || (location.protocol==='http:' && ['localhost','127.0.0.1','[::1]'].includes(location.hostname)), 'ORIGIN_UNSUPPORTED');
    ensure(canvas && status && crypto.subtle && typeof crypto.randomUUID==='function' &&
      typeof GameGenRuntimeFactory==='function' && typeof createGameGenTouchHost==='function' &&
      typeof createApkTouchHost==='function','GAME_HOST_CAPABILITY_MISSING');
    const config=JSON.parse(decoder.decode(await readFile('game-config.json',8388608)));
    ensure(config.schema==='gg-apk-main-touch-config/1' && config.targetProfileId==='apk-webview-v1' &&
      config.runtime.profileId===profileId,'TARGET_PROFILE');
    // 触控宿主绑定必须与同代运行时和目标规则一致；配对原字节由装配与签后读回核对，页面只核形状。
    const binding=config.touchHost;
    ensure(binding?.schema==='gg-apk-main-touch-config-binding/1' && binding.targetRulesetHash===rulesetHash &&
      binding.runtimeProfileId===config.runtime.profileId && binding.runtimeProfileHash===config.runtime.profileHash &&
      binding.runtimeBuild===config.runtime.runtimeBuild && binding.bridgeId==='gg-game-touch/1' && binding.bridgeVersion===1 &&
      hashPattern.test(binding.runtimePairHash) && hashPattern.test(binding.touchHostBindingSha256),'TOUCH_HOST_BINDING');
    const entries=[config.wasm,config.manifest,...config.blocks];
    ensure(entries.every(e=>Number.isSafeInteger(e.bytes) && e.bytes>0 && hashPattern.test(e.sha256)) &&
      entries.reduce((n,e)=>n+e.bytes,0)<=268435456,'PACKAGE_BUDGET');
    const wasm=await WebAssembly.compile(await readFile(config.wasm.path,config.wasm.bytes,config.wasm.sha256));
    ensure(config.artifact.manifestHash===config.manifest.sha256,'MANIFEST_MISMATCH');
    const manifest=await readFile(config.manifest.path,config.manifest.bytes,config.manifest.sha256);
    const bundle=JSON.parse(decoder.decode(manifest));
    ensure(bundle.bundleFormat==='gg-runtime-bundle-1.2' && bundle.runtimeProfileId===config.runtime.profileId &&
      bundle.runtimeProfileHash===config.runtime.profileHash && bundle.render.profileId==='gg-webgl1-quad80-1','TARGET_PROFILE');
    primaryTouchInput(bundle);
    const blockIndex=new Map();
    for (const block of bundle.blocks) {
      ensure(!blockIndex.has(block.hash) && ['graph_ir','asset','texture_pixels'].includes(block.purpose),'BUNDLE_BLOCK_INVALID');
      blockIndex.set(block.hash,block);
    }
    ensure(blockIndex.size===config.blocks.length,'BUNDLE_BLOCK_MISMATCH');
    const resources=new Map([[config.manifest.sha256,{kind:'manifest',bytes:manifest}]]);
    for(const item of config.blocks) {
      const block=blockIndex.get(item.sha256);
      ensure(block?.bytes===String(item.bytes) && !resources.has(item.sha256),'BUNDLE_BLOCK_MISMATCH');
      resources.set(item.sha256,{kind:'block',purpose:block.purpose,bytes:await readFile(item.path,item.bytes,item.sha256)});
    }
    const textures=new Map();
    for(const {textureKey,descriptor} of bundle.render.textures) {
      ensure(!textures.has(textureKey),'RENDER_TEXTURE_SOURCE_CONFLICT');
      textures.set(textureKey,descriptor);
    }
    const camera=bundle.scene.activeCamera;
    const cameraData=bundle.scene.entities[camera.entityId].components[camera.componentId].data;
    const queue=[];
    let queuedBytes=0;
    // 只在同步邻界复制数据；完成包在下一次 pump 之前排队，不重入 WASM。
    let rejectInstance;
    const failed=new Promise((_,reject)=>{rejectInstance=reject;});
    // APK 页面按经典脚本读取 MODULARIZE 胶水本身，直接以页面 realm 的工厂实例化，不经 CJS facade 包装。
    const instance=GameGenRuntimeFactory({
      instantiateWasm(imports,receive){WebAssembly.instantiate(wasm,imports).then(receive).catch(rejectInstance);return {};},
      ggHostBridge(packet){
        ensure(queue.length<256 && queuedBytes+packet.byteLength<=8388608,'HOST_QUEUE_FULL');
        queue.push(packet);queuedBytes+=packet.byteLength;
      }
    });
    const module=await Promise.race([instance,failed]);
    ensure(module._gg_game_abi_version()===0x10001 && module._gg_game_touch_bridge()===1,'GAME_ABI');
    const {rpc,complete}=transport(module);
    const desc=rpc('runtime.describe',{});
    ensure(desc.runtimeBuild===config.runtime.runtimeBuild &&
      desc.profiles.some(p=>p.id===config.runtime.profileId && p.hash===config.runtime.profileHash),'RUNTIME_IDENTITY');
    let runtimeId,epoch,frame=0,running=false,ended=false,tick='0',raf=0,busy=false,revision=0,eventSeq=0n;
    // 运行实例先于触控宿主建立：触控报文必须携带它的 runtimeId。
    ({runtimeId}=rpc('runtime.create',{bundle:config.artifact,seed:'1',profileId:config.runtime.profileId}));
    let pendingFrame='',graphicsResumeNeeded=false,resumeButton,graphicsRevision=0;
    // 触控桥报 -3/-4 时停止派发；-5 只表示帧尚未绘制，由核心保留事件等待下一轮。
    const touch=createApkTouchHost({canvas,module,runtimeId,onStatus(code){
      if(ended || code===-5)return;
      if(code===-3 || code===-4){stop(new Error('TOUCH_HOST_'+code));return;}
      status.dataset.state='FAILED';status.hidden=false;status.textContent='TOUCH_HOST_'+code;
    }});
    const renderer=renderHost(config.artifact.artifactId,textures,resources,cameraData,touch);
    const graphicsEvents=[];
    const subscriptions=new AbortController();
    const listen={signal:subscriptions.signal};    async function consume(packet) {
      const {protocolVersion,epoch:observed,runtimeId:owner,requestId,method,params}=JSON.parse(decoder.decode(packet));
      ensure(uuidPattern.test(observed) && uuidPattern.test(requestId) && owner===runtimeId &&
        (!epoch || epoch===observed),'HOST_REQUEST_IDENTITY');
      epoch=observed;
      if(protocolVersion==='1.0'){
        serve(packet,config.artifact.artifactId,resources,complete);
        return;
      }
      ensure(protocolVersion==='1.1','HOST_PROTOCOL_UNSUPPORTED');
      const expectedGraphics=graphicsRevision;
      // 挂起会递增 revision：在途回执仍可完成，但挂起前送出的帧不能在挂起后成为触控目标。
      const expectedRevision=revision;
      const header={protocolVersion,epoch,runtimeId,requestId,method};
      let data;
      try {
        data=await renderer.dispatch(method,params);
      } catch(error) {
        if(ended || expectedGraphics!==graphicsRevision || expectedRevision!==revision)return;
        const code=/^[A-Z_][A-Z_0-9]*$/.test(error.message)?error.message:'HOST_OPERATION_FAILED';
        complete({...header,ok:false,error:{code,messageKey:'host.'+code,retryable:false}});
        return;
      }
      if(ended || expectedGraphics!==graphicsRevision)return;
      complete({...header,ok:true,data});
      if(method==='render.frame.submit' && expectedRevision===revision){
        canvas.dataset.frameId=data.frameId;
        // 回执要等下一次 pump 被运行时消费后才成为已绘制帧，届时再绑定触控目标。
        pendingFrame=String(data.frameId);
      }
    }

    function stop(error) {
      if(ended)return;
      ended=true;cancelAnimationFrame(raf);subscriptions.abort();touch.close();
      renderer.release();queue.length=0;queuedBytes=0;pendingFrame='';
      if(runtimeId)try{rpc('runtime.dispose',{runtimeId});}catch{}
      canvas.dataset.state=error?'FAILED':'STOPPED';
      status.dataset.state=error?'FAILED':'STOPPED';
      if(error){status.hidden=false;status.textContent=String(error.message || error);}
    }

    const read=()=>rpc('runtime.read',{runtimeId,readSnapshotTick:null,afterEntityId:null,readFrameId:null,limit:1});
    function graphicsEvent(event, data) {
      if(!epoch || !runtimeId || ended)return;
      ensure(graphicsEvents.length<16,'RENDER_CONTEXT_EVENT_LIMIT');
      graphicsRevision++;
      // Runtime 会在收到事件时取消原图形请求。新代不能发送旧代异步回执。
      for(let i=queue.length-1;i>=0;--i) {
        const request=JSON.parse(decoder.decode(queue[i]));
        if(request.protocolVersion==='1.1' && request.method!=='host.runtime.release') {
          queuedBytes-=queue[i].byteLength;queue.splice(i,1);
        }
      }
      graphicsEvents.push({protocolVersion:'1.1',epoch,runtimeId,eventSeq:(++eventSeq).toString(),event,
        data:{targetId:'main',...data},observedAtMonotonicMs:performance.now()});
    }
    function schedule() {
      if(!ended && !document.hidden && !busy && !raf)raf=requestAnimationFrame(draw);
    }
    // 失焦、隐藏、进入后台或表面替换：先取消旧触控代次并丢弃旧队列，再通知运行时。
    function suspend() {
      revision++;cancelAnimationFrame(raf);raf=0;pendingFrame='';touch.suspend();
    }
    function resume() {
      const page=read();
      if(!graphicsResumeNeeded && page.state==='PAUSED' && page.pauseReason==='host_background')rpc('runtime.resume',{runtimeId});
      schedule();
    }
    async function draw() {
      raf=0;
      if(ended || document.hidden)return;
      busy=true;
      const expectedRevision=revision;
      try {
        // 等待 WebCrypto/纹理上传完成才泵下一帧，避免多次并行 submit。
        while(queue.length && !graphicsEvents.length && !ended && !document.hidden && revision===expectedRevision) {
          const packet=queue.shift();queuedBytes-=packet.byteLength;
          await consume(packet);
        }
        if(ended || document.hidden || revision!==expectedRevision)return;
        // 每次 pump 只提交一个上下文事件，让 Runtime 先接受 lost 再验证 restored。
        if(graphicsEvents.length)complete(graphicsEvents.shift());
        else if(running && !graphicsResumeNeeded){
          const sent=touch.flush();
          if(sent.calls.length && sent.calls.every(c=>c.status===0) && status.dataset.state==='FAILED')status.dataset.state='';
        }
        frame++;
        const pumped=module._gg_game_pump(frame>>>0,Math.floor(frame/4294967296),performance.now(),5);
        ensure(pumped>=0 && !(module._gg_game_pump_flags()&4),'GAME_PUMP');
        // 本次 pump 已消费上一轮回执；此刻登记的帧才是运行时认可的可命中帧。
        if(pendingFrame){const id=pendingFrame;pendingFrame='';touch.frame(id);}
        const page=read();
        ensure(!['FAILED','STOPPED'].includes(page.state),'WORLD_'+page.state);
        if(page.state==='READY'){rpc('runtime.start',{runtimeId});running=true;}
        else running=page.state==='RUNNING';
        tick=page.nextTick;canvas.dataset.tick=tick;canvas.dataset.state=running?'RUNNING':page.state;
        if(graphicsResumeNeeded && canvas.dataset.frameId && page.state==='PAUSED' && !resumeButton) {
          resumeButton=document.createElement('button');
          resumeButton.type='button';resumeButton.textContent='继续游戏';
          resumeButton.addEventListener('click',()=>{
            try {
              touch.suspend();rpc('runtime.resume',{runtimeId});
              graphicsResumeNeeded=false;resumeButton=undefined;status.hidden=true;status.textContent='';
            }catch(error){stop(error);}
          },{once:true,signal:subscriptions.signal});
          status.replaceChildren(resumeButton);status.hidden=false;
        }
        if(running && canvas.dataset.frameId && !graphicsResumeNeeded && status.dataset.state!=='FAILED')status.hidden=true;
      } catch(error) {stop(error);}
      finally {busy=false;schedule();}
    }
    try {
      document.addEventListener('visibilitychange',()=>{
        try {
          suspend();
          ensure(module._gg_game_lifecycle(document.hidden?1:2,performance.now())===0,'GAME_LIFECYCLE');
          if(!document.hidden)resume();
        }catch(error){stop(error);}
      },listen);
      window.addEventListener('blur',()=>{suspend();if(module._gg_game_lifecycle(3,performance.now())!==0)stop(new Error('GAME_LIFECYCLE'));},listen);
      window.addEventListener('pagehide',()=>stop(),listen);
      canvas.addEventListener('webglcontextlost',event=>{
        event.preventDefault();
        try{
          suspend();
          graphicsResumeNeeded=true;resumeButton=undefined;
          delete canvas.dataset.frameId;
          status.hidden=false;status.textContent='RENDER_CONTEXT_LOST';
          graphicsEvent('render.context_lost',{contextGeneration:renderer.contextLost(),reasonCode:'RENDER_CONTEXT_LOST'});
        }catch(error){stop(error);}
      },listen);
      canvas.addEventListener('webglcontextrestored',()=>{
        try{
          graphicsEvent('render.context_restored',{contextGeneration:renderer.contextRestored()});
          // 仅通知 Runtime 重建目标及纹理，不在浏览器侧自动恢复模拟。
        }catch(error){stop(error);}
      },listen);
      // 受信宿主（PlayerActivity）经 evaluateJavascript 通知的原生生命周期；只接受三个固定事件名。
      root.GameGenApkPlayer=Object.freeze({lifecycle(name){
        if(ended)return;
        try{
          if(name==='pause'||name==='reset'){
            suspend();
            ensure(module._gg_game_lifecycle(name==='pause'?1:3,performance.now())===0,'GAME_LIFECYCLE');
          }else if(name==='resume'){
            ensure(module._gg_game_lifecycle(2,performance.now())===0,'GAME_LIFECYCLE');
            resume();
          }else throw new Error('LIFECYCLE_EVENT_INVALID');
        }catch(error){stop(error);}
      }});
      schedule();
    }catch(error){stop(error);}
  }
  start().catch(error=>{status.hidden=false;status.textContent=String(error.message || error);canvas.dataset.state='FAILED';});
})();