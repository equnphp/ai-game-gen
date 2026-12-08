// Emscripten仅导入复制后的有界消息；异步Host逻辑不得保存线性内存指针或重入Module。
addToLibrary({
  gg_host_bridge: function(pointer, bytes) {
    if (bytes <= 0 || bytes > 2097152 || typeof Module.ggHostBridge !== 'function') {
      abort('GAME_HOST_BRIDGE_UNAVAILABLE');
    }
    var copy = HEAPU8.slice(pointer, pointer + bytes);
    Module.ggHostBridge(copy);
  },
  // GG_GAME_WEBAUDIO_PCM 开发档的 gg_game_complete 宿主循环：下面三个导出只做复制与排队，
  // 不实现任何音频逻辑；createWebAudioHost({audioContext, provider, send, now, crypto}) 由
  // webaudio-host/webaudio-host.js 提供（TODO: 该文件由并行任务合入后，模板按 attach 接线）。
  // 单条回执/事件入队：复制进调用方存活的槽，立即返回；消费只发生在 gg_game_pump。
  gg_host_webaudio_dispatch: function(packet) {
    if (!(packet instanceof Uint8Array) || packet.length <= 0 || packet.length > 2097152 ||
        typeof Module._gg_game_alloc !== 'function' || typeof Module._gg_game_complete !== 'function' ||
        typeof Module._gg_game_free !== 'function' || !Module.HEAPU8) {
      abort('GAME_HOST_BRIDGE_UNAVAILABLE');
    }
    var slot = Module._gg_game_alloc(packet.length);
    if (!slot) abort('GAME_HOST_BRIDGE_UNAVAILABLE');
    Module.HEAPU8.set(packet, slot);
    var status = Module._gg_game_complete(slot, packet.length);
    Module._gg_game_free(slot);
    if (status !== 0) abort('GAME_HOST_COMPLETE_REJECTED');
  },
  // 同步 handle 的产出循环：handle(message) 返回的 reply|event 列表逐条排队。
  gg_host_webaudio_loop: function(webaudioHost, message) {
    if (!webaudioHost || typeof webaudioHost.handle !== 'function') abort('GAME_HOST_BRIDGE_UNAVAILABLE');
    var outputs = webaudioHost.handle(message);
    if (!outputs) return;
    var encoder = new TextEncoder();
    for (var i = 0; i < outputs.length; ++i) {
      gg_host_webaudio_dispatch(encoder.encode(JSON.stringify(outputs[i])));
    }
  },
  // attach：给 createWebAudioHost 实例装上 complete 回调；异步产出只经此入队。
  gg_host_webaudio_attach: function(webaudioHost) {
    if (!webaudioHost) abort('GAME_HOST_BRIDGE_UNAVAILABLE');
    var encoder = new TextEncoder();
    webaudioHost.complete = function(packet) {
      gg_host_webaudio_dispatch(encoder.encode(JSON.stringify(packet)));
    };
  }
});
