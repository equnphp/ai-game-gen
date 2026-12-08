// 纯逻辑测试：记录假桥调用，不连接游戏实例或真实输入设备。
(function () {
  'use strict';
  const checks = [];
  const matrix = {a:1,b:0,c:0,d:1,tx:0,ty:0};
  function assert(condition, message) { if (!condition) throw new Error(message); }
  function test(id, name, run) {
    try { run(); checks.push({id,name,passed:true}); }
    catch (error) { checks.push({id,name,passed:false,error:String(error && error.message || error)}); }
  }
  function fixture(respond) {
    const calls = [], statuses = [];
    const host = createGameGenTouchHost({
      call(name, payload) {
        const copy = JSON.parse(JSON.stringify(payload));
        calls.push({name,payload:copy});
        return respond ? respond(name, copy, calls) : 0;
      },
      limit:64,
      onStatus(value) { statuses.push(value); }
    });
    return {host,calls,statuses};
  }
  function target(f, generation='1', frameId='1') {
    f.host.target({generation,frameId,surfaceToLocal:matrix});
  }
  function pointer(f,type,id,x=10,y=20) { f.host.pointer({type,pointerId:id,x,y}); }
  function batches(calls) { return calls.filter(c=>c.name==='pointers').map(c=>c.payload.events); }
  function serial(value) { return BigInt(value); }
  function last(array) { return array[array.length-1]; }

  test('T01','同帧三事件保持顺序',()=>{
    const f=fixture();target(f);pointer(f,'down',7);pointer(f,'move',7,11,21);pointer(f,'up',7,12,22);f.host.flush();
    assert(f.calls.map(c=>c.name).join(',')==='frame,pointers','调用顺序');
    const p=batches(f.calls);assert(p.length===1 && p[0].length===3,'应为一个三事件包');
    assert(p[0].map(e=>e.phase).join(',')==='down,move,up','事件顺序');
    assert(p[0].every(e=>String(e.pointerId)===String(p[0][0].pointerId)),'同一物理触点须对应同一桥接标识');
    assert(p[0].every(e=>String(e.downSerial)===String(p[0][0].downSerial)),'同一触点序号');
    assert(serial(p[0][0].sequence)<serial(p[0][1].sequence) && serial(p[0][1].sequence)<serial(p[0][2].sequence),'触点内序列');
  });
  test('T02','两触点按接收顺序分配',()=>{
    const f=fixture();target(f);pointer(f,'down',9,91);pointer(f,'down',3,31);f.host.flush();const e=batches(f.calls)[0];
    assert(e.length===2 && String(e[0].pointerId)!==String(e[1].pointerId),'不同触点须有不同桥接标识');
    assert(e[0].x===91 && e[1].x===31,'两触点的接收顺序');
    assert(serial(e[0].downSerial)<serial(e[1].downSerial),'downSerial 必须递增');
  });
  test('T03','代次变更丢弃旧事件',()=>{
    const f=fixture();target(f,'1','10');pointer(f,'down',1,11);target(f,'2','20');pointer(f,'down',2,22);f.host.flush();
    const p=batches(f.calls).flat();assert(p.length===1 && p[0].x===22 && String(p[0].surfaceGeneration)==='2','旧事件泄漏');
    const frame=f.calls.findIndex(c=>c.name==='frame'), packet=f.calls.findIndex(c=>c.name==='pointers');
    assert(frame>=0 && frame<packet && String(f.calls[frame].payload.surfaceGeneration)==='2','新代次先提交帧');
    const cancelled=f.calls.findIndex(c=>c.name==='cancel');
    assert(cancelled>=0 && cancelled<frame && String(f.calls[cancelled].payload.surfaceGeneration)==='1','切代先取消旧代');
  });
  test('T04','已绘制帧变化先更新帧',()=>{
    const f=fixture();target(f,'1','10');f.host.flush();f.calls.length=0;target(f,'1','11');pointer(f,'down',1);f.host.flush();
    assert(f.calls.map(c=>c.name).join(',')==='frame,pointers' && String(f.calls[0].payload.frameId)==='11','新帧顺序');
  });
  test('T05','未绘制时重发帧并重试一次',()=>{
    let count=0;const f=fixture(name=>name==='pointers' && ++count===1 ? -5 : 0);
    target(f);pointer(f,'down',1);f.host.flush();
    assert(f.calls.map(c=>c.name).join(',')==='frame,pointers,frame,pointers','重试顺序');
    const p=batches(f.calls);assert(JSON.stringify(p[0])===JSON.stringify(p[1]),'重试批次必须相同');
  });
  test('T06','拒绝后取消并允许新触点',()=>{
    let first=true;const f=fixture(name=>{if(name==='pointers' && first){first=false;return -6;}return 0;});
    target(f);pointer(f,'down',1);f.host.flush();
    assert(f.calls.some(c=>c.name==='cancel'),'失败需要取消');
    assert(f.statuses.some(v=>v===-6 || v && (v.code===-6 || v.status===-6)),'应通知 -6');
    const prior=batches(f.calls)[0][0];const start=f.calls.length;pointer(f,'down',2,33);f.host.flush();const subsequent=batches(f.calls.slice(start)).flat();
    assert(subsequent.length===1 && subsequent[0].phase==='down' && subsequent[0].x===33,'恢复后新触点');
    assert(serial(subsequent[0].downSerial)>serial(prior.downSerial),'同代取消后 downSerial 必须继续递增');
  });
  test('T07','空队列且帧未变不调用',()=>{
    const f=fixture();target(f);f.host.flush();f.calls.length=0;f.host.flush();assert(f.calls.length===0,'空刷新必须无调用');
  });
  test('T08','非有限坐标丢弃',()=>{
    const f=fixture();target(f);f.host.flush();f.calls.length=0;pointer(f,'down',1,NaN,0);pointer(f,'down',2,0,Infinity);f.host.flush();
    assert(batches(f.calls).length===0,'非法坐标不得送桥');
  });
  test('T09','150事件按序有界拆包',()=>{
    const f=fixture();target(f);pointer(f,'down',5,0,0);for(let i=1;i<149;i++)pointer(f,'move',5,i,0);pointer(f,'up',5,149,0);
    f.host.flush();assert(batches(f.calls).length===1,'每次 flush 只送一批');
    f.host.flush();f.host.flush();
    const p=batches(f.calls);assert(p.map(x=>x.length).join(',')==='64,64,22','拆包大小');
    const e=p.flat();assert(e.every((v,i)=>v.x===i),'事件顺序或丢失');
    assert(e.every((v,i)=>!i || serial(v.sequence)>serial(e[i-1].sequence)),'序列顺序');
  });
  test('T10','重置仅取消当前代次',()=>{
    const f=fixture();target(f,'2','8');pointer(f,'down',1);f.host.flush();f.calls.length=0;f.host.reset();
    assert(f.calls.length===1 && f.calls[0].name==='cancel' && String(f.calls[0].payload.surfaceGeneration)==='2','重置必须仅取消当前代次');
  });

  test('T11','模块失败后停止派发',()=>{
    const f=fixture(name=>name==='pointers' ? -3 : 0);
    target(f);pointer(f,'down',1);f.host.flush();
    // 模块已失败后连 cancel 也不能再调用；只清理宿主本地状态。
    assert(f.statuses.includes(-3) && !f.calls.some(c=>c.name==='cancel'),'应通知 -3 且不得再调用 cancel');
    f.calls.length=0;pointer(f,'down',2,44);f.host.flush();f.host.reset();
    assert(f.calls.length===0,'-3 之后不得再触碰运行时');
  });
  test('T12','-5 时保留队列等待下一轮',()=>{
    const f=fixture(name=>name==='pointers' ? -5 : 0);
    target(f);pointer(f,'down',1);f.host.flush();
    assert(f.calls.filter(c=>c.name==='cancel').length===0 && f.statuses.includes(-5),'-5 只通知不取消');
    assert(batches(f.calls).length===2 && JSON.stringify(batches(f.calls)[0])===JSON.stringify(batches(f.calls)[1]),'重试同一批');
  });

  const passed=checks.length===12 && checks.every(c=>c.passed);
  const report={format:'gg-touch-host-self-test/1',passed,cases:checks,scope:'synthetic_fake_bridge_only',device:'not_run',wasm:'not_run'};
  document.getElementById('report').textContent=JSON.stringify(report);
  document.body.dataset.result=passed?'pass':'fail';
})();
