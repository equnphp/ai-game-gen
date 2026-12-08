// APK 主视口触控页面适配：把实际显示画布上的 PointerEvent 交给触控核心，再同步调用 WASM 私有触控桥 gg-game-touch/1。
// 经典脚本：无 import/export、无 eval/new Function、无内联脚本；加载顺序见 index.template.html。
// 画面等比居中显示，黑边不产生接触；表面替换或宿主挂起时取消旧代次，恢复后重新绑定已绘制帧。
(function (root) {
  'use strict';

  const entries = {frame: '_gg_game_touch_frame', pointers: '_gg_game_touch_pointers', cancel: '_gg_game_touch_cancel'};
  const maxU64 = (1n << 64n) - 1n;

  function createApkTouchHost(options) {
    const canvas = options && options.canvas;
    const module = options && options.module;
    if (!canvas || !module || typeof options.runtimeId !== 'string' || typeof options.onStatus !== 'function' ||
        typeof root.createGameGenTouchHost !== 'function') {
      throw new TypeError('invalid touch host options');
    }
    const runtimeId = options.runtimeId;
    const encoder = new TextEncoder();
    const listeners = [];

    // 与 WASM 的同步邻界：报文复制进调用方存活的槽，调用后立即释放；状态码原样交给触控核心。
    function invoke(name, packet) {
      const entry = module[entries[name]];
      if (typeof entry !== 'function' || !module.HEAPU8) return null;
      const wire = encoder.encode(JSON.stringify(Object.assign({}, packet, {runtimeId})));
      if (wire.length > 262144) return -1;
      const slot = module._gg_game_alloc(wire.length);
      if (!slot) return -4;
      try {
        module.HEAPU8.set(wire, slot);
        return entry.call(module, slot, wire.length);
      } finally { module._gg_game_free(slot); }
    }

    // 每次 flush 只送出一个有序接触批：启动脚本在每次普通 pump 前调用一次。
    const core = root.createGameGenTouchHost({limit: 64, onStatus: options.onStatus, call: invoke});
    let generation = 0n, frameId = '', ready = false, fresh = true;
    let logicalWidth = 0, logicalHeight = 0, sx = 0, sy = 0, tx = 0, ty = 0;
    let targetFrame = '', lastTransform = null, lastTarget = null;
    const held = new Set();

    // 先移除跟踪再释放捕获，避免同步 lostpointercapture 向旧代补发事件。
    function releaseHeld() {
      const ids = Array.from(held);
      held.clear();
      for (const id of ids) { try { canvas.releasePointerCapture(id); } catch (_) { /* 捕获已释放 */ } }
    }

    function listen(target, type, handler, flags) {
      target.addEventListener(type, handler, flags);
      listeners.push([target, type, handler, flags]);
    }

    // 画面等比居中显示在窗口内；surfaceToLocal 把视口 CSS 像素映射到已绘制帧的逻辑像素。
    function layout() {
      const body = document.body.style;
      body.margin = '0'; body.background = '#000'; body.overflow = 'hidden'; body.userSelect = 'none';
      const style = canvas.style;
      style.position = 'fixed'; style.touchAction = 'none';
      if (!logicalWidth || !logicalHeight) return;
      const width = Math.max(1, root.innerWidth), height = Math.max(1, root.innerHeight);
      const ratio = Math.min(width / logicalWidth, height / logicalHeight);
      const shownWidth = Math.max(1, Math.floor(logicalWidth * ratio));
      const shownHeight = Math.max(1, Math.floor(logicalHeight * ratio));
      style.left = Math.floor((width - shownWidth) / 2) + 'px';
      style.top = Math.floor((height - shownHeight) / 2) + 'px';
      style.width = shownWidth + 'px';
      style.height = shownHeight + 'px';
      style.visibility = 'visible';
      const rect = canvas.getBoundingClientRect();
      if (!(rect.width > 0) || !(rect.height > 0)) { sx = 0; return; }
      // 横纵各取实际显示比例，取整造成的不足一像素误差落在黑边一侧。
      sx = logicalWidth / rect.width; sy = logicalHeight / rect.height;
      tx = -rect.left * sx; ty = -rect.top * sy;
    }

    function transform() { return {a: sx, b: 0, c: 0, d: sy, tx, ty}; }
    function sameAs(x, y) {
      return x.a === y.a && x.b === y.b && x.c === y.c && x.d === y.d && x.tx === y.tx && x.ty === y.ty;
    }

    // 把当前已绘制帧与表面几何绑定成可命中目标。原生端不更新同一帧的矩阵，
    // 所以首个目标、恢复之后以及同一帧上的布局改变都要开启新的表面代次。
    function bind() {
      // 只看是否已有帧与几何；就绪与否由调用方决定（挂起后要等新帧，布局变化时沿用当前状态）。
      if (!frameId || !logicalWidth || !sx) return false;
      const next = transform();
      if (!fresh && lastTransform && !sameAs(lastTransform, next) && frameId === targetFrame) fresh = true;
      if (fresh) {
        releaseHeld();
        core.reset();
        if (generation === maxU64) { options.onStatus(-1); return false; }
        generation += 1n;
      }
      try {
        core.target({generation: generation.toString(), frameId, surfaceToLocal: next});
      } catch (_) {
        options.onStatus(-1);
        return false;
      }
      fresh = false; targetFrame = frameId; lastTransform = next;
      return true;
    }

    // 失焦、隐藏、进入后台或表面替换：释放捕获并丢弃旧队列；恢复后要等新的已绘制帧才重新接受按下。
    function suspend() {
      releaseHeld();
      core.reset();
      ready = false;
    }

    function forward(type, event) {
      return core.pointer({type, pointerId: event.pointerId, x: event.clientX, y: event.clientY});
    }
    function down(event) {
      if (!ready || held.has(event.pointerId) || (event.pointerType === 'mouse' && event.button !== 0)) return;
      const x = event.clientX * sx + tx, y = event.clientY * sy + ty;
      // 黑边与画面之外不产生接触；已在画面内按下的触点移出画面后持续到抬起或取消。
      if (!(x >= 0 && y >= 0 && x < logicalWidth && y < logicalHeight)) return;
      if (!forward('down', event)) return;
      held.add(event.pointerId);
      try { canvas.setPointerCapture(event.pointerId); } catch (_) { /* 无捕获时仍按画布事件跟踪 */ }
      event.preventDefault();
    }
    function move(event) {
      if (!held.has(event.pointerId) || !forward('move', event)) return;
      event.preventDefault();
    }
    function finish(event, type) {
      if (!held.delete(event.pointerId)) return;
      forward(type, event);
      event.preventDefault();
    }

    listen(canvas, 'pointerdown', down);
    listen(canvas, 'pointermove', move);
    listen(canvas, 'pointerup', event => finish(event, 'up'));
    listen(canvas, 'pointercancel', event => finish(event, 'cancel'));
    // 捕获意外丢失时只撤这一根触点；正常抬起后的丢失因已不在跟踪中而忽略。
    listen(canvas, 'lostpointercapture', event => finish(event, 'cancel'));
    listen(canvas, 'contextmenu', event => event.preventDefault());
    listen(root, 'resize', () => { layout(); if (ready) bind(); });
    layout();

    return {
      configure(width, height) {
        // 逻辑视口即 backing store；首片只接受 1 倍分辨率与 4M 像素预算内的目标。
        if (!(Number.isInteger(width) && width > 0 && Number.isInteger(height) && height > 0 &&
            width * height <= 4194304)) return;
        logicalWidth = width; logicalHeight = height;
        layout(); if (ready) bind();
      },
      frame(id) {
        const text = typeof id === 'string' ? id : (Number.isSafeInteger(id) && id > 0 ? String(id) : '');
        if (!/^[1-9][0-9]*$/.test(text) || BigInt(text) > maxU64) return;
        // 同代更小的帧号直接忽略；恢复后的首次绑定若失败则保持未就绪，不能用旧目标接受新的按下。
        if (!ready) fresh = true;
        if (lastTarget) {
          const incoming = BigInt(text), previous = BigInt(lastTarget.frameId);
          // 就绪时忽略同代更小的帧号；挂起后必须等到比挂起前更新的帧，旧帧不能重新启用触控。
          if ((ready && generation === lastTarget.generation && incoming < previous) || (!ready && incoming <= previous)) return;
        }
        frameId = text;
        ready = bind();
        if (ready) lastTarget = { generation, frameId };
      },
      flush() { return core.flush(); },
      suspend,
      close() {
        suspend();
        for (const [target, type, handler, flags] of listeners.splice(0)) target.removeEventListener(type, handler, flags);
      }
    };
  }

  root.createApkTouchHost = createApkTouchHost;
})(globalThis);
