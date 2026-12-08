// 精灵关键帧动画的基础自测：期望向量取自 sprite-animation-tracks-dev.1/acceptance-vectors.json。
#include "engine/animation.hpp"
#include "engine/world.hpp"

#include <cmath>
#include <iostream>
#include <numbers>
#include <stdexcept>

namespace {
using namespace gg;
using namespace gg::runtime;

void check(bool condition, const char* what) {
    if (!condition) throw std::runtime_error(what);
}
bool near(double actual, double expected, double tolerance = 1e-9) { return std::fabs(actual - expected) <= tolerance; }

AnimTrack scalar(AnimField field, std::vector<AnimKey> keys) {
    AnimTrack track;
    track.field = field;
    track.keys = std::move(keys);
    return track;
}
AnimKey key(std::uint64_t tick, double value, AnimEasing easing = AnimEasing::linear) {
    AnimKey out;
    out.tick = tick;
    out.value = value;
    out.easing = easing;
    return out;
}

void interpolation_vectors() {
    // V01：0 → 8 跨 4 tick，在 clipTick 1 处（t = 0.25）。
    check(near(anim_sample_scalar(scalar(AnimField::local_x, {key(0, 0, AnimEasing::step), key(4, 8)}), 1), 0), "V01 step");
    check(near(anim_sample_scalar(scalar(AnimField::local_x, {key(0, 0), key(4, 8)}), 1), 2), "V01 linear");
    check(near(anim_sample_scalar(scalar(AnimField::local_x, {key(0, 0, AnimEasing::ease_in), key(4, 8)}), 1), 0.5), "V01 ease_in");
    check(near(anim_sample_scalar(scalar(AnimField::local_x, {key(0, 0, AnimEasing::ease_out), key(4, 8)}), 1), 3.5), "V01 ease_out");
    check(near(anim_sample_scalar(scalar(AnimField::local_x, {key(0, 0, AnimEasing::ease_in_out), key(4, 8)}), 1), 1.25), "V01 ease_in_out");
    // V02：首键之前保持首值，末键之后保持末值，键上取键值。
    const auto held = scalar(AnimField::local_x, {key(2, 20), key(4, 40)});
    for (const auto [tick, expected] : std::array<std::pair<std::uint64_t, double>, 4>{{{0, 20}, {2, 20}, {4, 40}, {6, 40}}})
        check(near(anim_sample_scalar(held, tick), expected), "V02 held endpoints");
    // V03：350° → 10° 的中点为 0°（最短弧 +20°）。
    constexpr double radians = std::numbers::pi / 180.0;
    const auto arc = scalar(AnimField::local_rotation, {key(0, 350 * radians), key(10, 10 * radians)});
    check(near(std::fmod(std::fmod(anim_sample_scalar(arc, 5), 360 * radians) + 360 * radians, 360 * radians), 0, 1e-9), "V03 short arc");
    // V04：0 → -180° 的中点取 +90°（精确半圈走顺时针 +π）。
    const auto half = scalar(AnimField::local_rotation, {key(0, 0), key(10, -180 * radians)});
    check(near(anim_sample_scalar(half, 5), 90 * radians), "V04 half turn");
    // V05：#000000ff → #ff0300ff 的中点为 #800200ff（就近取整、正中取偶）。
    AnimTrack tint;
    tint.field = AnimField::sprite_tint;
    tint.keys = {key(0, 0), key(2, 0)};
    tint.keys[0].rgba = {0, 0, 0, 255};
    tint.keys[1].rgba = {255, 3, 0, 255};
    const auto color = anim_sample_rgba(tint, 1);
    check(color == std::array<std::uint8_t, 4>{128, 2, 0, 255}, "V05 color rounding");
    check(anim_sample_rgba(tint, 0) == tint.keys[0].rgba && anim_sample_rgba(tint, 9) == tint.keys[1].rgba, "V05 endpoints");
    // 区间用左键的缓动：右键的 easing 不影响本区间。
    const auto rightEasing = scalar(AnimField::local_x, {key(0, 0, AnimEasing::linear), key(4, 8, AnimEasing::step)});
    check(near(anim_sample_scalar(rightEasing, 1), 2), "left key easing decides the interval");
}

void playhead_loops_and_finishes() {
    AnimPlayer loop;
    loop.duration_ticks = 2;
    loop.loop = true;
    std::vector<std::uint64_t> ticks;
    for (std::uint64_t step = 1; step <= 5; ++step) {
        const auto head = anim_advance(loop, step);
        ticks.push_back(head.clip_tick);
        check(!head.finished, "V06 loop never finishes");
    }
    check((ticks == std::vector<std::uint64_t>{0, 1, 2, 0, 1}), "V06 loop period includes both ends");
    AnimPlayer once;
    once.duration_ticks = 36000;
    once.loop = false;
    check(anim_advance(once, 36001).clip_tick == 36000 && anim_advance(once, 36001).finished, "V07 last sampled tick");
    check(anim_advance(once, 40000).clip_tick == 36000, "V07 holds the end pose");
    check(anim_advance(once, 0).clip_tick == 0 && !anim_advance(once, 0).finished, "before the first step");
    AnimPlayer zero;
    zero.duration_ticks = 0;
    check(anim_advance(zero, 1).finished && anim_advance(zero, 1).clip_tick == 0, "zero duration finishes on the first step");
}

void plan_parsing_and_validation() {
    const Json plan = {{"format", "gg-sprite-animation-plan/1"}, {"trackRegistryHash", "sha256:" + std::string(64, 'a')}, {"sourceKind", "dev_fixture"},
        {"players", Json::array({{{"componentId", "c1"}, {"ownerEntityId", "e1"}, {"clipId", "k1"}, {"clipVersionId", "v1"},
            {"clipSourceHash", "sha256:" + std::string(64, 'b')}, {"durationTicks", 4}, {"loop", false},
            {"tracks", Json::array({
                {{"fieldId", "local.x"}, {"targetEntityId", "e1"}, {"targetComponentId", nullptr}, {"valueType", "f64"},
                    {"keys", Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", 0}}, {{"tick", 4}, {"easing", "ease_in"}, {"value", 8}}})}},
                {{"fieldId", "sprite.tint"}, {"targetEntityId", "e1"}, {"targetComponentId", "s1"}, {"valueType", "rgba"},
                    {"keys", Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", "#000000ff"}}})}}})}}})}};
    AnimationPlan parsed;
    check(parse_animation_plan(plan, parsed).empty() && parsed.players.size() == 1 && parsed.players[0].tracks.size() == 2, "plan parses");
    check(parsed.players[0].tracks[1].keys[0].rgba == std::array<std::uint8_t, 4>{0, 0, 0, 255}, "tint hex");
    check(parsed.players[0].tracks[0].keys[1].easing == AnimEasing::ease_in, "easing name");
    auto issue_code = [](const Json& broken) {
        AnimationPlan out;
        const auto issues = parse_animation_plan(broken, out);
        check(!issues.empty(), "broken plan rejected");
        return issues.front().code;
    };
    // N01：未登记路径。
    auto broken = plan;
    broken["players"][0]["tracks"][0]["fieldId"] = "local.height";
    check(issue_code(broken) == "ANIMATION_TRACK_UNREGISTERED", "N01 unknown track");
    // N02：缩放键越过零点；首片要求符号与初始轴一致，幅值 1e-6..10000 由计划校验把关。
    broken = plan;
    broken["players"][0]["tracks"][0]["fieldId"] = "local.scaleX";
    broken["players"][0]["tracks"][0]["keys"] = Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", 1}}, {{"tick", 4}, {"easing", "linear"}, {"value", 0}}});
    check(issue_code(broken) == "ANIMATION_SCALE_RANGE", "scale magnitude");
    broken = plan;
    broken["players"][0]["tracks"][0]["valueType"] = "rgba";
    check(issue_code(broken) == "ANIMATION_TRACK_TYPE", "value type mismatch");
    broken = plan;
    broken["players"][0]["tracks"][0]["targetEntityId"] = "e2";
    check(issue_code(broken) == "ANIMATION_TRACK_TARGET", "target must be the owner");
    broken = plan;
    broken["players"][0]["tracks"][1]["targetComponentId"] = nullptr;
    check(issue_code(broken) == "ANIMATION_TRACK_TARGET", "tint needs a component");
    broken = plan;
    broken["players"][0]["tracks"].push_back(broken["players"][0]["tracks"][0]);
    check(issue_code(broken) == "ANIMATION_TRACK_DUPLICATE", "duplicate channel");
    broken = plan;
    broken["players"][0]["tracks"][0]["keys"] = Json::array({{{"tick", 4}, {"easing", "linear"}, {"value", 0}}, {{"tick", 4}, {"easing", "linear"}, {"value", 8}}});
    check(issue_code(broken) == "ANIMATION_KEY_ORDER", "strictly ascending ticks");
    broken = plan;
    broken["players"][0]["tracks"][0]["keys"][1]["tick"] = 5;
    check(issue_code(broken) == "ANIMATION_KEY_RANGE", "key beyond duration");
    broken = plan;
    broken["players"][0]["loop"] = true;
    broken["players"][0]["durationTicks"] = 0;
    check(issue_code(broken) == "ANIMATION_LOOP_ZERO", "loop with zero duration");
    broken = plan;
    broken["players"].push_back(broken["players"][0]);
    check(issue_code(broken) == "ANIMATION_PLAYER_DUPLICATE", "one player per entity");
    // 负缩放键在计划层合法（符号在绑定时按初始轴核验）。
    AnimationPlan negative;
    broken = plan;
    broken["players"][0]["tracks"][0]["fieldId"] = "local.scaleX";
    broken["players"][0]["tracks"][0]["keys"] = Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", -1}}});
    check(parse_animation_plan(broken, negative).empty(), "negative scale parses; sign checked at binding");
}

void tint_override_rolls_back_with_the_entry() {
    // N03 的底座：颜色覆盖与变换在同一事务里，入口未提交就析构时全部恢复。
    std::vector<EntityDefinition> entities;
    EntityDefinition sprite;
    const std::string sprite_id = "00000000-0000-4000-8000-000000000001";
    sprite.id = sprite_id;
    sprite.author_id = sprite_id;
    sprite.author_document = "00000000-0000-4000-8000-000000000003";
    entities.push_back(sprite);
    SceneWorld scene("00000000-0000-4000-8000-000000000002", std::move(entities));
    const auto ref = scene.entity_reference(sprite_id);
    const std::string component_id = "00000000-0000-4000-8000-000000000004";
    std::size_t budget = SceneTransformEntry::tick_budget;
    {
        SceneTransformEntry edit(scene, budget);
        edit.set_tint(ref, component_id, {1, 2, 3, 4});
        edit.set_local_position(ref, {5, 5});
        check(scene.entity(sprite_id).sprite_tints.at(component_id) == std::array<std::uint8_t, 4>{1, 2, 3, 4}, "tint visible inside the entry");
        check(scene.entity(sprite_id).transform.position.x == 5, "position visible inside the entry");
    }
    check(scene.entity(sprite_id).sprite_tints.empty() && scene.entity(sprite_id).transform.position.x == 0, "uncommitted entry restores tint and transform");
    {
        SceneTransformEntry edit(scene, budget);
        edit.set_tint(ref, component_id, {9, 9, 9, 9});
        edit.commit();
    }
    check(scene.entity(sprite_id).sprite_tints.at(component_id) == std::array<std::uint8_t, 4>{9, 9, 9, 9}, "committed tint stays");
}
}

int main() {
    try {
        interpolation_vectors();
        playhead_loops_and_finishes();
        plan_parsing_and_validation();
        tint_override_rolls_back_with_the_entry();
        std::cout << "animation basic cases passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
