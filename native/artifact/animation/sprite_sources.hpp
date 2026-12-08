// 只从同一个 game_export 快照整理精灵动画的输入；运行包装配在下一步完成。
#pragma once
#include "core/storage/sqlite/repository.hpp"

namespace gg::artifact::sprite_animation {
inline constexpr auto profile_id = "gg-native-sprite-anim-author-dev-1";

struct AuthorAnimationBinding {
    std::string profile_hash, compiler_build, animation_registry_hash, track_registry_hash;
};

struct RetainedSources {
    Json animation_plan;
    Json cache_preimage;
};

// 调用方从当前受控编译组件和运行档传入绑定，不能从工程字段取得绑定。
RetainedSources read_retained_sources(SnapshotReadPort&, const Json& snapshot_ref,
    const std::string& settings_id, const std::string& scene_id, const AuthorAnimationBinding&,
    const std::function<void()>& checkpoint);
}
