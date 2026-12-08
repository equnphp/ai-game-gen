// Web Audio 宿主适配器的 ES 模块入口。
// 核心实现为双模式文件（无 import/export），这里按 ES 模块约定对外导出工厂。
import './webaudio-host.core.js';

export const createWebAudioHost = globalThis.WebAudioHost.createWebAudioHost;
export default createWebAudioHost;
