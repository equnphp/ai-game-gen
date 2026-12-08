// 离线验收页 ES 模块入口：加载双模式核心后自动运行四项自测。
// file:// 下若浏览器拦截模块脚本，webaudio-host-test.html 会经 self-test-boot.js 改用经典脚本链。
import './webaudio-host.core.js';
import './self-test.core.js';
