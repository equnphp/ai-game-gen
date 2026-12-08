// Web Audio 宿主适配器核心（合同要点见 TASK-c1.md：h5-webaudio-pcm-dev.1 / Host IO 1.1 / 音频档 gg-audio-io-1）。
// 双模式实现：不含 import/export 语法，既能作为 ES 模块副作用加载，也能在 file:// 下作为经典 <script> 加载。
// 只使用原生浏览器 API：Web Audio、WebCrypto、TextEncoder/TextDecoder，无框架、无构建工具。
// profileId gg-wasm32-graph1-webaudio-pcm-dev-1；后端 webaudio_f32；timingClass sample_scheduled；不支持 pan/stream。
(() => {
'use strict';

const HOST_BUILD = 'gg-h5-webaudio-host-1';
const UUID_PATTERN = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const HASH_PATTERN = /^sha256:[0-9a-f]{64}$/;
// 与 native/engine/audio_pcm.cpp 的整段分块帧数保持一致。
const CHUNK_FRAMES = 16384;
const DEFAULT_MAX_RESIDENT_BYTES = 64 * 1024 * 1024;
const DEFAULT_MAX_VOICES = 64;
const MAX_PACKET_BYTES = 2097152;
// 回执错误码（自定部分已在 README 登记）。
const ERROR_PREFIX_OK = /^[A-Z_][A-Z_0-9]*$/;

function fail(code, message) {
  const error = new Error(message || code);
  error.code = code;
  return error;
}

function requireString(value, label) {
  if (typeof value !== 'string' || value === '') throw fail('INVALID_PARAM', label + ' 必须是非空字符串');
  return value;
}

// wire 上 u64 允许 JSON 数字或十进制字符串（与 runtime 的 std::to_string 编码一致）。
function toU64(value, label) {
  if (typeof value === 'number' && Number.isSafeInteger(value) && value >= 0) return value;
  if (typeof value === 'string' && /^[0-9]+$/.test(value)) return Number(value);
  throw fail('INVALID_PARAM', label + ' 必须是非负安全整数或十进制字符串');
}

// 规范 JSON：对象键递归排序后的紧凑序列化（与 C++ Json.dump 的键序语义对齐）。
function canonicalJson(value) {
  if (value === null || typeof value !== 'object') return JSON.stringify(value);
  if (Array.isArray(value)) return '[' + value.map(canonicalJson).join(',') + ']';
  const keys = Object.keys(value).sort();
  return '{' + keys.map(key => JSON.stringify(key) + ':' + canonicalJson(value[key])).join(',') + '}';
}

function utf8Bytes(text) {
  if (typeof TextEncoder !== 'function') throw fail('AUDIO_ENCODING_MISSING', '缺少 TextEncoder');
  return new TextEncoder().encode(text);
}

function bytesView(data) {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  throw fail('AUDIO_PROVIDER_FAILED', 'provider 必须返回 ArrayBuffer/Uint8Array');
}

function hostMonotonicMs() {
  return typeof performance === 'object' && performance && typeof performance.now === 'function'
    ? performance.now() : Date.now();
}

// OfflineAudioContext 判定：无手势、渲染确定，解锁语义上视为已授权。
function isOfflineContext(ctx) {
  const Offline = typeof globalThis.OfflineAudioContext === 'function' ? globalThis.OfflineAudioContext
    : (typeof globalThis.webkitOfflineAudioContext === 'function' ? globalThis.webkitOfflineAudioContext : null);
  if (!Offline) return false;
  try { return ctx instanceof Offline; } catch (error) { return false; }
}

function createWebAudioHost(options = {}) {
  if (!options || typeof options !== 'object' || Array.isArray(options)) {
    throw fail('HOST_OPTIONS_INVALID', 'options 必须是对象');
  }
  if (typeof options.send !== 'function') throw fail('HOST_SEND_MISSING', 'options.send 必须是函数');

  const send = options.send;
  const maxResidentBytes = typeof options.maxResidentBytes === 'number'
    && Number.isFinite(options.maxResidentBytes) && options.maxResidentBytes > 0
    ? options.maxResidentBytes : DEFAULT_MAX_RESIDENT_BYTES;
  const maxVoices = typeof options.maxVoices === 'number'
    && Number.isSafeInteger(options.maxVoices) && options.maxVoices > 0
    ? options.maxVoices : DEFAULT_MAX_VOICES;
  const nowOption = typeof options.now === 'function' ? options.now : null;
  const provider = options.provider && typeof options.provider === 'object' ? options.provider : null;

  // crypto 允许传 subtle 本身或包含 subtle 的 crypto 对象；缺省 self.crypto。
  function resolveSubtle(option) {
    const source = option === undefined ? (typeof self !== 'undefined' ? self.crypto : undefined) : option;
    if (!source) return null;
    if (typeof source.digest === 'function') return source;
    if (source.subtle && typeof source.subtle.digest === 'function') return source.subtle;
    return null;
  }
  const subtle = resolveSubtle(options.crypto);

  const runtimes = new Map();     // runtimeId -> runtime 记录；runtimeId 不复用。
  let contextPromise = null;      // audioContext 工厂/实例的惰性解析。
  let contextInstance = null;
  let unlocked = false;           // 真实手势授权状态（发出 audio.unlocked 后为 true）。
  let lastContextState = 'unknown';

  function now() {
    if (nowOption) {
      const value = nowOption();
      return typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : 0;
    }
    return contextInstance && typeof contextInstance.currentTime === 'number'
      && Number.isFinite(contextInstance.currentTime) ? contextInstance.currentTime : 0;
  }

  async function sha256Hex(data) {
    if (!subtle) throw fail('AUDIO_CRYPTO_UNAVAILABLE', '需要 WebCrypto subtle 计算 SHA-256');
    const digest = await subtle.digest('SHA-256', bytesView(data));
    return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('');
  }

  // 平台 suspend：只通知仍处于 scheduled 的活动 voice（匹配活动 voice 才发）。
  function onContextSuspended() {
    for (const rt of runtimes.values()) {
      if (rt.released) continue;
      for (const voice of rt.voices.values()) {
        if (voice.state !== 'scheduled') continue;
        voice.state = 'blocked';
        emitEvent(rt, rt.generation, 'audio.voice_observed', {
          voiceId: voice.voiceId, sourceOrdinal: String(voice.sourceOrdinal),
          state: 'blocked', evidence: 'context_suspended',
          positionSource: 'unavailable', positionFrame: null, part: null,
          reasonCode: 'CONTEXT_SUSPENDED',
        });
      }
    }
  }

  function watchContextState(ctx) {
    const onStateChange = () => {
      const current = typeof ctx.state === 'string' ? ctx.state : 'unknown';
      const previous = lastContextState;
      lastContextState = current;
      if (current === 'suspended' && previous === 'running') onContextSuspended();
    };
    if (typeof ctx.addEventListener === 'function') ctx.addEventListener('statechange', onStateChange);
    else ctx.onstatechange = onStateChange;
  }

  async function ensureContext() {
    if (contextInstance) return contextInstance;
    if (!contextPromise) {
      const source = options.audioContext;
      if (typeof source === 'function') contextPromise = Promise.resolve().then(() => source());
      else if (source && typeof source === 'object') contextPromise = Promise.resolve(source);
      else contextPromise = Promise.reject(fail('AUDIO_BACKEND_UNAVAILABLE', '未提供 audioContext'));
    }
    try {
      contextInstance = await contextPromise;
    } catch (error) {
      contextPromise = null; // 允许下一次重试工厂。
      throw fail('AUDIO_CONTEXT_CREATE_FAILED', 'audioContext 初始化失败: ' + String((error && error.message) || error));
    }
    if (!contextInstance || typeof contextInstance !== 'object'
      || typeof contextInstance.createBuffer !== 'function'
      || typeof contextInstance.createBufferSource !== 'function'
      || typeof contextInstance.createGain !== 'function') {
      contextInstance = null;
      throw fail('AUDIO_BACKEND_UNAVAILABLE', 'audioContext 缺少 Web Audio 基本能力');
    }
    lastContextState = typeof contextInstance.state === 'string' ? contextInstance.state : 'unknown';
    watchContextState(contextInstance);
    return contextInstance;
  }

  // 送回调（reply/event）前复核捕获的代次：runtime 释放或代次递增后一律丢弃。
  function deliver(rt, capturedGeneration, message, allowReleased = false) {
    if (!rt) return false;
    if (rt.released && !allowReleased) return false;
    if (!rt.released && rt.generation !== capturedGeneration) return false;
    try { send(message); return true; } catch (error) { return false; }
  }

  // eventSeq 是该 runtime 的 HostIO 单调序号：仅在实际送出时递增。
  function emitEvent(rt, capturedGeneration, event, data) {
    const next = rt.eventSeq + 1;
    const message = {
      protocolVersion: '1.1', epoch: rt.epoch, runtimeId: rt.runtimeId,
      eventSeq: String(next), event, data, observedAtMonotonicMs: hostMonotonicMs(),
    };
    if (deliver(rt, capturedGeneration, message)) { rt.eventSeq = next; return true; }
    return false;
  }

  function ensureRuntime(runtimeId, epoch) {
    let rt = runtimes.get(runtimeId);
    if (!rt) {
      rt = {
        runtimeId, epoch, generation: 0, released: false, eventSeq: 0,
        requestIds: new Set(), voices: new Map(), buffers: new Map(),
        pendingLoads: new Map(), residentBytes: 0,
      };
      runtimes.set(runtimeId, rt);
    }
    return rt;
  }

  function globalResidentBytes() {
    let total = 0;
    for (const rt of runtimes.values()) total += rt.residentBytes;
    return total;
  }

  // ---------- host.describe ----------

  async function describe() {
    try {
      await ensureContext();
      return {
        hostIoVersion: '1.1', hostBuild: HOST_BUILD,
        audio: {
          backends: ['webaudio_f32'], timingClass: 'sample_scheduled',
          unlocked, supportsPan: false, supportsStream: false,
        },
        limits: { maxPacketBytes: MAX_PACKET_BYTES, maxVoices, maxResidentBytes },
      };
    } catch (error) {
      // 无后端：不声称任何音频能力；报告 unavailable 与实际初始化错误。
      return {
        hostIoVersion: '1.1', hostBuild: HOST_BUILD,
        audio: {
          backends: [], timingClass: 'unavailable', unlocked: false,
          supportsPan: false, supportsStream: false,
        },
        unavailable: { code: error && error.code ? error.code : 'AUDIO_BACKEND_UNAVAILABLE',
          message: String((error && error.message) || error) },
        limits: { maxPacketBytes: MAX_PACKET_BYTES, maxVoices, maxResidentBytes },
      };
    }
  }

  // ---------- 可信手势解锁（audio.unlocked 事件） ----------

  function authorize() {
    if (unlocked) return;
    unlocked = true;
    // 解锁事件发给当前全部存活 runtime（正常运行只有一个）。
    for (const rt of runtimes.values()) {
      if (rt.released) continue;
      emitEvent(rt, rt.generation, 'audio.unlocked', {
        backend: 'webaudio_f32', evidence: 'audio_context_running',
      });
    }
  }

  async function unlock() {
    let ctx;
    try { ctx = await ensureContext(); }
    catch (error) {
      return { ok: false, code: error && error.code ? error.code : 'AUDIO_BACKEND_UNAVAILABLE',
        message: String((error && error.message) || error) };
    }
    if (isOfflineContext(ctx)) {
      // OfflineAudioContext 不需要手势，渲染结果确定，直接视为已授权。
      authorize();
      return { ok: true, offline: true };
    }
    try {
      if (ctx.state !== 'running' && typeof ctx.resume === 'function') await ctx.resume();
    } catch (error) {
      return { ok: false, code: 'AUDIO_CONTEXT_RESUME_FAILED',
        message: String((error && error.message) || error) };
    }
    if (ctx.state !== 'running') return { ok: false, code: 'AUDIO_CONTEXT_NOT_RUNNING' };
    authorize();
    return { ok: true, state: ctx.state };
  }

  // ---------- audio.buffer.load ----------

  function bufferData(rt, entry, stateLabel) {
    return {
      bufferKey: entry.bufferKey, artifactId: entry.artifactId, state: stateLabel,
      backend: 'webaudio_f32', timingClass: 'sample_scheduled',
      frames: entry.frames, channels: entry.channels, sampleRateHz: entry.sampleRateHz,
      residentBytes: entry.bytes, totalResidentBytes: rt.residentBytes,
    };
  }

  async function loadBuffer(rt, header, params) {
    const artifactId = requireString(params.artifactId, 'artifactId');
    const bufferKey = requireString(params.bufferKey, 'bufferKey');
    if (!HASH_PATTERN.test(bufferKey)) throw fail('AUDIO_PCM_KEY_MISMATCH', 'bufferKey 必须是 sha256 内容摘要');
    if (!provider || typeof provider.readDescriptor !== 'function'
      || typeof provider.readBlock !== 'function') {
      throw fail('AUDIO_PROVIDER_FAILED', 'provider 缺少 readDescriptor/readBlock');
    }
    const existing = rt.buffers.get(bufferKey);
    if (existing && existing.complete) return bufferData(rt, existing, 'already_ready');
    const pending = rt.pendingLoads.get(bufferKey);
    if (pending) {
      await pending.catch(() => undefined);
      const done = rt.buffers.get(bufferKey);
      if (done && done.complete) return bufferData(rt, done, 'already_ready');
      throw fail('AUDIO_PCM_LOAD_FAILED', '同一 bufferKey 的并发装载未成功');
    }
    const job = loadBufferJob(rt, bufferKey, artifactId);
    rt.pendingLoads.set(bufferKey, job);
    try { return await job; }
    finally { rt.pendingLoads.delete(bufferKey); }
  }

  async function loadBufferJob(rt, bufferKey, artifactId) {
    // 1) 读取并核验规范 descriptor：bufferKey == sha256(规范 JSON)。
    let descriptor;
    try {
      const descriptorBytes = bytesView(await provider.readDescriptor(bufferKey));
      descriptor = JSON.parse(new TextDecoder('utf-8').decode(descriptorBytes));
    } catch (error) {
      throw fail('AUDIO_BUFFER_DESCRIPTOR_INVALID', 'descriptor 读取或解析失败: ' + String((error && error.message) || error));
    }
    if (!descriptor || typeof descriptor !== 'object' || Array.isArray(descriptor)) {
      throw fail('AUDIO_BUFFER_DESCRIPTOR_INVALID', 'descriptor 必须是 JSON 对象');
    }
    const digest = await sha256Hex(utf8Bytes(canonicalJson(descriptor)));
    if ('sha256:' + digest !== bufferKey) {
      throw fail('AUDIO_PCM_KEY_MISMATCH', 'descriptor 规范摘要与 bufferKey 不一致');
    }
    // 2) 形状校验：F32LE 交错、1..2 声道、8000..96000 Hz、非流式。
    const channels = descriptor.channels;
    const rate = descriptor.sampleRateHz;
    if (descriptor.descriptorVersion !== 'gg-audio-pcm-1' || descriptor.format !== 'f32le_interleaved') {
      throw fail('AUDIO_PCM_FORMAT', '只接受 gg-audio-pcm-1 / f32le_interleaved');
    }
    if (channels !== 1 && channels !== 2) throw fail('AUDIO_PCM_FORMAT', '声道数只允许 1 或 2');
    if (!Number.isSafeInteger(rate) || rate < 8000 || rate > 96000) {
      throw fail('AUDIO_PCM_FORMAT', '采样率必须在 8000..96000');
    }
    if (descriptor.stream !== false) throw fail('AUDIO_STREAM_UNSUPPORTED', '该档不支持 stream');
    const once = descriptor.once;
    if (!once || typeof once !== 'object' || Array.isArray(once)) {
      throw fail('AUDIO_PCM_CHUNK_LAYOUT', 'descriptor 缺少 once part');
    }
    const frames = toU64(once.frames, 'once.frames');
    // 3) 块表：purpose 必须 audio_pcm，登记长度与实际一致。
    const blockTable = new Map();
    for (const row of Array.isArray(descriptor.blocks) ? descriptor.blocks : []) {
      if (!row || typeof row !== 'object' || !HASH_PATTERN.test(String(row.hash || ''))) {
        throw fail('AUDIO_PCM_BLOCK_MISMATCH', 'blocks 表存在非法行');
      }
      blockTable.set(row.hash, row);
    }
    const chunks = Array.isArray(once.chunks) ? once.chunks : null;
    if (!chunks) throw fail('AUDIO_PCM_CHUNK_LAYOUT', 'once.chunks 必须是数组');
    let offset = 0;
    const plan = [];
    for (const chunk of chunks) {
      const firstFrame = toU64(chunk && chunk.firstFrame, 'chunk.firstFrame');
      const frameCount = toU64(chunk && chunk.frameCount, 'chunk.frameCount');
      if (firstFrame !== offset || frameCount !== Math.min(CHUNK_FRAMES, frames - offset)) {
        throw fail('AUDIO_PCM_CHUNK_LAYOUT', '块顺序或块大小不符合规范分块');
      }
      const blockBytes = frameCount * channels * 4;
      const reference = chunk.block;
      if (!reference || typeof reference !== 'object' || !HASH_PATTERN.test(String(reference.hash || ''))) {
        throw fail('AUDIO_PCM_BLOCK_MISMATCH', 'chunk.block 引用非法');
      }
      const row = blockTable.get(reference.hash);
      if (!row || row.purpose !== 'audio_pcm'
        || toU64(row.bytes, 'blocks.bytes') !== blockBytes
        || toU64(reference.bytes, 'block.bytes') !== blockBytes) {
        throw fail('AUDIO_PCM_BLOCK_MISMATCH', '块登记（purpose/bytes）与引用不一致');
      }
      plan.push({ hash: reference.hash, bytes: blockBytes, firstFrame: offset, frameCount });
      offset += frameCount;
    }
    if (offset !== frames) throw fail('AUDIO_PCM_CHUNK_LAYOUT', '块未恰好覆盖全部帧');
    // 4) 驻留预算：F32 字节全局（适配器级）累计，超限失败。
    const totalBytes = frames * channels * 4;
    if (globalResidentBytes() + totalBytes > maxResidentBytes) {
      throw fail('AUDIO_PCM_RESIDENT_LIMIT', '超出 F32 驻留预算 ' + maxResidentBytes + ' 字节');
    }
    // 5) 逐块读取：长度与 SHA-256 必须与登记一致。
    const parts = [];
    for (const item of plan) {
      const raw = bytesView(await provider.readBlock(bufferKey, parts.length));
      if (raw.length !== item.bytes) {
        throw fail('AUDIO_PCM_BLOCK_MISMATCH', '块实际长度与登记不一致');
      }
      const blockDigest = await sha256Hex(raw);
      if ('sha256:' + blockDigest !== item.hash) {
        throw fail('AUDIO_PCM_BLOCK_MISMATCH', '块 SHA-256 与登记不一致');
      }
      parts.push(raw);
    }
    // 6) 零帧：登记空键即可，不建零长 AudioBuffer。
    let buffer = null;
    if (frames > 0) {
      const pcm = new Uint8Array(totalBytes);
      let cursor = 0;
      for (const raw of parts) { pcm.set(raw, cursor); cursor += raw.length; }
      const view = new DataView(pcm.buffer);
      const planeCount = channels;
      const planes = [];
      for (let ch = 0; ch < planeCount; ++ch) planes.push(new Float32Array(Number(frames)));
      for (let frame = 0; frame < Number(frames); ++frame) {
        for (let ch = 0; ch < planeCount; ++ch) {
          const sample = view.getFloat32((frame * channels + ch) * 4, true); // F32LE 交错
          if (!Number.isFinite(sample)) {
            throw fail('AUDIO_PCM_NONFINITE_SAMPLE', '样本含 NaN/Infinity（帧 ' + frame + ' 声道 ' + ch + '）');
          }
          planes[ch][frame] = sample;
        }
      }
      const ctx = await ensureContext();
      buffer = ctx.createBuffer(channels, Number(frames), rate);
      for (let ch = 0; ch < planeCount; ++ch) buffer.copyToChannel(planes[ch], ch);
      // 位级反向读回比对：copyFromChannel 逐一 Uint32 比对，不等即 failed。
      for (let ch = 0; ch < planeCount; ++ch) {
        const roundTrip = new Float32Array(Number(frames));
        buffer.copyFromChannel(roundTrip, ch);
        const written = new Uint32Array(planes[ch].buffer);
        const readBack = new Uint32Array(roundTrip.buffer);
        for (let i = 0; i < readBack.length; ++i) {
          if (written[i] !== readBack[i]) {
            throw fail('AUDIO_PCM_READBACK_MISMATCH', 'AudioBuffer 反向读回与源位型不一致');
          }
        }
      }
    }
    const entry = {
      bufferKey, artifactId, frames, channels, sampleRateHz: rate,
      bytes: totalBytes, buffer, complete: true,
    };
    rt.buffers.set(bufferKey, entry);
    rt.residentBytes += totalBytes;
    return bufferData(rt, entry, 'ready');
  }

  // ---------- voice 控制 ----------

  function activeVoiceCount(rt) {
    let count = 0;
    for (const voice of rt.voices.values()) {
      if (voice.state === 'scheduled' || voice.state === 'paused' || voice.state === 'blocked') ++count;
    }
    return count;
  }

  function requireAuthorized(ctx) {
    // 有效显式解锁 + Context 正在运行（OfflineAudioContext 无 running 语义，视为满足）。
    const offline = isOfflineContext(ctx);
    if (!unlocked || (!offline && ctx.state !== 'running')) return false;
    return true;
  }

  // 停掉旧节点并递增 nodeGeneration：旧节点的 onended 从此按过期代次丢弃。
  function disposeNodeProactively(voice) {
    voice.nodeGeneration += 1;
    const node = voice.sourceNode;
    voice.sourceNode = null;
    if (node) {
      try { node.onended = null; } catch (error) {}
      try { node.stop(); } catch (error) {}
      try { node.disconnect(); } catch (error) {}
    }
    if (voice.gainNode) {
      try { voice.gainNode.disconnect(); } catch (error) {}
      voice.gainNode = null;
    }
  }

  // 构造捕获代次的 onended：自然结束才发 ended；主动停止/换节点/循环/重复终态一律丢弃。
  function makeOnended(rt, voice) {
    const captured = {
      runtimeId: rt.runtimeId, generation: voice.generation, voiceId: voice.voiceId,
      sourceOrdinal: voice.sourceOrdinal, nodeGeneration: voice.nodeGeneration, loop: voice.loop,
    };
    return function onended() {
      const current = runtimes.get(captured.runtimeId);
      if (!current || current.released || current.generation !== captured.generation) return;
      const live = current.voices.get(captured.voiceId);
      if (!live || live.nodeGeneration !== captured.nodeGeneration) return;
      if (live.proactiveStopped || live.terminalEmitted) return;
      if (captured.loop) return; // 循环源没有自然结束。
      live.terminalEmitted = true;
      live.state = 'ended';
      emitEvent(current, captured.generation, 'audio.voice_observed', {
        voiceId: captured.voiceId, sourceOrdinal: String(live.sourceOrdinal),
        state: 'ended', evidence: 'web_audio_onended',
        positionSource: 'unavailable', positionFrame: null, part: null, reasonCode: '',
      });
    };
  }

  function buildVoiceNodes(ctx, entry, gain, loop) {
    let sourceNode = null;
    let gainNode = null;
    try {
      gainNode = ctx.createGain();
      gainNode.gain.value = gain;
      sourceNode = ctx.createBufferSource();
      sourceNode.buffer = entry.buffer;
      sourceNode.loop = loop;
      sourceNode.connect(gainNode);
      gainNode.connect(ctx.destination);
    } catch (error) {
      if (sourceNode) { try { sourceNode.disconnect(); } catch (ignored) {} }
      if (gainNode) { try { gainNode.disconnect(); } catch (ignored) {} }
      throw fail('AUDIO_VOICE_START_FAILED', '增益链/节点构建失败: ' + String((error && error.message) || error));
    }
    return { sourceNode, gainNode };
  }

  function startSourceNode(rt, voice, startAt) {
    try {
      voice.sourceNode.start(startAt, voice.offsetSeconds);
    } catch (error) {
      try { voice.sourceNode.disconnect(); } catch (ignored) {}
      try { voice.gainNode.disconnect(); } catch (ignored) {}
      throw fail('AUDIO_VOICE_START_FAILED', 'start() 抛错: ' + String((error && error.message) || error));
    }
    voice.sourceNode.onended = makeOnended(rt, voice);
  }

  async function voiceStart(rt, header, params) {
    const voiceId = requireString(params.voiceId, 'voiceId');
    const ctx = await ensureContext();
    // 授权检查在前：未解锁或非 running 时不得创建任何节点。
    if (!requireAuthorized(ctx)) {
      return {
        voiceId, requestId: header.requestId,
        state: 'blocked', evidence: 'gesture_required', backend: 'webaudio_f32',
      };
    }
    const sourceOrdinal = toU64(params.sourceOrdinal, 'sourceOrdinal');
    const bufferKey = requireString(params.bufferKey, 'bufferKey');
    const loop = params.loop === true;
    if (typeof params.gain !== 'number' || !Number.isFinite(params.gain)
      || params.gain < 0 || params.gain > 16) {
      throw fail('AUDIO_GAIN_RANGE', 'gain 必须是 0..16 的有限数值');
    }
    const gain = params.gain;
    let when = null;
    if (params.when !== undefined && params.when !== null) {
      if (typeof params.when !== 'number' || !Number.isFinite(params.when) || params.when < 0) {
        throw fail('INVALID_PARAM', 'when 必须是非负有限数字');
      }
      when = params.when;
    }
    const offsetFrame = params.offsetFrame === undefined || params.offsetFrame === null
      ? 0 : toU64(params.offsetFrame, 'offsetFrame');
    if (params.pan !== undefined && params.pan !== null && toU64(params.pan, 'pan') !== 0) {
      throw fail('AUDIO_PAN_UNSUPPORTED', '该档不支持 pan');
    }
    if (params.nativeTransportKey !== undefined && params.nativeTransportKey !== null) {
      throw fail('AUDIO_NATIVE_TRANSPORT_UNSUPPORTED', '该档不支持 native 传输');
    }
    const entry = rt.buffers.get(bufferKey);
    if (!entry || !entry.complete) throw fail('AUDIO_PCM_BUFFER_MISSING', 'bufferKey 尚未装载');
    if (!entry.buffer) throw fail('AUDIO_PCM_BUFFER_EMPTY', '零帧缓冲没有可播放的节点');
    if (offsetFrame > entry.frames) throw fail('INVALID_PARAM', 'offsetFrame 超出缓冲帧数');
    if (activeVoiceCount(rt) >= maxVoices) throw fail('VOICE_LIMIT', '活动 voice 数已达上限');
    // retrigger：同 voiceId 再次 start 视为换节点，nodeGeneration 递增。
    const prior = rt.voices.get(voiceId);
    const nodeGeneration = prior ? prior.nodeGeneration + 1 : 1;
    if (prior && prior.sourceNode) disposeNodeProactively(prior);
    const startAt = when === null ? now() : when;
    const voice = {
      voiceId, sourceOrdinal, bufferKey, gain, loop,
      generation: rt.generation, nodeGeneration,
      state: 'scheduled', proactiveStopped: false, terminalEmitted: false,
      when: startAt, offsetSeconds: entry.buffer.sampleRate > 0 ? offsetFrame / entry.buffer.sampleRate : 0,
      sourceNode: null, gainNode: null,
    };
    const nodes = buildVoiceNodes(ctx, entry, gain, loop);
    voice.sourceNode = nodes.sourceNode;
    voice.gainNode = nodes.gainNode;
    startSourceNode(rt, voice, startAt);
    rt.voices.set(voiceId, voice);
    return {
      voiceId, sourceOrdinal: String(sourceOrdinal), requestId: header.requestId,
      bufferKey, when: startAt, contextTime: now(),
      state: 'scheduled', evidence: 'web_audio_scheduled', backend: 'webaudio_f32',
    };
  }

  async function voicePause(rt, header, params) {
    const voiceId = requireString(params.voiceId, 'voiceId');
    const voice = rt.voices.get(voiceId);
    if (!voice) throw fail('AUDIO_VOICE_UNKNOWN', 'voiceId 未知');
    if (voice.state === 'paused') return { voiceId, state: 'paused' }; // 幂等。
    if (voice.state !== 'scheduled' && voice.state !== 'blocked') {
      throw fail('AUDIO_VOICE_STATE_INVALID', '只有 scheduled/blocked 的 voice 可以 pause');
    }
    disposeNodeProactively(voice); // 停节点并记 nodeGeneration+1。
    voice.state = 'paused';
    return { voiceId, state: 'paused' };
  }

  async function voiceResume(rt, header, params) {
    const voiceId = requireString(params.voiceId, 'voiceId');
    const voice = rt.voices.get(voiceId);
    if (!voice) throw fail('AUDIO_VOICE_UNKNOWN', 'voiceId 未知');
    if (voice.state === 'scheduled') {
      return { voiceId, state: 'scheduled', evidence: 'web_audio_scheduled', backend: 'webaudio_f32' }; // 幂等。
    }
    if (voice.state !== 'paused' && voice.state !== 'blocked') {
      throw fail('AUDIO_VOICE_STATE_INVALID', '只有 paused/blocked 的 voice 可以 resume');
    }
    const ctx = await ensureContext();
    if (!requireAuthorized(ctx)) {
      return { voiceId, state: 'blocked', evidence: 'gesture_required', backend: 'webaudio_f32' };
    }
    const entry = rt.buffers.get(voice.bufferKey);
    if (!entry || !entry.complete || !entry.buffer) {
      throw fail('AUDIO_PCM_BUFFER_MISSING', '缓冲已释放，无法 resume');
    }
    if (activeVoiceCount(rt) >= maxVoices) throw fail('VOICE_LIMIT', '活动 voice 数已达上限');
    // resume 重建节点（新 nodeGeneration）：递增后旧节点的迟到 onended 自动过期。
    voice.nodeGeneration += 1;
    const nodes = buildVoiceNodes(ctx, entry, voice.gain, voice.loop);
    voice.sourceNode = nodes.sourceNode;
    voice.gainNode = nodes.gainNode;
    const startAt = now();
    startSourceNode(rt, voice, startAt);
    voice.state = 'scheduled';
    return {
      voiceId, state: 'scheduled', evidence: 'web_audio_scheduled', backend: 'webaudio_f32',
      when: startAt, contextTime: now(),
    };
  }

  async function voiceStop(rt, header, params) {
    const voiceId = requireString(params.voiceId, 'voiceId');
    const fadeOutMs = params.fadeOutMs === undefined || params.fadeOutMs === null
      ? 0 : toU64(params.fadeOutMs, 'fadeOutMs');
    const voice = rt.voices.get(voiceId);
    if (!voice) throw fail('AUDIO_VOICE_UNKNOWN', 'voiceId 未知');
    if (voice.state === 'stopped' || voice.state === 'ended') {
      // 重复终态只保留一次：幂等回执，不再发事件。
      return { voiceId, state: 'stopped' };
    }
    if (voice.state !== 'scheduled' && voice.state !== 'paused' && voice.state !== 'blocked') {
      throw fail('AUDIO_VOICE_STATE_INVALID', '只有 scheduled/paused/blocked 的 voice 可以 stop');
    }
    // 主动结束：标记主动停止，onended 不再当自然结束。
    voice.proactiveStopped = true;
    voice.terminalEmitted = true;
    voice.state = 'stopped';
    const node = voice.sourceNode;
    if (node) {
      try { node.onended = null; } catch (error) {}
      try { node.stop(fadeOutMs > 0 ? now() + fadeOutMs / 1000 : 0); } catch (error) {
        try { node.stop(); } catch (ignored) {}
      }
    }
    if (voice.gainNode) { try { voice.gainNode.disconnect(); } catch (error) {} voice.gainNode = null; }
    if (node) { try { node.disconnect(); } catch (error) {} }
    voice.sourceNode = null;
    return { voiceId, state: 'stopped' };
  }

  // ---------- 释放 ----------

  async function bufferRelease(rt, header, params) {
    const bufferKey = requireString(params.bufferKey, 'bufferKey');
    const entry = rt.buffers.get(bufferKey);
    if (!entry) throw fail('AUDIO_PCM_BUFFER_MISSING', 'bufferKey 未登记');
    // 使用该缓冲的活动 voice 全部主动停止，不发 ended。
    for (const voice of rt.voices.values()) {
      if (voice.bufferKey !== bufferKey) continue;
      if (voice.state !== 'scheduled' && voice.state !== 'paused' && voice.state !== 'blocked') continue;
      voice.proactiveStopped = true;
      voice.terminalEmitted = true;
      disposeNodeProactively(voice);
      voice.state = 'stopped';
    }
    rt.buffers.delete(bufferKey);
    rt.residentBytes -= entry.bytes;
    return {
      bufferKey, state: 'released', residentBytes: entry.bytes,
      totalResidentBytes: rt.residentBytes,
    };
  }

  function runtimeRelease(rt) {
    if (rt.released) {
      return { runtimeId: rt.runtimeId, state: 'released', generation: String(rt.generation) }; // 幂等。
    }
    rt.released = true;   // runtimeId 从此不复用。
    rt.generation += 1;   // 全部捕获代次立即过期。
    for (const voice of rt.voices.values()) {
      const node = voice.sourceNode;
      if (node) {
        try { node.onended = null; } catch (error) {}
        try { node.stop(); } catch (error) {}
        try { node.disconnect(); } catch (error) {}
      }
      if (voice.gainNode) { try { voice.gainNode.disconnect(); } catch (error) {} }
    }
    rt.voices.clear();
    rt.buffers.clear();
    rt.residentBytes = 0;
    return { runtimeId: rt.runtimeId, state: 'released', generation: String(rt.generation) };
  }

  // ---------- 消息入口 ----------

  async function dispatch(rt, header, method, params) {
    switch (method) {
      case 'host.describe': return describe();
      case 'audio.buffer.load': return loadBuffer(rt, header, params);
      case 'audio.voice.start': return voiceStart(rt, header, params);
      case 'audio.voice.pause': return voicePause(rt, header, params);
      case 'audio.voice.resume': return voiceResume(rt, header, params);
      case 'audio.voice.stop': return voiceStop(rt, header, params);
      case 'audio.buffer.release': return bufferRelease(rt, header, params);
      case 'host.runtime.release': return runtimeRelease(rt);
      default: throw fail('HOST_METHOD_UNSUPPORTED', '未知方法 ' + method);
    }
  }

  // 处理 WASM → Host 的 JSON 信封请求；返回实际送出的 reply（被代次复核丢弃时返回 null）。
  async function handleMessage(message) {
    if (!message || typeof message !== 'object' || Array.isArray(message)) return null;
    const protocolVersion = message.protocolVersion;
    const epoch = message.epoch;
    const runtimeId = message.runtimeId;
    const requestId = message.requestId;
    const method = message.method;
    const params = message.params;
    if (protocolVersion !== '1.1'
      || typeof epoch !== 'string' || !UUID_PATTERN.test(epoch)
      || typeof runtimeId !== 'string' || !UUID_PATTERN.test(runtimeId)
      || typeof requestId !== 'string' || !UUID_PATTERN.test(requestId)
      || typeof method !== 'string' || method === ''
      || !params || typeof params !== 'object' || Array.isArray(params)) {
      return null; // 信封非法：无法绑定 reply，静默丢弃。
    }
    const found = runtimes.get(runtimeId);
    if (found && found.released) return null;                  // runtimeId 不复用：释放后一律丢弃。
    if (found && found.requestIds.has(requestId)) return null; // 同一 requestId 只处理一次。
    const rt = ensureRuntime(runtimeId, epoch);
    if (rt.epoch !== epoch) return null;                       // 同一 runtime 的 epoch 不允许漂移。
    rt.requestIds.add(requestId);
    const capturedGeneration = rt.generation;
    const header = { protocolVersion: '1.1', epoch, runtimeId, requestId, method };
    let reply;
    try {
      const data = await dispatch(rt, header, method, params);
      reply = { ...header, ok: true, data };
    } catch (error) {
      const code = error && typeof error.code === 'string' && ERROR_PREFIX_OK.test(error.code)
        ? error.code : 'HOST_OPERATION_FAILED';
      reply = {
        ...header, ok: false,
        error: { code, message: String((error && error.message) || code), retryable: false },
      };
    }
    // host.runtime.release 的回执是唯一允许在 released 之后送达的消息。
    const allowReleased = method === 'host.runtime.release';
    return deliver(rt, capturedGeneration, reply, allowReleased) ? reply : null;
  }

  // 测试/诊断快照：包含节点与 onended 引用，供离线验收手动构造迟到回调。
  function snapshot() {
    const runtimesOut = [];
    for (const rt of runtimes.values()) {
      const voices = [];
      for (const voice of rt.voices.values()) {
        voices.push({
          voiceId: voice.voiceId, sourceOrdinal: String(voice.sourceOrdinal),
          bufferKey: voice.bufferKey, loop: voice.loop, gain: voice.gain,
          when: voice.when, state: voice.state, nodeGeneration: voice.nodeGeneration,
          proactiveStopped: voice.proactiveStopped, terminalEmitted: voice.terminalEmitted,
          sourceNode: voice.sourceNode, gainNode: voice.gainNode,
          onended: voice.sourceNode ? voice.sourceNode.onended : null,
        });
      }
      const buffers = [];
      for (const buffer of rt.buffers.values()) {
        buffers.push({
          bufferKey: buffer.bufferKey, artifactId: buffer.artifactId,
          frames: buffer.frames, channels: buffer.channels,
          sampleRateHz: buffer.sampleRateHz, bytes: buffer.bytes,
          buffer: buffer.buffer, complete: buffer.complete,
        });
      }
      runtimesOut.push({
        runtimeId: rt.runtimeId, epoch: rt.epoch, released: rt.released,
        generation: rt.generation, eventSeq: rt.eventSeq,
        residentBytes: rt.residentBytes, voices, buffers,
      });
    }
    return {
      unlocked,
      contextState: contextInstance && typeof contextInstance.state === 'string'
        ? contextInstance.state : 'unknown',
      maxResidentBytes, maxVoices, runtimes: runtimesOut,
    };
  }

  return { handleMessage, unlock, snapshot };
}

const registry = typeof globalThis === 'object' ? globalThis : self;
registry.WebAudioHost = Object.freeze({ createWebAudioHost, canonicalJson });
})();
