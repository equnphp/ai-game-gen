// 无头 Chrome 独立加载 APK 触控档原始 WASM，报告只证明 ABI 冒烟。
import {readFileSync, mkdirSync, writeFileSync} from 'node:fs';
import {join, resolve} from 'node:path';
import {pathToFileURL} from 'node:url';
import {createHash, randomUUID} from 'node:crypto';
import {spawnSync} from 'node:child_process';

const build = resolve(process.argv[2] || 'native/out/wasm-apk-touch-dev/build');
const chrome = process.argv[3] || 'C:/Program Files/Google/Chrome/Application/chrome.exe';
const evidence = resolve('native/tests/touch-host/evidence', `apk-pair-${new Date().toISOString().replace(/[:.]/g,'-')}-${randomUUID().slice(0,8)}`);
mkdirSync(evidence,{recursive:true});
const pair = JSON.parse(readFileSync(join(build,'game-runtime.pair.json'),'utf8'));
for (const f of pair.files) {
  const b=readFileSync(join(build,f.name));
  if (b.length!==f.bytes || createHash('sha256').update(b).digest('hex')!==f.sha256) throw new Error(`PAIR_MISMATCH ${f.name}`);
}
const jsUrl=pathToFileURL(join(build,'game-runtime.js')).href;
const wasmUrl=pathToFileURL(join(build,'game-runtime.wasm')).href;
const page=`<!doctype html><meta charset="utf-8"><pre id="report">pending</pre>
<script src=${JSON.stringify(jsUrl)}></script><script>
(async()=>{const checks=[];const report=document.getElementById('report');
function check(id, actual, expected){const pass=JSON.stringify(actual)===JSON.stringify(expected);checks.push({id,actual,expected,pass});}
try {
 const response=await fetch(${JSON.stringify(wasmUrl)});if(!response.ok)throw Error('WASM fetch '+response.status);
 const wasm=await response.arrayBuffer();let rejectWasm;const error=new Promise((_,reject)=>rejectWasm=reject);
 const M=await Promise.race([GameGenRuntimeFactory({instantiateWasm(imports,receive){WebAssembly.instantiate(wasm,imports).then(x=>receive(x.instance)).catch(rejectWasm);return {};},ggHostBridge(){},print(){},printErr(){},locateFile(){throw Error('NO_LOCATE_FILE');}}),error]);
 check('abi',M._gg_game_abi_version(),65537);check('touch_probe',M._gg_game_touch_bridge(),1);
 const text=new TextEncoder(),decode=new TextDecoder();function withBytes(s,fn){let b=text.encode(s),p=M._gg_game_alloc(b.length);if(!p)throw Error('alloc');try{M.HEAPU8.set(b,p);return fn(p,b.length)}finally{M._gg_game_free(p)}}
 const rpc={protocolVersion:'1.1',requestId:'00000000-0000-4000-8000-000000000001',method:'runtime.describe',params:{}};
 check('describe_submit',withBytes(JSON.stringify(rpc),(p,n)=>M._gg_game_submit(p,n)),0);
 let n=M._gg_game_result_size(),p=M._gg_game_alloc(n);if(!p)throw Error('alloc result');let count=M._gg_game_result_copy(p,n);const reply=JSON.parse(decode.decode(M.HEAPU8.slice(p,p+count)));M._gg_game_free(p);M._gg_game_result_release();
 const profile=reply.data.profiles[0],pair=${JSON.stringify(pair)};check('describe_ok',reply.ok,true);check('runtimeBuild',reply.data.runtimeBuild,pair.runtimeBuild);check('profileId',profile.id,pair.profileId);check('profileHash',profile.hash,pair.profileHash);
 for(const cap of ['graph1.base.v1','host.io.1.1','render.webgl1.quad80.v1','gameplay.touch.primary.v1'])check('cap_'+cap,profile.capabilities.includes(cap),true);
 check('no_audio_cap',profile.capabilities.includes('audio.io.v1'),false);
 for(const name of ['gg_host_webaudio_dispatch','gg_host_webaudio_loop','gg_host_webaudio_attach'])check('absent_'+name,typeof M[name],'undefined');
 const id='00000000-0000-4000-8000-000000000099';const frame={schema:'gg-game-touch-frame/1',runtimeId:id,frameId:'1',surfaceGeneration:'1',surfaceToLocal:{a:1,b:0,c:0,d:1,tx:0,ty:0}};
 const pointers={schema:'gg-game-touch-pointers/1',runtimeId:id,events:[{surfaceGeneration:'1',pointerId:'1',downSerial:'1',sequence:'1',phase:'down',x:2,y:3}]};const cancel={schema:'gg-game-touch-cancel/1',runtimeId:id,surfaceGeneration:'1'};
 const invoke=(fn,packet)=>withBytes(typeof packet==='string'?packet:JSON.stringify(packet),(p,n)=>fn(p,n));
 for(const [name,fn,packet] of [['frame',M._gg_game_touch_frame,frame],['pointers',M._gg_game_touch_pointers,pointers],['cancel',M._gg_game_touch_cancel,cancel]]){
   check(name+'_invalid_json',invoke(fn,'{'),-1);check(name+'_missing',invoke(fn,{schema:packet.schema}),-1);check(name+'_null',fn(0,1),-1);check(name+'_valid_no_instance',invoke(fn,packet),-2);
 }
 check('frame_numeric_u64',invoke(M._gg_game_touch_frame,{...frame,frameId:1}),-1);check('pointer_numeric_u64',invoke(M._gg_game_touch_pointers,{...pointers,events:[{...pointers.events[0],pointerId:1}]}),-1);check('cancel_numeric_u64',invoke(M._gg_game_touch_cancel,{...cancel,surfaceGeneration:1}),-1);
 report.textContent=JSON.stringify({pass:checks.every(c=>c.pass),checks,describe:reply.data});
 }catch(e){report.textContent=JSON.stringify({pass:false,checks,error:String(e&&e.stack||e)});}
})();</script>`;
const html=join(evidence,'smoke.html');writeFileSync(html,page);
const args=['--headless=new','--disable-gpu','--disable-extensions','--disable-background-networking','--no-first-run','--no-default-browser-check','--allow-file-access-from-files',`--user-data-dir=${join(evidence,'profile')}`,'--virtual-time-budget=30000','--dump-dom',pathToFileURL(html).href];
const run=spawnSync(chrome,args,{encoding:'utf8',timeout:120000,windowsHide:true,maxBuffer:10*1024*1024});
writeFileSync(join(evidence,'dom.html'),run.stdout||'');writeFileSync(join(evidence,'stderr.log'),run.stderr||'');
const raw=(run.stdout||'').match(/<pre id="report">([\s\S]*?)<\/pre>/)?.[1];let report;
try {report=JSON.parse(raw.replaceAll('&quot;','"').replaceAll('&amp;','&').replaceAll('&lt;','<').replaceAll('&gt;','>'));}catch(e){report={pass:false,error:String(e),raw};}
writeFileSync(join(evidence,'report.json'),JSON.stringify(report,null,2));
writeFileSync(join(evidence,'command.json'),JSON.stringify({chrome,args,browserExitCode:run.status,error:String(run.error||'')},null,2));
console.log(JSON.stringify({evidence,browserExitCode:run.status,passed:report.pass,checks:report.checks?.length,failed:report.checks?.filter(x=>!x.pass),error:report.error}));
process.exit(report.pass&&run.status===0?0:1);
