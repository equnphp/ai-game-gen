// 私有候选路由；调用方提供同代受信运行时及 cooker，旧 H5 路线不受影响。
#pragma once
#include "artifact/build.hpp"

namespace gg::artifact::sprite_png {
inline constexpr auto profile = "gg-wasm32-graph1-sprite-png-dev-1";
struct Binding { std::string profile_hash, cooker_build; };
struct Cooked { std::string descriptor, rgba, preimage; };
using Cook = std::function<Cooked(const Json& request, std::string_view png,
                                  std::string_view metadata, std::string_view settings)>;
struct Output { BundleOutput bundle; Json source_closure; };
Output compile_snapshot(SnapshotReadPort& source, const std::string& settings, const std::string& config,
                        const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint);
// APK 主视口首片：同一 Quad80/SpriteHost 编译路径，运行档为 gg-wasm32-apk-main-touch-dev-1，
// 输入映射只接受玩家 0 的主触点控件；可选键盘绑定保留，虚拟控件与其它设备在编译期拒绝。
Output compile_apk_snapshot(SnapshotReadPort& source, const std::string& settings, const std::string& config,
                            const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint);
// 原生动画与 H5 共用固定 PNG 来源加工。原生调用不读取 H5 导出配置。
Output compile_author_scene(SnapshotReadPort& source, const std::string& settings, const std::string& scene,
                            const std::string& installed_compiler, const Binding& binding,
                            const Cook& cook, const std::function<void()>& checkpoint);
}
