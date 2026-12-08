// H5 WebAudio 开发版（profile gg-wasm32-graph1-webaudio-pcm-dev-1）启动脚本。
// 经典脚本：无 import/export、无 eval/new Function、无内联脚本；加载顺序见 index.template.html。
// 职责：读取并核验 game-config.json 与全部资源 → 编译并实例化 WASM 胶水 →
// resource.read 1.0 由资源表应答 → Host IO 1.1 全部交给 WebAudioHost.createWebAudioHost().handleMessage →
// rAF 泵循环、键盘输入与页面生命周期。任何失败停在 FAILED，不抛未捕获异常。
(() => {
  'use strict';
  const canvas = document.querySelector('#game-canvas');
  const status = document.querySelector('#game-status');
  const startButton = document.querySelector('#game-start');
  const encoder = new TextEncoder();
  const decoder = new TextDecoder('utf-8', {fatal: true});
  const base = new URL('.', location.href);
  const ensure = (test, code) => { if (!test) throw new Error(code); };
  const hashPattern = /^sha256:[0-9a-f]{64}$/;
  const uuidPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/;
  const configLimit = 8388608;      // game-config.json 上限 8 MiB。
  const packageBudget = 268435456;  // wasm+manifest+blocks 总字节预算 256 MiB。
  const queueEntries = 256;         // ggHostBridge 队列条数上限（同 PNG 路线）。
  const queueBytes = 8388608;       // ggHostBridge 队列字节上限。
  // Host IO 1.1 只接受这八个方法，其余一律在进入适配器之前拒绝。
  const audioMethods = new Set(['host.describe', 'audio.buffer.load', 'audio.buffer.release',
    'audio.voice.start', 'audio.voice.pause', 'audio.voice.resume', 'audio.voice.stop', 'host.runtime.release']);
  const blockTypes = new Map([
    ['graph_ir', 'application/vnd.gamegen.ir+json'],
    ['asset', 'audio/wav'],
    ['audio_pcm', 'application/octet-stream'],
  ]);

  // 静态站点可挂载在子目录；资源永不接受外站、重定向或向上越出包目录。（同 PNG 路线）
  async function readFile(path, limit, digest) {
    ensure(/^[a-zA-Z0-9_./-]+$/.test(path) && !path.split('/').some(s => !s || s === '.' || s === '..'), 'RESOURCE_PATH');
    const response = await fetch(new URL(path, base), {mode: 'same-origin', credentials: 'omit', redirect: 'error'});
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
      const hex = Array.from(hash, n => n.toString(16).padStart(2, '0')).join('');
      ensure('sha256:' + hex === digest, 'RESOURCE_HASH');
    }
    return data;
  }

  // 与 WASM 的同步邻界：submit/result 拷贝、complete 完成包入队（同 PNG 路线）。
  function transport(module) {
    function bytes(data, operation) {
      const ptr = module._gg_game_alloc(data.length);
      ensure(ptr !== 0, 'GAME_ALLOC');
      try { module.HEAPU8.set(data, ptr); return operation(ptr, data.length); }
      finally { module._gg_game_free(ptr); }
    }
    function rpc(method, params) {
      const requestId = crypto.randomUUID();
      const wire = encoder.encode(JSON.stringify({protocolVersion: '1.1', requestId, method, params}));
      ensure(bytes(wire, (p, n) => module._gg_game_submit(p, n)) === 0, 'GAME_SUBMIT');
      try {
        const n = module._gg_game_result_size();
        ensure(n > 0 && n <= 8388608, 'GAME_RESULT_SIZE');
        const ptr = module._gg_game_alloc(n);
        ensure(ptr !== 0, 'GAME_ALLOC');
        try {
          ensure(module._gg_game_result_copy(ptr, n) === n, 'GAME_RESULT_COPY');
          const reply = JSON.parse(decoder.decode(module.HEAPU8.slice(ptr, ptr + n)));
          ensure(reply.requestId === requestId && reply.protocolVersion === '1.1', 'GAME_REPLY');
          ensure(reply.ok === true, reply.error?.code || 'GAME_REPLY');
          return reply.data;
        } finally { module._gg_game_free(ptr); }
      } finally { module._gg_game_result_release(); }
    }
    return {rpc, complete(reply) {
      ensure(bytes(encoder.encode(JSON.stringify(reply)), (p, n) => module._gg_game_complete(p, n)) === 0, 'RESOURCE_COMPLETION');
    }};
  }

  // resource.read 1.0：按资源表（manifest/block）做同源应答，base64 分块编码（同 PNG 路线）。
  function serve(packet, id, resources, complete) {
    const req = JSON.parse(decoder.decode(packet)), p = req.params;
    const identity = {protocolVersion: '1.0', epoch: req.epoch, runtimeId: req.runtimeId, requestId: req.requestId};
    ensure(req.method === 'resource.read' && p.artifactId === id && req.protocolVersion === '1.0', 'RESOURCE_REQUEST');
    const resource = resources.get(p.hash);
    if (!resource || resource.kind !== p.resourceKind) {
      complete({...identity, ok: false, error: {code: 'NOT_FOUND', messageKey: 'resource.NOT_FOUND', retryable: false}});
      return;
    }
    const off = Number(p.offset);
    ensure(Number.isSafeInteger(off) && off >= 0 && off <= resource.bytes.length &&
      Number.isInteger(p.maxBytes) && p.maxBytes > 0 && p.maxBytes <= 1048576, 'RESOURCE_RANGE');
    const view = resource.bytes.subarray(off, off + p.maxBytes), parts = [];
    for (let i = 0; i < view.length; i += 16384) parts.push(String.fromCharCode(...view.subarray(i, i + 16384)));
    complete({...identity, ok: true, data: {offset: p.offset, decodedBytes: view.length, base64: btoa(parts.join('')), eof: off + view.length === resource.bytes.length}});
  }

  // 键盘输入：只接受 inputMaps 里 device==='keyboard' 的绑定，其它来源在准备阶段报缺口（同 PNG 路线）。
  function keyboardInput(bundle) {
    const active = new Set(), watched = new Set(), byPlayer = new Map(), previous = new Map();
    for (const entity of Object.values(bundle.scene.entities)) for (const component of Object.values(entity.components)) {
      if (component.type !== 'input.controller' || !component.enabled) continue;
      const player = component.data.player, actions = byPlayer.get(player) || new Map();
      for (const [id, action] of Object.entries(bundle.inputMaps[component.data.map.id].actions)) {
        for (const {device, control} of action.bindings) {
          ensure(device === 'keyboard' && /^key\/[A-Za-z0-9]+(?:\/[xy])?$/.test(control), 'H5_INPUT_DEVICE_UNSUPPORTED');
          watched.add(control.split('/')[1]);
        }
        actions.set(id, action);
      }
      byPlayer.set(player, actions);
    }
    function key(event, pressed) {
      if (!watched.has(event.code) || event.isComposing) return;
      event.preventDefault();
      if (pressed) active.add(event.code); else active.delete(event.code);
    }
    const down = event => key(event, true), up = event => key(event, false);
    window.addEventListener('keydown', down);
    window.addEventListener('keyup', up);
    return {
      close() {window.removeEventListener('keydown', down); window.removeEventListener('keyup', up);},
      reset() {active.clear(); previous.clear();},
      send(rpc, runtimeId, atTick) {
        for (const [player, actions] of byPlayer) {
          const values = {};
          for (const [id, action] of actions) {
            let x = 0, y = 0, scalar = 0, pressed = false;
            for (const binding of action.bindings) {
              const [, code, axis] = binding.control.split('/');
              if (!active.has(code)) continue;
              if (axis === 'x') x += binding.scale;
              else if (axis === 'y') y += binding.scale;
              else {scalar = Math.max(scalar, binding.scale); pressed ||= binding.scale > 0;}
            }
            const length = Math.max(1, Math.hypot(x, y));
            values[id] = action.valueType === 'vec2' ? {x: x / length, y: y / length} : action.valueType === 'bool' ? pressed : Math.min(1, scalar);
          }
          const encoded = JSON.stringify(values);
          if (actions.size && previous.get(player) !== encoded) {
            rpc('runtime.input', {runtimeId, atTick, player, actions: values}); previous.set(player, encoded);
          }
        }
      }
    };
  }

  async function start() {
    // 仅安全源：https 或本机回环。
    ensure(location.protocol === 'https:' || (location.protocol === 'http:' &&
      ['localhost', '127.0.0.1', '[::1]'].includes(location.hostname)), 'ORIGIN_UNSUPPORTED');
    const Audio = window.AudioContext || window.webkitAudioContext;
    ensure(canvas && status && startButton && typeof Audio === 'function' && typeof crypto === 'object' && crypto &&
      crypto.subtle && typeof crypto.randomUUID === 'function', 'GAME_HOST_CAPABILITY_MISSING');
    ensure(typeof GameGenRuntimeFactory === 'function', 'GAME_HOST_CAPABILITY_MISSING');
    ensure(typeof WebAudioHost === 'object' && WebAudioHost &&
      typeof WebAudioHost.createWebAudioHost === 'function' && typeof WebAudioHost.canonicalJson === 'function',
      'GAME_HOST_CAPABILITY_MISSING');
    const config = JSON.parse(decoder.decode(await readFile('game-config.json', configLimit)));
    ensure(config.schema === 'gg-h5-webaudio-development-config/1' && config.targetProfileId === 'h5-v1' &&
      config.runtime.profileId === 'gg-wasm32-graph1-webaudio-pcm-dev-1' &&
      hashPattern.test(config.runtime.profileHash), 'TARGET_PROFILE');
    const entries = [config.wasm, config.manifest, ...config.blocks];
    ensure(entries.every(e => Number.isSafeInteger(e.bytes) && e.bytes > 0 && hashPattern.test(e.sha256)) &&
      entries.reduce((n, e) => n + e.bytes, 0) <= packageBudget, 'PACKAGE_BUDGET');
    const wasm = await WebAssembly.compile(await readFile(config.wasm.path, config.wasm.bytes, config.wasm.sha256));
    ensure(config.wasm.path === 'runtime/game-runtime.wasm' && config.manifest.path === 'data/runtime-bundle.json' &&
      config.artifact.manifestHash === config.manifest.sha256 && config.artifact.contentHash === config.manifest.sha256 &&
      config.artifact.bytes === String(config.manifest.bytes + config.blocks.reduce((total, block) => total + block.bytes, 0)),
    'MANIFEST_MISMATCH');
    const manifest = await readFile(config.manifest.path, config.manifest.bytes, config.manifest.sha256);
    const bundle = JSON.parse(decoder.decode(manifest));
    ensure(bundle.bundleFormat === 'gg-runtime-bundle-1.2' && bundle.runtimeProfileId === config.runtime.profileId &&
      bundle.runtimeProfileHash === config.runtime.profileHash, 'TARGET_PROFILE');
    const blockIndex = new Map();
    for (const block of bundle.blocks) {
      ensure(!blockIndex.has(block.hash) && blockTypes.get(block.purpose) === block.mediaType, 'BUNDLE_BLOCK_INVALID');
      blockIndex.set(block.hash, block);
    }
    ensure(blockIndex.size === config.blocks.length, 'BUNDLE_BLOCK_MISMATCH');
    const resources = new Map([[config.manifest.sha256, {kind: 'manifest', bytes: manifest}]]);
    // 公开配置的块顺序与包清单一致；每条路径由同一摘要确定。
    for (const [index, item] of config.blocks.entries()) {
      const block = bundle.blocks[index];
      ensure(block.hash === item.sha256 && block.bytes === String(item.bytes) &&
        item.path === 'data/blocks/' + item.sha256.slice(7) + '.bin' &&
        !resources.has(item.sha256), 'BUNDLE_BLOCK_MISMATCH');
      resources.set(item.sha256, {kind: 'block', purpose: block.purpose, bytes: await readFile(item.path, item.bytes, item.sha256)});
    }
    // 音频缓冲表：bufferKey → descriptor。provider 只从这里取规范 JSON 与 PCM 块引用。
    const audioBuffers = new Map();
    for (const row of Array.isArray(bundle.audio && bundle.audio.buffers) ? bundle.audio.buffers : []) {
      ensure(row && hashPattern.test(String(row.bufferKey || '')) && row.descriptor &&
        typeof row.descriptor === 'object' && !Array.isArray(row.descriptor) && !audioBuffers.has(row.bufferKey),
        'AUDIO_BUFFER_TABLE_INVALID');
      audioBuffers.set(row.bufferKey, row.descriptor);
    }
    // 只在同步邻界复制数据；完成包在下一次 pump 之前排队，不重入 WASM。
    let rejectInstance;
    const failed = new Promise((_, reject) => {rejectInstance = reject;});
    const queue = [];
    let queuedBytes = 0;
    const factory = GameGenRuntimeFactory({
      instantiateWasm(imports, receive) { WebAssembly.instantiate(wasm, imports).then(receive).catch(rejectInstance); return {}; },
      ggHostBridge(packet) {
        ensure(queue.length < queueEntries && queuedBytes + packet.byteLength <= queueBytes, 'HOST_QUEUE_FULL');
        queue.push(packet); queuedBytes += packet.byteLength;
      },
      print: (...args) => console.log(...args),
      printErr: (...args) => console.error(...args),
      // WASM 只由同源、验过摘要的原字节实例化；意外回落到工厂自带下载时立即拒绝。
      locateFile() { throw new Error('WASM_FALLBACK_UNAVAILABLE'); },
    });
    const module = await Promise.race([factory, failed]);
    ensure(typeof module.gg_host_webaudio_attach === 'function' && typeof module.gg_host_webaudio_loop === 'function',
      'GAME_EXPORT_MISSING');
    ensure(module._gg_game_abi_version() === 0x10001, 'GAME_ABI');
    const {rpc, complete} = transport(module);
    const desc = rpc('runtime.describe', {});
    ensure(desc.runtimeBuild === config.runtime.runtimeBuild &&
      desc.profiles.some(p => p.id === config.runtime.profileId && p.hash === config.runtime.profileHash), 'RUNTIME_IDENTITY');
    const input = keyboardInput(bundle);
    // provider：descriptor 行取自 manifest.audio.buffers（canonicalJson 的 UTF-8 字节）；
    // 块字节按 descriptor.once.chunks[index].block.hash 从资源表读取（与 serve 同源）。
    const provider = {
      async readDescriptor(bufferKey) {
        const descriptor = audioBuffers.get(bufferKey);
        ensure(descriptor, 'AUDIO_DESCRIPTOR_MISSING');
        return encoder.encode(WebAudioHost.canonicalJson(descriptor));
      },
      // 用独立包清单核对块角色与长度，保持描述符的原始投影与 bufferKey 相同。
      describeBlock(hash) {return blockIndex.get(hash);},
      async readBlock(bufferKey, index) {
        const descriptor = audioBuffers.get(bufferKey);
        ensure(descriptor, 'AUDIO_DESCRIPTOR_MISSING');
        const chunks = descriptor.once && descriptor.once.chunks;
        const chunk = chunks && chunks[index];
        ensure(chunk && chunk.block && hashPattern.test(String(chunk.block.hash || '')), 'AUDIO_BLOCK_MISSING');
        const resource = resources.get(chunk.block.hash);
        ensure(resource && resource.purpose === 'audio_pcm', 'AUDIO_BLOCK_MISSING');
        return resource.bytes;
      },
    };
    let ended = false, context, pendingAudio;
    // 同步胶水只启动一个异步 Host IO 处理。异步 send 是唯一回执入口。
    const audioBridge = {
      handle(request) {pendingAudio = audioHost.handleMessage(request); return [];},
    };
    const audioHost = WebAudioHost.createWebAudioHost({
      audioContext: () => (context = new Audio({latencyHint: 'interactive'})),
      provider,
      send(message) {if (!ended) audioBridge.complete(message);},
    });
    module.gg_host_webaudio_attach(audioBridge);
    const subscriptions = new AbortController();
    const listen = {signal: subscriptions.signal};
    let unlockPending = false, unlocked = false;
    async function gesture(event) {
      if (!event.isTrusted || startButton.disabled || unlockPending || unlocked || ended) return;
      unlockPending = true;
      try {
        const result = await audioHost.unlock();
        if (ended) return;
        unlocked = result?.ok === true && result.state === 'running';
        startButton.hidden = unlocked;
        if (!unlocked) {
          status.textContent = result?.code || 'AUDIO_CONTEXT_NOT_RUNNING';
          status.hidden = false;
        }
        schedule();
      } catch (error) {stop(error);}
      finally {unlockPending = false;}
    }
    // 可信手势：canvas 上的 pointerdown/keydown（once:false 常驻监听），开始按钮同样可解锁。
    // audio.unlocked 事件由适配器经 send 送出，这里不重复发送。
    canvas.addEventListener('pointerdown', gesture, {once: false, signal: listen.signal});
    canvas.addEventListener('keydown', gesture, {once: false, signal: listen.signal});
    startButton.addEventListener('click', gesture, {once: false, signal: listen.signal});
    let runtimeId, epoch, frame = 0, running = false, tick = '0', raf = 0, busy = false;

    async function consume(packet) {
      const request = JSON.parse(decoder.decode(packet));
      const observed = request.epoch, owner = request.runtimeId;
      ensure(uuidPattern.test(observed) && uuidPattern.test(String(request.requestId)) && owner === runtimeId &&
        (!epoch || epoch === observed), 'HOST_REQUEST_IDENTITY');
      epoch = observed;
      if (request.protocolVersion === '1.0') {
        serve(packet, config.artifact.artifactId, resources, complete);
        return;
      }
      ensure(request.protocolVersion === '1.1' && audioMethods.has(request.method), 'HOST_METHOD_UNSUPPORTED');
      // handleMessage 返回实际送出的 reply（回执已由 send 入队）或 null（被代次复核丢弃）。
      module.gg_host_webaudio_loop(audioBridge, request);
      const reply = await pendingAudio;
      if (reply) ensure(reply.requestId === request.requestId && reply.protocolVersion === '1.1', 'HOST_REPLY_IDENTITY');
    }

    function stop(error) {
      if (ended) return;
      ended = true;
      cancelAnimationFrame(raf); subscriptions.abort(); input.close();
      queue.length = 0; queuedBytes = 0;
      if (runtimeId) try {rpc('runtime.dispose', {runtimeId});} catch {}
      if (context && context.state !== 'closed') void context.close().catch(() => {});
      queue.length = 0; queuedBytes = 0;
      const code = String((error && error.message) || error || 'STOPPED');
      canvas.dataset.state = error ? 'FAILED' : 'STOPPED';
      status.dataset.state = error ? 'FAILED' : 'STOPPED';
      if (error) {status.hidden = false; status.textContent = code;}
    }

    const read = () => rpc('runtime.read', {runtimeId, readSnapshotTick: null, afterEntityId: null, readFrameId: null, limit: 1});

    function schedule() {
      if (!ended && !document.hidden && !busy && !raf) raf = requestAnimationFrame(draw);
    }

    async function draw() {
      raf = 0;
      if (ended || document.hidden) return;
      busy = true;
      try {
        // 每帧先把队列里的包逐个 await 处理完：resource.read 同步应答；Host IO 经 handleMessage。
        while (queue.length && !ended && !document.hidden) {
          const packet = queue.shift(); queuedBytes -= packet.byteLength;
          await consume(packet);
        }
        if (ended || document.hidden) return;
        if (running) input.send(rpc, runtimeId, tick);
        frame++;
        const pumped = module._gg_game_pump(frame >>> 0, Math.floor(frame / 4294967296), performance.now(), 5);
        ensure(pumped >= 0 && !(module._gg_game_pump_flags() & 4), 'GAME_PUMP');
        const page = read();
        ensure(!['FAILED', 'STOPPED'].includes(page.state),
          page.diagnostics?.at(-1)?.code || 'WORLD_' + page.state);
        if (page.state === 'READY' && unlocked) {rpc('runtime.start', {runtimeId}); running = true;}
        else running = page.state === 'RUNNING';
        tick = page.nextTick;
        canvas.dataset.tick = tick;
        canvas.dataset.state = running ? 'RUNNING' : page.state;
        if (page.state === 'READY' && startButton.disabled) {
          startButton.disabled = false;
          status.hidden = true;
        }
        if (running) status.hidden = true;
      } catch (error) {stop(error);}
      finally {busy = false; schedule();}
    }

    try {
      ({runtimeId} = rpc('runtime.create', {bundle: config.artifact, seed: '1', profileId: config.runtime.profileId}));
      // 页面生命周期：隐藏→1、恢复可见→2、失焦→3；pagehide 在 stop 里做 runtime.dispose。
      document.addEventListener('visibilitychange', () => {
        try {
          cancelAnimationFrame(raf); raf = 0; input.reset();
          ensure(module._gg_game_lifecycle(document.hidden ? 1 : 2, performance.now()) === 0, 'GAME_LIFECYCLE');
          schedule();
        } catch (error) {stop(error);}
      }, listen);
      window.addEventListener('blur', () => {
        try {
          input.reset();
          ensure(module._gg_game_lifecycle(3, performance.now()) === 0, 'GAME_LIFECYCLE');
        } catch (error) {stop(error);}
      }, listen);
      window.addEventListener('pagehide', () => stop(), listen);
      schedule();
    } catch (error) {stop(error);}
  }
  start().catch(error => {
    // 任何失败：停止泵、在 #game-status 显示错误码并标 FAILED，不抛未捕获异常。
    if (canvas) canvas.dataset.state = 'FAILED';
    if (status) {status.dataset.state = 'FAILED'; status.hidden = false; status.textContent = String((error && error.message) || error);}
  });
})();
