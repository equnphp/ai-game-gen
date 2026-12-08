// 同一快照中读取动画与资源，拒绝将预览结果或另一安装代次的纹理拼入工件。
#include "artifact/animation/sprite_compile.hpp"

namespace gg::artifact::sprite_animation {
CompiledAnimation compile_sprite_animation_v1(
    SnapshotReadPort& source, const Json& snapshot_ref, const std::string& settings,
    const std::string& scene, const AuthorAnimationBinding& binding, const std::string& cooker_build,
    const sprite_png::Cook& cook, const std::function<void()>& checkpoint) {
    constexpr std::string_view prefix = "gg-compiler-1-";
    require(binding.compiler_build.starts_with(prefix) &&
            content_hash("sha256:" + binding.compiler_build.substr(prefix.size())),
            "COMPILER_BUILD_MISMATCH");
    require(content_hash(cooker_build) && static_cast<bool>(cook), "COOK_BINDING_MISMATCH");
    auto fixed = read_retained_sources(source, snapshot_ref, settings, scene, binding, checkpoint);
    auto base = sprite_png::compile_author_scene(source, settings, scene, binding.compiler_build,
        {binding.profile_hash, cooker_build}, cook, checkpoint);
    const auto plan_hash = hash(fixed.animation_plan.dump());
    const auto manifest_hash = hash(base.bundle.manifest.dump());
    Json envelope = {{"format", "gg-native-sprite-anim-artifact/2"}, {"profileId", profile_id},
        {"profileHash", binding.profile_hash}, {"baseManifestHash", manifest_hash},
        {"animationPlanHash", plan_hash}, {"capabilities", Json::array({"animation.sprite.tracks.v1"})},
        {"animationPlan", std::move(fixed.animation_plan)}};
    checkpoint();
    return {std::move(base.bundle), std::move(envelope), std::move(fixed.cache_preimage),
        std::move(base.source_closure)};
}
}
