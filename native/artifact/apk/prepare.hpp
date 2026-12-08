// APK 主视口首片：固定快照预检与编译入口。阻断项以 error 级诊断随 Plan 返回（ok=true），
// 真实调用或来源失败仍走既有 ok=false 错误信封；存在 error 级诊断的 Plan 不可编译。
#pragma once
#include "artifact/build.hpp"
#include "artifact/apk/bridge.h"
#include "artifact/h5/sprite_compile/sprite_compile.hpp"

namespace gg::artifact::apk_webview {
inline constexpr auto route_id = "gg-apk-webview-main-touch.dev.1";
inline constexpr auto profile = "gg-wasm32-apk-main-touch-dev-1";
inline constexpr auto target_ruleset_hash =
    "sha256:6c40be7e921b411820671aa36b3a899390b3531f9aa7b6d81452d585cff0a046";
inline constexpr auto input_format = "gg-apk-fixed-source/1";

// 同一代安装的运行时、配对与烹饪身份，由宿主从已核安装投影取得后绑定一次。
struct Binding {
    std::string route, ruleset, profile_hash, runtime_build, runtime_pair_hash, compiler_build, cooker_build;
};
Binding parse_binding(std::string_view utf8);
BuildPlan prepare(SnapshotReadPort&, const std::string& settings_id, const Json& options, const Binding&,
                  const std::function<void()>& checkpoint);
sprite_png::Output compile(SnapshotReadPort& source, const std::string& settings_id, const BuildPlan&, const Binding&,
                           const sprite_png::Cook& cook, const std::function<void()>& checkpoint);
// 把宿主 broker 的同步 PNG 加工包装成精灵编译器的 Cook；回调内不向宿主抛异常。
// v1 只供夹具使用（不带 Settings2 原字节）；正常安装路线必须使用 v2。
sprite_png::Cook broker_cook(const GgapkBrokerV1& broker);
sprite_png::Cook broker_cook_v2(const GgapkPngBrokerV2& broker);
}
