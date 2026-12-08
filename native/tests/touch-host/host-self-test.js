// 真实 canvas 配合合成事件与假 ABI；不代表 Android 或真实触摸设备验证。
(function () {
  'use strict';
  const cases = [], runtimeId = '00000000-0000-4000-8000-000000000001';
  function check(value, reason) { if (!value) throw Error(reason); }
  function test(id, name, fn) {
    try { const measured = fn(); cases.push({id, name, passed:true, measured}); }
    catch (e) { cases.push({id, name, passed:false, error:String(e)}); }
  }
  function setup(opts = {}) {
    const canvas = document.createElement('canvas'); document.body.appendChild(canvas);
    const calls = [], captures = [], statuses = [], heap = new Uint8Array(1048576);
    const originalRect = canvas.getBoundingClientRect.bind(canvas);
    if (opts.zeroRect) canvas.getBoundingClientRect = () => ({width:0,height:0,left:0,top:0});
    canvas.setPointerCapture = id => captures.push(['set',id]);
    canvas.releasePointerCapture = id => captures.push(['release',id]);
    const module = {HEAPU8:heap, _gg_game_alloc:()=>8, _gg_game_free:()=>{}};
    for (const method of ['frame','pointers','cancel']) module['_gg_game_touch_'+method] = (slot,size) => {
      const packet = JSON.parse(new TextDecoder().decode(heap.slice(slot,slot+size)));
      calls.push({method,packet}); return opts.reply ? opts.reply(method,packet) : 0;
    };
    const host=createApkTouchHost({canvas,module,runtimeId,onStatus:s=>statuses.push(s)});
    host.configure(320,180);
    if (!opts.noFrame) {host.frame('1'); host.flush();}
    function pointer(type,id,x,y,extra={}) {
      canvas.dispatchEvent(new PointerEvent(type,{pointerId:id,pointerType:'touch',clientX:x,clientY:y,bubbles:true,cancelable:true,...extra}));
    }
    function inside() {const r=originalRect();return [r.left+r.width/2,r.top+r.height/2];}
    return {canvas,host,calls,captures,statuses,pointer,inside,restoreRect:()=>{canvas.getBoundingClientRect=originalRect;},done:()=>{host.close();canvas.remove();}};
  }
  const pointers = t => t.calls.filter(c=>c.method==='pointers').flatMap(c=>c.packet.events);
  test('P01','黑边不生成 down 且不捕获',()=>{const t=setup(); const r=t.canvas.getBoundingClientRect(); const x=r.left>0?r.left-1:r.left+r.width/2, y=r.top>0?r.top-1:r.top+r.height/2; check(r.left>0||r.top>0,'fixture requires letterbox'); t.pointer('pointerdown',1,x,y);t.host.flush();check(!pointers(t).length&&!t.captures.length,'black bar accepted');t.done();return {rect:{left:r.left,top:r.top},captures:0};});
  test('P02','画面内 down/move/up 同批与 runtimeId',()=>{const t=setup();const [x,y]=t.inside();t.pointer('pointerdown',1,x,y);t.pointer('pointermove',1,x+1,y+1);t.pointer('pointerup',1,x+2,y+2);t.host.flush();const ps=t.calls.filter(c=>c.method==='pointers');check(ps.length===1&&ps[0].packet.runtimeId===runtimeId&&ps[0].packet.events.map(e=>e.phase).join(',')==='down,move,up','batch mismatch');const out=ps[0].packet;t.done();return out;});
  test('P03','挂起拦截并等待更新帧',()=>{const t=setup();const [x,y]=t.inside();t.host.suspend();t.pointer('pointerdown',2,x,y);t.host.flush();check(!pointers(t).length,'down after suspend');t.host.frame('2');t.pointer('pointerdown',3,x,y);t.host.flush();check(pointers(t).some(e=>e.phase==='down'),'new frame did not reactivate');t.done();return 'blocked until frame 2';});
  test('P04','挂起后旧帧与同帧不启用',()=>{const t=setup();const [x,y]=t.inside();t.host.frame('4');t.host.flush();t.host.suspend();t.host.frame('3');t.host.frame('4');t.pointer('pointerdown',2,x,y);t.host.flush();check(!pointers(t).length,'old frame reactivated');t.done();return 'frame 3 and 4 ignored';});
  test('P05','恢复后首次绑定失败保持未就绪',()=>{const t=setup();t.host.suspend();t.canvas.getBoundingClientRect=()=>({width:0,height:0,left:0,top:0});t.host.configure(320,180);t.host.frame('2');t.pointer('pointerdown',1,10,10);t.host.flush();check(!pointers(t).length,'failed binding accepted');t.restoreRect();t.host.configure(320,180);const [x,y]=t.inside();t.pointer('pointerdown',2,x,y);t.host.flush();check(!pointers(t).length,'configure reactivated');t.host.frame('2');t.pointer('pointerdown',3,x,y);t.host.flush();check(pointers(t).some(e=>e.phase==='down'),'valid frame did not reactivate');t.done();return 'failed recovery binding blocked';});
  test('P06','窗口变化取消旧代并开启新代',()=>{const t=setup();const [x,y]=t.inside();t.pointer('pointerdown',1,x,y);t.host.flush();const old=t.calls.find(c=>c.method==='frame').packet.surfaceGeneration;const before=t.calls.length;const desc=Object.getOwnPropertyDescriptor(window,'innerWidth');Object.defineProperty(window,'innerWidth',{value:window.innerWidth-80,configurable:true});window.dispatchEvent(new Event('resize'));t.host.flush();if(desc)Object.defineProperty(window,'innerWidth',desc);else delete window.innerWidth;const later=t.calls.slice(before), released=t.captures.some(c=>c[0]==='release'&&c[1]===1);const count=pointers(t).length;t.pointer('pointerdown',1,x,y);t.host.flush();const retry=pointers(t).length>count;t.done();check(later.some(c=>c.method==='cancel'&&c.packet.surfaceGeneration===old),'no old cancel');check(later.some(c=>c.method==='frame'&&c.packet.surfaceGeneration!==old),'no new generation');check(released&&retry,`old capture released=${released}, same pointer new down accepted=${retry}`);return later.map(c=>({method:c.method,generation:c.packet.surfaceGeneration}));});
  test('P07','丢捕获只取消对应触点',()=>{const t=setup();const [x,y]=t.inside();t.pointer('pointerdown',1,x,y);t.pointer('pointerdown',2,x+1,y);t.host.flush();t.pointer('lostpointercapture',1,x,y);t.pointer('pointermove',2,x+2,y);t.host.flush();const ev=pointers(t);check(ev.map(e=>e.phase).join(',')==='down,down,cancel,move'&&ev[2].pointerId===ev[0].pointerId&&ev[3].pointerId===ev[1].pointerId,'wrong cancellation');t.done();return ev.map(e=>({phase:e.phase,pointerId:e.pointerId}));});
  test('P08','鼠标右键忽略',()=>{const t=setup();const [x,y]=t.inside();t.pointer('pointerdown',1,x,y,{pointerType:'mouse',button:2});t.host.flush();check(!pointers(t).length&&!t.captures.length,'right button accepted');t.done();return 'ignored';});
  test('P09','核心 -3/-4 后不再调用桥',()=>{const seen=[];for(const code of [-3,-4]){let first=true;const t=setup({noFrame:true,reply:(m)=>{if(m==='frame'&&first){first=false;return code;}return 0;}});t.host.frame('1');t.host.flush();const n=t.calls.length;const [x,y]=t.inside();t.pointer('pointerdown',1,x,y);t.host.flush();t.host.suspend();t.host.frame('2');t.host.flush();const methods=t.calls.map(c=>c.method);t.done();check(n===1&&t.calls.length===n&&t.statuses.includes(code),'after '+code+' bridge calls: '+methods.join(','));seen.push({code,callsAfterFatal:0});}return seen;});
  test('P10','每 flush 至多一批',()=>{const t=setup();const [x,y]=t.inside();t.pointer('pointerdown',1,x,y);for(let i=0;i<70;i++)t.pointer('pointermove',1,x,y);t.host.flush();const b=t.calls.filter(c=>c.method==='pointers');check(b.length===1&&b[0].packet.events.length===64,'more than one batch');t.host.flush();check(t.calls.filter(c=>c.method==='pointers').length===2,'remaining batch missing');t.done();return '64 + 7';});
  document.getElementById('report').textContent=JSON.stringify({format:'gg-apk-touch-page-self-test/1',passed:cases.every(c=>c.passed),cases,scope:'synthetic_pointer_fake_bridge',device:'not_run',wasm:'not_run'},null,2);
})();
