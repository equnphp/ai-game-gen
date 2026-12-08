(function (root) {
  "use strict";

  const maxU64 = (1n << 64n) - 1n;

  // 数值不能经不安全的 JS 整数转换，以免更改原生协议中的 U64。
  function u64(value) {
    if (typeof value === "number") {
      if (!Number.isSafeInteger(value) || value <= 0) return null;
      value = String(value);
    }
    if (typeof value !== "string" || !/^[1-9][0-9]*$/.test(value)) return null;
    const result = BigInt(value);
    return result <= maxU64 ? result.toString() : null;
  }

  function affine(value) {
    if (!value || typeof value !== "object") return null;
    const result = {};
    for (const key of ["a", "b", "c", "d", "tx", "ty"]) {
      if (typeof value[key] !== "number" || !Number.isFinite(value[key])) return null;
      result[key] = value[key];
    }
    const determinant = result.a * result.d - result.b * result.c;
    return Number.isFinite(determinant) && determinant !== 0 ? result : null;
  }

  function createGameGenTouchHost(options) {
    if (!options || typeof options.call !== "function") throw new TypeError("call is required");
    const limit = options.limit === undefined ? 64 : options.limit;
    if (!Number.isInteger(limit) || limit < 1 || limit > 64) throw new RangeError("invalid limit");
    if (options.onStatus !== undefined && typeof options.onStatus !== "function") {
      throw new TypeError("onStatus must be a function");
    }

    let target = null;
    let presented = null;
    let queue = [];
    let downSerial = 0n;
    let pointerSerial = 0n;
    const active = new Map();
    let busy = false;

    function notify(status) {
      if (options.onStatus) options.onStatus(status);
    }

    // 页面提供的适配器应将已验证的 runtimeId 加入每个闭合报文。
    function invoke(name, packet, summary) {
      let status;
      try {
        status = options.call(name, packet);
      } catch (_) {
        status = null;
      }
      if (!Number.isInteger(status)) status = null;
      summary.calls.push({ name, status });
      return status;
    }

    function frame(summary) {
      const status = invoke("frame", {
        schema: "gg-game-touch-frame/1", frameId: target.frameId,
        surfaceGeneration: target.generation, surfaceToLocal: { ...target.surfaceToLocal }
      }, summary);
      if (status === 0) presented = target.generation + ":" + target.frameId;
      return status;
    }

    function cancel(summary) {
      queue = [];
      active.clear();
      if (!target) return null;
      return invoke("cancel", {
        schema: "gg-game-touch-cancel/1", surfaceGeneration: target.generation
      }, summary);
    }

    function fail(status, summary) {
      cancel(summary);
      // 同代取消不会重置原生 last_down，因此 downSerial 必须继续递增。
      notify(status);
    }

    function ensureIdle() {
      if (busy) throw new Error("touch host callback re-entry");
    }

    return {
      target(value) {
        ensureIdle();
        const generation = value && u64(value.generation);
        const frameId = value && u64(value.frameId);
        const transform = value && affine(value.surfaceToLocal);
        if (!generation || !frameId || !transform) throw new TypeError("invalid touch target");
        if (target && BigInt(generation) < BigInt(target.generation)) {
          throw new RangeError("stale surface generation");
        }
        if (target && generation === target.generation) {
          if (BigInt(frameId) < BigInt(target.frameId)) throw new RangeError("stale frame");
          // 原生端不会更新同一帧的矩阵，布局改变须等待新绘制帧。
          if (frameId === target.frameId && Object.keys(transform).some(
            key => transform[key] !== target.surfaceToLocal[key])) {
            throw new Error("surface transform requires a new frame");
          }
        } else if (target) {
          queue = [];
          active.clear();
          downSerial = 0n;
          pointerSerial = 0n;
          presented = null;
        }
        target = { generation, frameId, surfaceToLocal: transform };
      },

      pointer(value) {
        ensureIdle();
        if (!target || !value || !["down", "move", "up", "cancel"].includes(value.type) ||
            !Number.isSafeInteger(value.pointerId) || !Number.isFinite(value.x) || !Number.isFinite(value.y)) {
          return false;
        }
        let contact = active.get(value.pointerId);
        if (value.type === "down") {
          if (downSerial === maxU64 || (!contact && pointerSerial === maxU64)) return false;
          // 浏览器允许非正 pointerId；内部映射保证原生触点 ID 非零且不碰撞。
          contact = { id: contact ? contact.id : (++pointerSerial).toString(),
            serial: (++downSerial).toString(), sequence: 0n };
          active.set(value.pointerId, contact);
        } else if (!contact || contact.sequence === maxU64) {
          return false;
        }
        queue.push({ surfaceGeneration: target.generation, pointerId: contact.id,
          downSerial: contact.serial, sequence: (++contact.sequence).toString(),
          phase: value.type, x: value.x, y: value.y });
        if (value.type === "up" || value.type === "cancel") active.delete(value.pointerId);
        return true;
      },

      flush() {
        ensureIdle();
        const summary = { calls: [] };
        if (!target) return summary;
        busy = true;
        try {
          const key = target.generation + ":" + target.frameId;
          if (presented !== key) {
            const status = frame(summary);
            if (status !== 0) {
              // 帧尚未绘制时保留事件；其他错误清理并通知宿主。
              if (status === -5) notify(status); else fail(status, summary);
              return summary;
            }
          }
          while (queue.length) {
            const batch = queue.splice(0, limit);
            const packet = { schema: "gg-game-touch-pointers/1", events: batch };
            let status = invoke("pointers", packet, summary);
            if (status === -5) {
              status = frame(summary);
              if (status === 0) status = invoke("pointers", packet, summary);
            }
            if (status !== 0) {
              fail(status, summary);
              break;
            }
          }
          return summary;
        } finally {
          busy = false;
        }
      },

      reset() {
        ensureIdle();
        const summary = { calls: [] };
        busy = true;
        try {
          const status = cancel(summary);
          if (status !== null && status !== 0) notify(status);
          return summary;
        } finally {
          busy = false;
        }
      }
    };
  }

  root.createGameGenTouchHost = createGameGenTouchHost;
})(globalThis);
