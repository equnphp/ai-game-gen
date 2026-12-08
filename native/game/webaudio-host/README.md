# Web Audio 宿主适配器（h5-webaudio-pcm-dev.1）

整段 F32LE PCM 在浏览器实际出声的宿主侧实现：握手、按需装载整段 PCM 进 `AudioBuffer`、
可信手势解锁 `AudioContext`、按请求调度播放、回状态与事件。实际播放只使用
`AudioBufferSourceNode → GainNode → AudioDestinationNode`。

对应 profileId `gg-wasm32-graph1-webaudio-pcm-dev-1`；Game ABI 1.1、RuntimePort 1.1、Host IO 1.1、
音频档 `gg-audio-io-1`；后端 `webaudio_f32`；timingClass `sample_scheduled`；不支持 pan/stream。
合同 schema（`host-io-1.1.schema.json`）与架构包 WAV 不在 worktree 内，字段名按本文件第 4 节的
假设实现（任务文件 TASK-c1.md 第 15 行的要求）。

## 1. 文件与用法

| 文件 | 作用 |
|---|---|
| `webaudio-host.js` | ES 模块入口，`export createWebAudioHost` |
| `webaudio-host.core.js` | 双模式实现（无 import/export，ES 模块副作用加载或经典 `<script>` 均可） |
| `webaudio-host-test.html` | 离线验收页（`OfflineAudioContext`，无需手势） |
| `self-test.js` | 自测 ES 模块入口 |
| `self-test.core.js` | 自测运行器（含纯 JS SHA-256 兜底与夹具合成） |
| `self-test-boot.js` | `file://` 兜底：浏览器拦截模块脚本时自动改用经典脚本链 |

```js
import { createWebAudioHost } from './webaudio-host.js';

const host = createWebAudioHost({
  audioContext,        // AudioContext 实例或 () => AudioContext 工厂（测试注入 OfflineAudioContext）
  provider,            // 同源资源读取：readDescriptor(bufferKey) / readBlock(bufferKey, index)，返回 ArrayBuffer/Uint8Array（可异步）
  send,                // 把 Host→WASM 的 reply/event JSON 对象交给完成包队列（经 gg_game_complete 泵回）
  now,                 // 可选：Context 时钟，默认 () => audioContext.currentTime
  crypto,              // 可选：WebCrypto subtle（或 crypto 对象），默认 self.crypto；无 subtle 时需注入等价实现
  maxResidentBytes,    // 可选：F32 驻留预算，默认 64 MiB
  maxVoices,           // 可选：活动 voice 上限，默认 64
});

// WASM 经 gg_host_bridge 发来的请求 JSON：
const reply = await host.handleMessage(request); // 返回实际送出的 reply；被代次复核丢弃时返回 null
// 可信手势里调用（点击/触控回调）：
await host.unlock();  // resume 成功且 state==="running" 后发 audio.unlocked 事件；OfflineAudioContext 直接授权
host.snapshot();      // 测试/诊断快照（含 sourceNode/onended 引用）
```

**file:// 说明**：Chrome/Edge 禁止 `file:` 页面加载模块脚本（CORS），验收页会经
`self-test-boot.js` 自动回退到经典脚本链，`file://` 直开即可运行；Firefox 的模块路径也能直开。
任意静态服务器（如 `python -m http.server`）走模块路径。无头抽查示例：
`msedge --headless=new --dump-dom --virtual-time-budget=20000 "<url>"`。

## 2. 消息字段表

信封（Host IO 1.1，与 `native/engine/audio_voices.cpp` / `native/tools/audio-dev/main.cpp` 一致）：

- 请求（WASM→Host）：`{protocolVersion:"1.1", epoch:uuid, runtimeId:uuid, requestId:uuid, method, params}`
- 回复（Host→WASM）：`{...原信封, ok:true, data}` 或 `{...原信封, ok:false, error:{code, message, retryable:false}}`
- 事件（Host→WASM）：`{protocolVersion:"1.1", epoch, runtimeId, eventSeq:"<十进制字符串>", event, data, observedAtMonotonicMs}`
- Host 私有跟踪键：`{epoch, runtimeId, audioGeneration, voiceId, sourceOrdinal, nodeGeneration}`；
  加载/解锁/释放另核 requestId；reply 绑定原 requestId/method；送出前复核捕获代次，过期丢弃；
  runtimeId 不复用；pause/resume/retrigger 换节点时 nodeGeneration 递增；同一有效 ID 的重复终态只保留一次。

| 方法 | params | 成功 data | 失败 error.code（全部登记） |
|---|---|---|---|
| `host.describe` | `{}` | `{hostIoVersion:"1.1", hostBuild, audio:{backends:["webaudio_f32"], timingClass:"sample_scheduled", unlocked, supportsPan:false, supportsStream:false}, limits:{maxPacketBytes, maxVoices, maxResidentBytes}}`；无后端时 `audio.backends=[]`、`timingClass:"unavailable"`、附 `unavailable:{code,message}`（不声称有音频可用） | 初始化失败在 `data.unavailable.code` 报实际错误（如 `AUDIO_CONTEXT_CREATE_FAILED`、`AUDIO_BACKEND_UNAVAILABLE`） |
| `audio.buffer.load` | `{artifactId, bufferKey}` | `{bufferKey, artifactId, state:"ready"|"already_ready", backend:"webaudio_f32", timingClass:"sample_scheduled", frames, channels, sampleRateHz, residentBytes, totalResidentBytes}` | `INVALID_PARAM`、`AUDIO_PCM_KEY_MISMATCH`、`AUDIO_BUFFER_DESCRIPTOR_INVALID`、`AUDIO_PCM_FORMAT`、`AUDIO_STREAM_UNSUPPORTED`、`AUDIO_PCM_CHUNK_LAYOUT`、`AUDIO_PCM_BLOCK_MISMATCH`、`AUDIO_PCM_NONFINITE_SAMPLE`、`AUDIO_PCM_RESIDENT_LIMIT`、`AUDIO_PCM_READBACK_MISMATCH`、`AUDIO_PROVIDER_FAILED`、`AUDIO_CRYPTO_UNAVAILABLE`、`AUDIO_ENCODING_MISSING`、`AUDIO_BACKEND_UNAVAILABLE`、`AUDIO_CONTEXT_CREATE_FAILED`、`AUDIO_PCM_LOAD_FAILED` |
| `audio.voice.start` | `{voiceId, sourceOrdinal, bufferKey, gain, loop, when?, offsetFrame?, pan?, nativeTransportKey?}` | 调度成功：`{voiceId, sourceOrdinal, requestId, bufferKey, when, contextTime, state:"scheduled", evidence:"web_audio_scheduled", backend:"webaudio_f32"}`；未授权：`{voiceId, requestId, state:"blocked", evidence:"gesture_required", backend:"webaudio_f32"}`（不创建节点） | `INVALID_PARAM`、`AUDIO_GAIN_RANGE`、`AUDIO_PAN_UNSUPPORTED`、`AUDIO_NATIVE_TRANSPORT_UNSUPPORTED`、`AUDIO_PCM_BUFFER_MISSING`、`AUDIO_PCM_BUFFER_EMPTY`、`VOICE_LIMIT`、`AUDIO_VOICE_START_FAILED`、`AUDIO_BACKEND_UNAVAILABLE`、`AUDIO_CONTEXT_CREATE_FAILED`、`HOST_OPERATION_FAILED` |
| `audio.voice.pause` | `{voiceId}` | `{voiceId, state:"paused"}`（幂等） | `INVALID_PARAM`、`AUDIO_VOICE_UNKNOWN`、`AUDIO_VOICE_STATE_INVALID` |
| `audio.voice.resume` | `{voiceId}` | `{voiceId, state:"scheduled", evidence:"web_audio_scheduled", backend, when, contextTime}`；未授权回 `state:"blocked", evidence:"gesture_required"` | 同上，另有 `AUDIO_PCM_BUFFER_MISSING`、`VOICE_LIMIT` |
| `audio.voice.stop` | `{voiceId, fadeOutMs?}` | `{voiceId, state:"stopped"}`（重复终态幂等） | `INVALID_PARAM`、`AUDIO_VOICE_UNKNOWN`、`AUDIO_VOICE_STATE_INVALID` |
| `audio.buffer.release` | `{bufferKey}` | `{bufferKey, state:"released", residentBytes, totalResidentBytes}`（使用该缓冲的活动 voice 主动停止，不发 ended） | `INVALID_PARAM`、`AUDIO_PCM_BUFFER_MISSING` |
| `host.runtime.release` | `{}` | `{runtimeId, state:"released", generation}`；此后该 runtimeId 的一切请求静默丢弃（该回执是唯一允许在 released 后送达的消息） | 幂等，无失败路径 |

事件（Host→WASM）：

| 事件 | data |
|---|---|
| `audio.unlocked`（可信手势 `resume()` 成功且 `state==="running"` 后发出） | `{backend:"webaudio_f32", evidence:"audio_context_running"}` |
| `audio.voice_observed`（非循环 source 自然 `onended`） | `{voiceId, sourceOrdinal, state:"ended", evidence:"web_audio_onended", positionSource:"unavailable", positionFrame:null, part:null, reasonCode:""}`；主动停止的不发 |
| `audio.voice_observed`（已调度后平台 suspend，匹配活动 voice 才发） | `state:"blocked", evidence:"context_suspended", reasonCode:"CONTEXT_SUSPENDED"` |

**禁止**：Host IO 状态只能到 `scheduled`；禁止用定时器升级为 `playing` 或发 `native_on_play`。
Web Audio 无时钟读数，位置一律填 `null` / `positionSource:"unavailable"`。

## 3. Host IO 状态与证据表

| 状态 | evidence | 来源 |
|---|---|---|
| `scheduled` | `web_audio_scheduled` | `audio.voice.start`/`resume` 回执（`start()` 成功返回） |
| `blocked` | `gesture_required` | start/resume 时未显式解锁或 Context 非 running |
| `blocked` | `context_suspended` | 已调度后 Context suspend 的事件 |
| `paused` | （无证据要求） | `audio.voice.pause` 回执 |
| `stopped` | （无证据要求） | `audio.voice.stop` 回执；stop 回执即停止确认，无 native_on_stop 事件 |
| `ended` | `web_audio_onended` | 非循环 source 自然 `onended` 事件 |
| `unavailable`（describe 的 timingClass） | — | 无后端或初始化失败 |

## 4. 实现假设（字段名自登记，正式 schema 不在 worktree）

1. **信封**照抄仓库现有实现（`audio_voices.cpp` 的 `packet()`、`audio-dev/main.cpp` 的回执/事件）；
   u64 wire 字段允许 JSON 数字或十进制字符串（`toU64` 兼容两者）。
2. **descriptor（gg-audio-pcm-1）**按 `native/engine/audio_pcm.cpp` 校验逻辑的最小子集实现：
   `descriptorVersion:"gg-audio-pcm-1"`、`format:"f32le_interleaved"`、`channels∈{1,2}`、
   `sampleRateHz∈[8000,96000]`（浏览器档收紧到 96000）、`stream:false`、
   `once:{frames, chunks:[{firstFrame, frameCount, block:{hash, bytes}}]}`（分块帧数 16384，与 native 一致）、
   `blocks:[{hash, bytes, purpose:"audio_pcm"}]`（native 里 purpose 在 bundle.blocks 表，浏览器 provider
   只有 descriptor，故把块表并入 descriptor）、`loopPolicy/envelope/intro/loop` 原样保留并校验。
   `bufferKey = sha256(规范 JSON)`：规范 JSON = 对象键递归排序后的紧凑序列化（对齐 `Json.dump`）。
3. **装载内容**为 `once` part（整段 PCM）；loop 播放即整段 AudioBuffer 循环（dev 档 fullClipLoop）。
   原始 WAV 资产块不在浏览器 provider 读取范围（provider 只有 descriptor 与 PCM 块），故
   “原始长度与 SHA-256”落在每个 PCM 块上：实际长度 == 登记 `bytes`，sha256 == 登记 `hash`。
4. **授权**：`unlock()` 由宿主页面在可信手势回调里调用（不是 HostIO 请求，无 requestId）；
   起始处要求 `unlocked==true` 且 `ctx.state==="running"`；`OfflineAudioContext` 无 running 语义，
   `unlock()` 直接授权（渲染确定、无需手势）。
5. **when/offsetFrame**：`when` 是 Context 时钟秒数（缺省=当前 `currentTime`）；
   `offsetFrame`（十进制字符串或数字）换算为 `offsetFrame / buffer.sampleRate`；
   runtime 的 `startTick` 属逻辑层信息，宿主不消费。
6. **驻留预算**按 F32 字节（帧数×声道×4）在本适配器全局累计（跨 runtime），超限回
   `AUDIO_PCM_RESIDENT_LIMIT`；成功装载的整键才计入；`release` 如数扣减。
7. **requestId 去重**：同一 runtime 内重复 requestId 静默丢弃（幂等保护）；释放后的 runtimeId
   永不复用，其后一切消息丢弃（释放回执除外）。
8. `host.describe` 无后端时的形状沿用 `native/artifact/h5/sprite-host.template` 的
   `audio:{backends:[], timingClass:"unavailable", ...}` 约定，并在 `data.unavailable` 附实际错误。

## 5. 离线验收阈值（`webaudio-host-test.html`）

1. **P01 位级搬运（P01-s16-stereo）**：16 字节交错 F32（8 kHz、2 声道、2 帧），位型依次
   `bf800000`、`3f000000`、`00000000`、`3f7ffe00`。经 provider→`audio.buffer.load` 后断言
   AudioBuffer `length=2`、`numberOfChannels=2`、`sampleRate=8000`；`copyFromChannel` 按
   声道平面读回（AudioBuffer 为平面布局：平面 0 = `bf800000`/`00000000`，平面 1 =
   `3f000000`/`3f7ffe00`），两个声道分别做 Uint32 位级比对；重复装载回 `already_ready`。
2. **P02 500 Hz 离线渲染**：页面内合成夹具（**合成夹具，正式验收以架构包 WAV 为准**）：
   48 kHz 单声道 24000 帧 = 1200 静音 + 21600 方波（±0.25、周期 96 帧） + 1200 静音。
   `source.volume(gain)=0.5`，预期混音前 ±0.25、混音后 ±0.125。稳态窗口 [3600, 20400)
   （起止静音各 1200 帧再各多留 2400 帧）阈值：频率 500 Hz ±5（过零计数）、峰值 0.125 ±0.005、
   RMS 0.125 ±0.005、最长连续非零段 ≥ 4800 帧（≥100 ms）、混音前峰值 0.25。
   另断言 describe `unlocked:false`→解锁事件 1 次→buffer.load `ready/already_ready`→
   start `scheduled/web_audio_scheduled`（start 前缺 buffer.load 会回 `AUDIO_PCM_BUFFER_MISSING`）。
3. **P03 状态与代次**：假 `state="suspended"` Context 下 start → `blocked/gesture_required`
   且 voice 数为 0（没有创建节点）；注入 `AUDIO_CONTEXT_NOT_RUNNING` 的 unlock 被拒；
   OfflineAudioContext 解锁后 start → `scheduled/web_audio_scheduled`（nodeGeneration=1）；
   pause→2、resume→3；手动调用捕获的旧 `onended`（过期代次）→ 不产生事件；stop 后其
   `onended` 不发 ended；loop=true 不发 ended；自然结束恰好一次 ended
   （`positionSource="unavailable"`、`positionFrame=null`、`part=null`），重复终态只保留一次；
   `host.runtime.release` 后迟到回调丢弃、后续请求整体丢弃；eventSeq 单调递增。
4. **P04 报告契约**：每项形如 `{id, pass, measured, expected}`；任何一项失败整页标红
   （`body[data-result="fail"]` + 红色描边），报告同时写入 `<pre id="report">` 与 `console.log`。

## 6. 未验项（诚实清单）

- **真实浏览器手势解锁**：自测用 `OfflineAudioContext` 与注入 `state="suspended"` 的假 Context
  替代；真实 `AudioContext.resume()` 的用户手势路径（iOS/Chrome 自动播放策略）未在真机上验证。
- **实际设备出声**：需要系统回录（如虚拟声卡环路 + 采样比对）或人工听辨，本验收页只用
  `OfflineAudioContext` 验证渲染数据，不验证扬声器。
- **架构包正式夹具**：`playback-500hz.wav` 与 `host-io-1.1.schema.json` 不在 worktree 内；
  P02 使用页面内同规格合成夹具，字段名以本文件第 4 节假设为准，正式验收需按架构包与 schema 复核。
- **并发装载**：同一 bufferKey 并发 `audio.buffer.load` 有互斥保护但未在自测中覆盖。
