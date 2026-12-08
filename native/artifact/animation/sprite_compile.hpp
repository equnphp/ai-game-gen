// 私有作者档。调用者负责提供已校验的安装绑定与隔离 PNG 加工回调。
#pragma once
#include "artifact/animation/sprite_sources.hpp"
#include "artifact/h5/sprite_compile/sprite_compile.hpp"

namespace gg::artifact::sprite_animation {
struct CompiledAnimation {
    BundleOutput base;
    Json envelope, cache_preimage, base_sources;
};

CompiledAnimation compile_sprite_animation_v1(
    SnapshotReadPort& source, const Json& snapshot_ref, const std::string& settings,
    const std::string& scene, const AuthorAnimationBinding& binding, const std::string& cooker_build,
    const sprite_png::Cook& cook, const std::function<void()>& checkpoint);
}
