// 离线验收运行器：用 OfflineAudioContext（不需要手势、渲染结果确定）走同一条适配器链。
// 双模式：不含 import/export 语法，可作为经典 <script>（file:// 兜底）或 ES 模块副作用文件加载。
// 四项：P01 位级搬运、P02 500 Hz 离线渲染、P03 状态与代次、P04 报告契约。
// 500 Hz 夹具为页面内合成（与架构包 playback-500hz.wav 同规格），正式验收以架构包 WAV 为准。
(() => {
'use strict';
const g = typeof globalThis === 'object' ? globalThis : self;
if (g.__webaudioSelfTestRan) return;
g.__webaudioSelfTestRan = true;

const encoder = typeof TextEncoder !== 'undefined' ? new TextEncoder() : null;
function utf8(text) {
  if (!encoder) throw new Error('缺少 TextEncoder');
  return encoder.encode(text);
}

// ---------- 纯 JS SHA-256 兜底：仅当 WebCrypto subtle 不可用（非安全源）时使用 ----------

function sha256Pure(bytes) {
  const K = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
  ];
  const H = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
  const rotr = (x, n) => (x >>> n) | (x << (32 - n));
  const length = bytes.length;
  const total = Math.ceil((length + 1 + 8) / 64) * 64;
  const padded = new Uint8Array(total);
  padded.set(bytes);
  padded[length] = 0x80;
  const view = new DataView(padded.buffer);
  const bitLength = length * 8;
  view.setUint32(total - 8, Math.floor(bitLength / 4294967296), false);
  view.setUint32(total - 4, bitLength >>> 0, false);
  const w = new Uint32Array(64);
  for (let base = 0; base < total; base += 64) {
    for (let i = 0; i < 16; ++i) w[i] = view.getUint32(base + i * 4, false);
    for (let i = 16; i < 64; ++i) {
      const s0 = rotr(w[i - 15], 7) ^ rotr(w[i - 15], 18) ^ (w[i - 15] >>> 3);
      const s1 = rotr(w[i - 2], 17) ^ rotr(w[i - 2], 19) ^ (w[i - 2] >>> 10);
      w[i] = (w[i - 16] + s0 + w[i - 7] + s1) >>> 0;
    }
    let a = H[0], b = H[1], c = H[2], d = H[3], e = H[4], f = H[5], gw = H[6], h = H[7];
    for (let i = 0; i < 64; ++i) {
      const S1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
      const ch = (e & f) ^ (~e & gw);
      const t1 = (h + S1 + ch + K[i] + w[i]) >>> 0;
      const S0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
      const maj = (a & b) ^ (a & c) ^ (b & c);
      const t2 = (S0 + maj) >>> 0;
      h = gw; gw = f; f = e; e = (d + t1) >>> 0;
      d = c; c = b; b = a; a = (t1 + t2) >>> 0;
    }
    H[0] = (H[0] + a) >>> 0; H[1] = (H[1] + b) >>> 0; H[2] = (H[2] + c) >>> 0; H[3] = (H[3] + d) >>> 0;
    H[4] = (H[4] + e) >>> 0; H[5] = (H[5] + f) >>> 0; H[6] = (H[6] + gw) >>> 0; H[7] = (H[7] + h) >>> 0;
  }
  const out = new Uint8Array(32);
  const outView = new DataView(out.buffer);
  for (let i = 0; i < 8; ++i) outView.setUint32(i * 4, H[i], false);
  return out;
}

function resolveSubtle() {
  if (g.crypto && g.crypto.subtle && typeof g.crypto.subtle.digest === 'function') return g.crypto.subtle;
  // 非安全源兜底：只实现 SHA-256 的 subtle.digest 形状。
  return {
    digest(algorithm, data) {
      if (algorithm !== 'SHA-256') return Promise.reject(new Error('纯 JS 兜底只支持 SHA-256'));
      try {
        const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
        return Promise.resolve(sha256Pure(bytes).buffer);
      } catch (error) { return Promise.reject(error); }
    },
  };
}

async function sha256Hex(subtle, data) {
  const bytes = data instanceof Uint8Array ? data : new Uint8Array(data);
  const digest = await subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('');
}

// ---------- 测试身份与信封 ----------

const EPOCH = '11111111-1111-4111-8111-111111111111';
const RUNTIME = '22222222-2222-4222-8222-222222222222';
const ASSET = '81100000-0000-4000-8000-0000000000a1';
const VERSION = '81100000-0000-4000-8000-0000000000a2';
const ARTIFACT = '81100000-0000-4000-8000-0000000000a3';
let requestCounter = 0;
function request(method, params) {
  requestCounter += 1;
  const id = '33333333-3333-4333-8333-' + String(requestCounter).padStart(12, '0');
  return { protocolVersion: '1.1', epoch: EPOCH, runtimeId: RUNTIME, requestId: id, method, params };
}

function createHost(options, subtle) {
  const factory = g.WebAudioHost && g.WebAudioHost.createWebAudioHost;
  if (typeof factory !== 'function') throw new Error('webaudio-host.core.js 未加载');
  return factory(Object.assign({ crypto: subtle }, options));
}

function findBuffer(host, bufferKey) {
  const rt = host.snapshot().runtimes[0];
  return rt.buffers.find(entry => entry.bufferKey === bufferKey);
}
function voiceSnapshot(host, voiceId) {
  const rt = host.snapshot().runtimes[0];
  return rt.voices.find(voice => voice.voiceId === voiceId);
}
function countEnded(sent, voiceId) {
  return sent.filter(message => message.event === 'audio.voice_observed' && message.data
    && message.data.voiceId === voiceId && message.data.state === 'ended').length;
}

// ---------- 夹具：按 gg-audio-pcm-1 形状构造 descriptor + provider ----------

async function buildFixture(subtle, spec) {
  const channels = spec.channels;
  const sampleRateHz = spec.sampleRateHz;
  const samples = spec.samples;
  const frames = samples.length / channels;
  const bytes = new Uint8Array(samples.length * 4);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < samples.length; ++i) view.setFloat32(i * 4, samples[i], true); // F32LE 交错
  const pcmHash = await sha256Hex(subtle, bytes);
  const chunks = [];
  const slices = [];
  let first = 0;
  while (first < frames) {
    const count = Math.min(16384, frames - first);
    const start = first * channels * 4;
    const byteCount = count * channels * 4;
    const slice = bytes.slice(start, start + byteCount);
    const hash = await sha256Hex(subtle, slice);
    chunks.push({ firstFrame: first, frameCount: count, block: { hash: 'sha256:' + hash, bytes: String(byteCount) } });
    slices.push(slice);
    first += count;
  }
  const descriptor = {
    channels,
    clipDocumentId: null,
    cookKey: 'sha256:' + pcmHash,
    descriptorVersion: 'gg-audio-pcm-1',
    envelope: { fadeInFrames: 0, fadeOutFrames: 0 },
    format: 'f32le_interleaved',
    intro: null,
    loop: null,
    loopPolicy: { regionStartFrame: 0, regionEndFrame: 0, crossfadeFrames: 0, fullClipLoop: false },
    once: { chunks, frames },
    sampleRateHz,
    sourceAssetId: ASSET,
    sourceAssetVersionId: VERSION,
    sourceBlobHash: 'sha256:' + pcmHash,
    sourceMetadataHash: 'sha256:' + (await sha256Hex(subtle, utf8('webaudio-host-self-test-fixture'))),
    stream: false,
  };
  const descriptorText = g.WebAudioHost.canonicalJson(descriptor);
  const bufferKey = 'sha256:' + (await sha256Hex(subtle, utf8(descriptorText)));
  const blocks = new Map(chunks.map(({block}) => [block.hash, {...block, purpose: 'audio_pcm'}]));
  const provider = {
    async readDescriptor(key) {
      if (key !== bufferKey) throw new Error('provider：未知 bufferKey');
      return utf8(descriptorText);
    },
    describeBlock(hash) {return blocks.get(hash);},
    async readBlock(key, index) {
      if (key !== bufferKey || !Number.isSafeInteger(index) || index < 0 || index >= slices.length) {
        throw new Error('provider：未知块索引');
      }
      return slices[index];
    },
  };
  return { descriptor, bufferKey, provider, bytes, frames };
}

// ---------- P01 位级搬运 ----------

async function runP01(subtle) {
  const measured = {};
  // P01-s16-stereo：交错 PCM 16 字节，四个 F32 位型依次 bf800000/3f000000/00000000/3f7ffe00（8 kHz、2 声道、2 帧）。
  const bits = [0xbf800000, 0x3f000000, 0x00000000, 0x3f7ffe00];
  const samples = new Float32Array(4);
  const bitView = new DataView(new ArrayBuffer(4));
  for (let i = 0; i < 4; ++i) {
    bitView.setUint32(0, bits[i], false);
    samples[i] = bitView.getFloat32(0, false);
  }
  const fixture = await buildFixture(subtle, { channels: 2, sampleRateHz: 8000, samples });
  const offline = new OfflineAudioContext(2, 128, 48000);
  const sent = [];
  const host = createHost({ audioContext: offline, provider: fixture.provider, send: message => sent.push(message) }, subtle);
  const reply = await host.handleMessage(request('audio.buffer.load', { artifactId: ARTIFACT, bufferKey: fixture.bufferKey }));
  measured.replyOk = Boolean(reply && reply.ok);
  measured.replyMethod = reply ? reply.method : null;
  measured.replyRequestId = reply ? reply.requestId : null;
  measured.state = reply && reply.ok ? reply.data.state : null;
  const entry = findBuffer(host, fixture.bufferKey);
  const buffer = entry ? entry.buffer : null;
  measured.length = buffer ? buffer.length : null;
  measured.numberOfChannels = buffer ? buffer.numberOfChannels : null;
  measured.sampleRate = buffer ? buffer.sampleRate : null;
  // copyFromChannel 按声道平面读回（AudioBuffer 内部为平面布局）：平面 0 = 源交错序第 1、3 个 F32，
  // 平面 1 = 第 2、4 个 F32，不是源交错顺序。
  const readBack = [];
  if (buffer) {
    for (let ch = 0; ch < 2; ++ch) {
      const plane = new Float32Array(2);
      buffer.copyFromChannel(plane, ch);
      const words = new Uint32Array(plane.buffer);
      readBack.push([words[0].toString(16).padStart(8, '0'), words[1].toString(16).padStart(8, '0')]);
    }
  }
  measured.bitsPlanes = readBack;
  measured.readbackMode = 'copyFromChannel 按声道平面读回';
  const again = await host.handleMessage(request('audio.buffer.load', { artifactId: ARTIFACT, bufferKey: fixture.bufferKey }));
  measured.repeatState = again && again.ok ? again.data.state : null;
  measured.zeroNodeCreated = Boolean(buffer);
  const expected = {
    replyOk: true, replyMethod: 'audio.buffer.load', state: 'ready', repeatState: 'already_ready',
    length: 2, numberOfChannels: 2, sampleRate: 8000, zeroNodeCreated: true,
    readbackMode: 'copyFromChannel 按声道平面读回',
    bitsPlanes: [['bf800000', '00000000'], ['3f000000', '3f7ffe00']],
  };
  const pass = measured.replyOk === true
    && measured.replyMethod === 'audio.buffer.load'
    && typeof measured.replyRequestId === 'string'
    && measured.state === 'ready'
    && measured.repeatState === 'already_ready'
    && measured.length === 2
    && measured.numberOfChannels === 2
    && measured.sampleRate === 8000
    && measured.zeroNodeCreated === true
    && measured.bitsPlanes.length === 2
    && measured.bitsPlanes[0] && measured.bitsPlanes[0][0] === 'bf800000' && measured.bitsPlanes[0][1] === '00000000'
    && measured.bitsPlanes[1] && measured.bitsPlanes[1][0] === '3f000000' && measured.bitsPlanes[1][1] === '3f7ffe00';
  return { id: 'P01-pcm-bit-exact', pass, measured, expected };
}

// ---------- P02 500 Hz 离线渲染 ----------

async function runP02(subtle) {
  const measured = {};
  // 合成夹具（与架构包 playback-500hz.wav 同规格）：48 kHz 单声道 24000 帧
  // = 1200 静音 + 21600 方波（±0.25，周期 96 帧 = 500 Hz） + 1200 静音。正式验收以架构包 WAV 为准。
  const rate = 48000;
  const total = 24000;
  const half = 48;
  const samples = new Float32Array(total);
  for (let i = 1200; i < 22800; ++i) {
    samples[i] = Math.floor((i - 1200) / half) % 2 === 0 ? 0.25 : -0.25;
  }
  const fixture = await buildFixture(subtle, { channels: 1, sampleRateHz: rate, samples });
  const offline = new OfflineAudioContext(1, total, rate);
  const sent = [];
  const host = createHost({ audioContext: offline, provider: fixture.provider, send: message => sent.push(message) }, subtle);
  const describeReply = await host.handleMessage(request('host.describe', {}));
  measured.describeBackends = describeReply && describeReply.ok ? describeReply.data.audio.backends : null;
  measured.describeUnlocked = describeReply && describeReply.ok ? describeReply.data.audio.unlocked : null;
  const unlock = await host.unlock();
  measured.unlockOk = Boolean(unlock.ok);
  measured.unlockEvents = sent.filter(message => message.event === 'audio.unlocked').length;
  // start 前必须装载 PCM，否则 audio.voice.start 回 AUDIO_PCM_BUFFER_MISSING。
  const loadReply = await host.handleMessage(request('audio.buffer.load', { artifactId: ARTIFACT, bufferKey: fixture.bufferKey }));
  measured.loadOk = Boolean(loadReply && loadReply.ok);
  measured.loadState = loadReply && loadReply.ok ? loadReply.data.state : null;
  const startReply = await host.handleMessage(request('audio.voice.start', {
    voiceId: 'v-500', sourceOrdinal: '1', bufferKey: fixture.bufferKey,
    gain: 0.5, loop: false, when: 0,
  }));
  measured.startState = startReply && startReply.ok ? startReply.data.state : null;
  measured.startEvidence = startReply && startReply.ok ? startReply.data.evidence : null;
  measured.startBackend = startReply && startReply.ok ? startReply.data.backend : null;
  const rendered = await offline.startRendering();
  // 混音前：AudioBuffer 样本峰值应为 ±0.25。
  const entry = findBuffer(host, fixture.bufferKey);
  const sourceData = entry && entry.buffer ? entry.buffer.getChannelData(0) : [];
  let prePeak = 0;
  for (let i = 0; i < sourceData.length; ++i) prePeak = Math.max(prePeak, Math.abs(sourceData[i]));
  measured.prePeak = prePeak;
  // 稳态窗口：起止静音各 1200 帧再各多留 2400 帧 → [3600, 20400)（避开起止静音与边界）。
  const w0 = 3600;
  const w1 = 20400;
  const data = rendered.getChannelData(0);
  let nonzero = 0;
  let peak = 0;
  let sumSquares = 0;
  let crossings = 0;
  let run = 0;
  let bestRun = 0;
  for (let i = w0; i < w1; ++i) {
    const x = data[i];
    const magnitude = Math.abs(x);
    if (magnitude > 0) { nonzero += 1; run += 1; if (run > bestRun) bestRun = run; } else { run = 0; }
    if (magnitude > peak) peak = magnitude;
    sumSquares += x * x;
    if (i > w0 && (data[i - 1] > 0) !== (x > 0)) crossings += 1;
  }
  const windowFrames = w1 - w0;
  const rms = Math.sqrt(sumSquares / windowFrames);
  const duration = windowFrames / rate;
  const frequency = crossings / (2 * duration);
  measured.nonzeroFrames = nonzero;
  measured.longestNonZeroRunFrames = bestRun;
  measured.peak = peak;
  measured.rms = rms;
  measured.zeroCrossings = crossings;
  measured.frequencyHz = frequency;
  const expected = {
    describeBackends: ['webaudio_f32'], describeUnlocked: false,
    unlockOk: true, unlockEvents: 1,
    loadOk: true, loadState: 'ready|already_ready',
    startState: 'scheduled', startEvidence: 'web_audio_scheduled', startBackend: 'webaudio_f32',
    prePeak: 0.25,
    nonzeroFrames: windowFrames,
    longestNonZeroRunFramesMin: 4800, // 至少连续 100 ms（48000 Hz × 0.1 s）非零
    peak: 0.125, peakTolerance: 0.005,
    rms: 0.125, rmsTolerance: 0.005,
    frequencyHz: 500, frequencyTolerance: 5,
  };
  const pass = measured.describeUnlocked === false
    && JSON.stringify(measured.describeBackends) === JSON.stringify(['webaudio_f32'])
    && measured.unlockOk === true
    && measured.unlockEvents === 1
    && measured.loadOk === true
    && (measured.loadState === 'ready' || measured.loadState === 'already_ready')
    && measured.startState === 'scheduled'
    && measured.startEvidence === 'web_audio_scheduled'
    && measured.startBackend === 'webaudio_f32'
    && Math.abs(prePeak - 0.25) <= 1e-6
    && nonzero >= windowFrames - 1
    && bestRun >= 4800
    && Math.abs(peak - 0.125) <= 0.005
    && Math.abs(rms - 0.125) <= 0.005
    && Math.abs(frequency - 500) <= 5;
  return { id: 'P02-500hz-offline-render', pass, measured, expected };
}

// ---------- P03 状态与代次 ----------

async function runP03(subtle) {
  const measured = {};
  // 场景 (a)：注入 state="suspended" 的假 Context——start 必须 blocked/gesture_required，且没有创建节点。
  const fakeContext = {
    state: 'suspended',
    createBuffer() { throw new Error('假 Context 不应建缓冲'); },
    createBufferSource() { throw new Error('假 Context 不应建节点'); },
    createGain() { throw new Error('假 Context 不应建增益'); },
  };
  const sentA = [];
  const hostA = createHost({ audioContext: fakeContext, provider: {}, send: message => sentA.push(message) }, subtle);
  const describeA = await hostA.handleMessage(request('host.describe', {}));
  measured.aDescribeUnlocked = describeA && describeA.ok ? describeA.data.audio.unlocked : null;
  const unlockA = await hostA.unlock();
  measured.aUnlockCode = unlockA.ok === false ? unlockA.code : null;
  const startA = await hostA.handleMessage(request('audio.voice.start', {
    voiceId: 'v-a', sourceOrdinal: '1', bufferKey: 'sha256:' + '0'.repeat(64), gain: 1, loop: false,
  }));
  measured.aState = startA && startA.ok ? startA.data.state : null;
  measured.aEvidence = startA && startA.ok ? startA.data.evidence : null;
  measured.aNodes = hostA.snapshot().runtimes[0].voices.length;

  // 场景 (b)-(g)：同一个 OfflineAudioContext 适配器。
  const fixture = await buildFixture(subtle, {
    channels: 1, sampleRateHz: 48000, samples: new Float32Array(480), // 10 ms 静音夹具，只看状态机
  });
  const offline = new OfflineAudioContext(1, 512, 48000);
  const sent = [];
  const host = createHost({ audioContext: offline, provider: fixture.provider, send: message => sent.push(message) }, subtle);
  await host.handleMessage(request('host.describe', {}));
  const unlock = await host.unlock();
  measured.bUnlockOk = unlock.ok === true;
  const loadReply = await host.handleMessage(request('audio.buffer.load', { artifactId: ARTIFACT, bufferKey: fixture.bufferKey }));
  measured.bLoadOk = Boolean(loadReply && loadReply.ok);
  const startVoice = (voiceId, loop) => host.handleMessage(request('audio.voice.start', {
    voiceId, sourceOrdinal: '1', bufferKey: fixture.bufferKey, gain: 1, loop,
  }));

  // (b) 解锁后 start → scheduled/web_audio_scheduled，nodeGeneration 从 1 开始。
  const startB = await startVoice('v-b', false);
  measured.bState = startB && startB.ok ? startB.data.state : null;
  measured.bEvidence = startB && startB.ok ? startB.data.evidence : null;
  measured.bNodeGeneration = voiceSnapshot(host, 'v-b') ? voiceSnapshot(host, 'v-b').nodeGeneration : null;

  // (c) pause 停节点（+1）、resume 重建节点（再 +1）；旧代次的迟到 onended 被丢弃。
  const onendedB1 = voiceSnapshot(host, 'v-b').onended;
  const pauseReply = await host.handleMessage(request('audio.voice.pause', { voiceId: 'v-b' }));
  measured.cPauseState = pauseReply && pauseReply.ok ? pauseReply.data.state : null;
  measured.cGenAfterPause = voiceSnapshot(host, 'v-b').nodeGeneration;
  const resumeReply = await host.handleMessage(request('audio.voice.resume', { voiceId: 'v-b' }));
  measured.cResumeState = resumeReply && resumeReply.ok ? resumeReply.data.state : null;
  measured.cGenAfterResume = voiceSnapshot(host, 'v-b').nodeGeneration;
  onendedB1();
  onendedB1();
  measured.cEndedForStale = countEnded(sent, 'v-b');

  // (d) stop 标记主动停止：其 onended 不再产生 ended。
  const onendedB3 = voiceSnapshot(host, 'v-b').onended;
  const stopReply = await host.handleMessage(request('audio.voice.stop', { voiceId: 'v-b' }));
  measured.dStopState = stopReply && stopReply.ok ? stopReply.data.state : null;
  onendedB3();
  measured.dEndedAfterStop = countEnded(sent, 'v-b');

  // (e) loop=true 不发 ended。
  const startE = await startVoice('v-e', true);
  measured.eState = startE && startE.ok ? startE.data.state : null;
  const onendedE = voiceSnapshot(host, 'v-e').onended;
  onendedE();
  measured.eEndedForLoop = countEnded(sent, 'v-e');

  // (f) 非循环自然结束：恰好一次 ended（positionFrame/part 为 null、positionSource=unavailable）；重复终态只保留一次。
  const startF = await startVoice('v-f', false);
  measured.fState = startF && startF.ok ? startF.data.state : null;
  const onendedF = voiceSnapshot(host, 'v-f').onended;
  onendedF();
  const fEvents = sent.filter(message => message.event === 'audio.voice_observed'
    && message.data && message.data.voiceId === 'v-f' && message.data.state === 'ended');
  measured.fFirstEnded = fEvents.length;
  measured.fEvidence = fEvents.length ? fEvents[0].data.evidence : null;
  measured.fPosition = fEvents.length
    ? [fEvents[0].data.positionSource, fEvents[0].data.positionFrame, fEvents[0].data.part] : null;
  onendedF();
  measured.fDuplicateTotal = countEnded(sent, 'v-f');
  const stopF = await host.handleMessage(request('audio.voice.stop', { voiceId: 'v-f' }));
  measured.fStopAfterEndedState = stopF && stopF.ok ? stopF.data.state : null;
  measured.fTotalAfterAll = countEnded(sent, 'v-f');

  // (g) runtime 释放后：迟到回调丢弃、后续请求整体丢弃（runtimeId 不复用）。
  const startG = await startVoice('v-g', false);
  measured.gStartOk = Boolean(startG && startG.ok);
  const onendedG = voiceSnapshot(host, 'v-g').onended;
  const releaseReply = await host.handleMessage(request('host.runtime.release', {}));
  measured.gReleaseOk = Boolean(releaseReply && releaseReply.ok);
  onendedG();
  measured.gEndedAfterRelease = countEnded(sent, 'v-g');
  const afterRelease = await host.handleMessage(request('audio.buffer.load', { artifactId: ARTIFACT, bufferKey: fixture.bufferKey }));
  measured.gRequestDropped = afterRelease === null;

  // 事件 eventSeq 必须按 runtime 单调递增。
  const seqs = sent.filter(message => message.event).map(message => Number(message.eventSeq));
  measured.eventSeqCount = seqs.length;
  measured.eventSeqsMonotonic = seqs.every((value, index) => index === 0 || value > seqs[index - 1]);
  measured.unlockEventCount = sent.filter(message => message.event === 'audio.unlocked').length;

  const expected = {
    aDescribeUnlocked: false, aUnlockCode: 'AUDIO_CONTEXT_NOT_RUNNING',
    aState: 'blocked', aEvidence: 'gesture_required', aNodes: 0,
    bUnlockOk: true, bLoadOk: true, bState: 'scheduled', bEvidence: 'web_audio_scheduled', bNodeGeneration: 1,
    cPauseState: 'paused', cGenAfterPause: 2, cResumeState: 'scheduled', cGenAfterResume: 3, cEndedForStale: 0,
    dStopState: 'stopped', dEndedAfterStop: 0,
    eState: 'scheduled', eEndedForLoop: 0,
    fState: 'scheduled', fFirstEnded: 1, fEvidence: 'web_audio_onended',
    fPosition: ['unavailable', null, null], fDuplicateTotal: 1,
    fStopAfterEndedState: 'stopped', fTotalAfterAll: 1,
    gStartOk: true, gReleaseOk: true, gEndedAfterRelease: 0, gRequestDropped: true,
    eventSeqsMonotonic: true, unlockEventCount: 1,
  };
  const pass = measured.aDescribeUnlocked === false
    && measured.aUnlockCode === 'AUDIO_CONTEXT_NOT_RUNNING'
    && measured.aState === 'blocked' && measured.aEvidence === 'gesture_required' && measured.aNodes === 0
    && measured.bUnlockOk === true && measured.bLoadOk === true
    && measured.bState === 'scheduled' && measured.bEvidence === 'web_audio_scheduled'
    && measured.bNodeGeneration === 1
    && measured.cPauseState === 'paused' && measured.cGenAfterPause === 2
    && measured.cResumeState === 'scheduled' && measured.cGenAfterResume === 3
    && measured.cEndedForStale === 0
    && measured.dStopState === 'stopped' && measured.dEndedAfterStop === 0
    && measured.eState === 'scheduled' && measured.eEndedForLoop === 0
    && measured.fState === 'scheduled' && measured.fFirstEnded === 1
    && measured.fEvidence === 'web_audio_onended'
    && JSON.stringify(measured.fPosition) === JSON.stringify(['unavailable', null, null])
    && measured.fDuplicateTotal === 1
    && measured.fStopAfterEndedState === 'stopped' && measured.fTotalAfterAll === 1
    && measured.gStartOk === true && measured.gReleaseOk === true
    && measured.gEndedAfterRelease === 0 && measured.gRequestDropped === true
    && measured.eventSeqsMonotonic === true && measured.unlockEventCount === 1;
  return { id: 'P03-state-generation', pass, measured, expected };
}

// ---------- P04 报告契约 ----------

function runP04(previousItems) {
  const measured = {
    itemCount: previousItems.length,
    ids: previousItems.map(item => item.id),
    keySets: previousItems.map(item => Object.keys(item).sort().join('+')),
  };
  const expected = {
    itemCount: 3,
    ids: ['P01-pcm-bit-exact', 'P02-500hz-offline-render', 'P03-state-generation'],
    keySets: previousItems.map(() => 'expected+id+measured+pass'),
  };
  const shapeOk = previousItems.every(item => typeof item.id === 'string'
    && typeof item.pass === 'boolean'
    && item.measured && typeof item.measured === 'object'
    && item.expected && typeof item.expected === 'object');
  const pass = shapeOk
    && previousItems.length === 3
    && expected.ids.every((id, index) => measured.ids[index] === id)
    && measured.keySets.every(keys => keys === 'expected+id+measured+pass');
  return { id: 'P04-report-contract', pass, measured, expected };
}

// ---------- 汇总与输出 ----------

async function run() {
  const subtle = resolveSubtle();
  const first = [await runP01(subtle), await runP02(subtle), await runP03(subtle)];
  return first.concat([runP04(first)]);
}

function finish(items) {
  const allPass = items.every(item => item.pass === true);
  const payload = {
    suite: 'webaudio-host-self-test',
    fixtureNote: '500 Hz 夹具为页面内合成（与架构包 playback-500hz.wav 同规格）；正式验收以架构包 WAV 为准。',
    generatedAt: new Date().toISOString(),
    allPass,
    items,
  };
  const text = JSON.stringify(payload, null, 2);
  if (typeof document !== 'undefined') {
    const pre = document.getElementById('report');
    if (pre) pre.textContent = text;
    const banner = document.getElementById('banner');
    if (banner) banner.textContent = allPass ? '全部通过（4/4）' : '存在失败项（整页标红）';
    if (document.body) document.body.setAttribute('data-result', allPass ? 'pass' : 'fail');
  }
  if (typeof console !== 'undefined' && typeof console.log === 'function') {
    console.log('[webaudio-host-self-test]', payload);
  }
  g.__webaudioSelfTestReport = payload;
  return payload;
}

run().then(finish).catch(error => {
  finish([{
    id: 'fatal', pass: false,
    measured: { message: String((error && error.stack) || error) },
    expected: { message: '四项自测全部可运行' },
  }]);
});
})();
