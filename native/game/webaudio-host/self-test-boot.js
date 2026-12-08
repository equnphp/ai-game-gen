// file:// 兜底加载器（经典脚本）：部分浏览器（如 Chrome/Edge）不允许 file: 页面加载 ES 模块脚本，
// 此时改用经典 <script> 链加载同一份双模式核心文件。http(s) 下模块路径正常时本脚本不做任何事。
(function () {
  'use strict';
  var moduleScript = document.querySelector('script[type="module"]');
  function fallback() {
    if (window.__webaudioSelfTestRan || window.__webaudioSelfTestBooted) return;
    window.__webaudioSelfTestBooted = true;
    var base = document.currentScript && document.currentScript.src
      ? document.currentScript.src.replace(/[^/]*$/, '') : './';
    ['webaudio-host.core.js', 'self-test.core.js'].forEach(function (name) {
      var script = document.createElement('script');
      script.src = base + name;
      script.async = false;
      document.head.appendChild(script);
    });
  }
  if (moduleScript) {
    moduleScript.addEventListener('error', fallback);
    // 兜底轮询：个别环境模块失败不触发 error 事件时也能恢复。
    var tries = 0;
    var timer = setInterval(function () {
      if (window.__webaudioSelfTestRan || window.__webaudioSelfTestBooted) {
        clearInterval(timer);
        return;
      }
      tries += 1;
      if (tries >= 20) { // 约 2 秒后仍无进展则走经典脚本链。
        clearInterval(timer);
        fallback();
      }
    }, 100);
  } else {
    fallback();
  }
})();
