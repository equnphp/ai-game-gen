// 身份熵与游戏seed无关；安全源缺失时失败，不能用时间或Math.random回退。
#pragma once
#include <string>
namespace gg::game {
std::string identity_uuid();
// 编入 WASM 的构建身份（profile_hash/runtime_build）来自 build-profile.py 的
// gg-runtime-build-inputs-1 预像；本模块只暴露档位判别，不重复计算摘要。
bool webaudio_pcm();
// APK 主视口触控开发档（gg-wasm32-apk-main-touch-dev-1）：以 PNG 档的 SpriteHost 路径为编译基础，
// 另带私有触控桥；与 WebAudio 的专用 JS 方法集互不并入。
bool apk_main_touch();
}
