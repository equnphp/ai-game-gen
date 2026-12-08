// 精灵动画在真实装载链上的回归：固定夹具 → BundleLoader → WorldRunner → published_scene / sprite_frame。
#include "engine/animation.hpp"
#include "engine/catalog.hpp"
#include "engine/runner.hpp"
#include "engine/sprite_frame.hpp"
#include "sprite_world_fixture.hpp"

#include <array>
#include <bit>
#include <cmath>
#include <iostream>
#include <stdexcept>

namespace {
using namespace gg;
using namespace sprite_world_test;
using namespace gg::runtime;

Json plan(Json tracks, std::uint64_t duration, bool loop, std::string owner = {}) {
    return {{"format", "gg-sprite-animation-plan/1"}, {"trackRegistryHash", contracts::animation_track_registry_hash()},
        {"sourceKind", "dev_fixture"}, {"players", Json::array({{{"componentId", id(40)}, {"ownerEntityId", owner.empty() ? id(4) : owner},
            {"clipId", id(41)}, {"clipVersionId", id(42)}, {"clipSourceHash", hash("sprite-animation-fixture-clip")},
            {"durationTicks", duration}, {"loop", loop}, {"tracks", std::move(tracks)}}})}};
}
Json scalar_track(const char* field, Json keys, std::string owner = {}) {
    return {{"fieldId", field}, {"targetEntityId", owner.empty() ? id(4) : owner}, {"targetComponentId", nullptr}, {"valueType", "f64"}, {"keys", std::move(keys)}};
}
Json tint_track(Json keys) {
    return {{"fieldId", "sprite.tint"}, {"targetEntityId", id(4)}, {"targetComponentId", id(5)}, {"valueType", "rgba"}, {"keys", std::move(keys)}};
}
Json linear(std::uint64_t tick, double value) { return {{"tick", tick}, {"easing", "linear"}, {"value", value}}; }

constexpr auto animated_profile = "gg-native-sprite-anim-dev-1";
// 精灵动画开发档的基础包：与精灵路线同一冻结结构，能力只含 quad80 渲染与基础图，profile 与封套一致。
Fixture animated_fixture() {
    Fixture fixture{animated_profile};
    fixture.profile_hash = contracts::sprite_anim_profile_hash();
    fixture.manifest["runtimeProfileId"] = animated_profile;
    fixture.manifest["runtimeProfileHash"] = fixture.profile_hash;
    fixture.manifest["requiredCapabilities"] = Json::array({"graph1.base.v1", "render.webgl1.quad80.v1"});
    return fixture;
}

AnimationPlan parsed(const Json& source) {
    AnimationPlan out;
    const auto issues = parse_animation_plan(source, out);
    check(issues.empty(), issues.empty() ? "" : issues.front().code.c_str());
    return out;
}

std::array<std::uint8_t, 4> quad_tint(const SpriteFrame& frame) {
    const auto bytes = decode_base64(text(frame.payload.at("geometry").at("base64")), 80);
    return {static_cast<std::uint8_t>(bytes.at(72)), static_cast<std::uint8_t>(bytes.at(73)),
            static_cast<std::uint8_t>(bytes.at(74)), static_cast<std::uint8_t>(bytes.at(75))};
}

double x_of(const WorldRunner& world) { return world.published_scene().entity(id(4)).transform.position.x; }

void normal_route_with_tint_in_quad80() {
    const auto loaded = load(animated_fixture(), animated_profile);

    WorldRunner world(id(1), loaded.bundle, loaded.graphs, animated_profile, animated_fixture().profile_hash);
    // 先装载再登记计划：x 0 → 8 跨 4 tick，tint 在 tick 2 处到达 #ff0300ff。
    world.attach_animation(parsed(plan(Json::array({
        scalar_track("local.x", Json::array({linear(0, 0), linear(4, 8)})),
        tint_track(Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", "#000000ff"}}, {{"tick", 2}, {"easing", "linear"}, {"value", "#ff0300ff"}}}))}), 4, false)));
    check(world.published_scene().entity(id(4)).sprite_tints.empty() && x_of(world) == 0, "static binding before the first step");
    world.start();
    std::array<double, 5> xs{};
    for (std::uint64_t step = 1; step <= 5; ++step) {
        const auto receipt = world.fixed_step();
        check(receipt.completed && receipt.diagnostics.empty(), "step completes");
        xs.at(step - 1) = x_of(world);
        const auto frame = world.sprite_frame(1, step, 1);
        const auto tint = quad_tint(frame);
        if (step == 1) check(tint == std::array<std::uint8_t, 4>{0, 0, 0, 255}, "tick 0 keeps black");
        if (step == 2) check(tint == std::array<std::uint8_t, 4>{128, 2, 0, 255}, "V05 quad80 bytes at 72");
        if (step >= 3) check(tint == std::array<std::uint8_t, 4>{255, 3, 0, 255}, "tint reaches the right key");
    }
    check((xs == std::array<double, 5>{0, 2, 4, 6, 8}), "x follows the track each step");
    const auto state = world.animation_state();
    check(state.at(0).at("finished") == true && state.at(0).at("clipTick") == 4 && state.at(0).at("committedSteps") == 5, "finished after the last key");
}

void graph_then_animation_order() {
    const auto loaded = load(animated_fixture(), animated_profile);
    WorldRunner world(id(1), loaded.bundle, loaded.graphs, animated_profile, animated_fixture().profile_hash);
    world.attach_animation(parsed(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0), linear(4, 0)}))}), 4, false)));
    // 注入右移输入：图会把 x 加 1，但动画随后把 x 设回 0。
    world.start();
    world.inject(0, 0, {{id(13), {{"x", 1}, {"y", 0}}}});
    const auto receipt = world.fixed_step();
    check(receipt.completed, "step completes");
    check(x_of(world) == 0, "animation overrides the graph write of the same tick");
    check(world.variables(id(4), id(11)).dump().find("error") == std::string::npos, "graph ran normally");
}

void loop_period_and_hold() {
    const auto loaded = load(animated_fixture(), animated_profile);
    WorldRunner world(id(1), loaded.bundle, loaded.graphs, animated_profile, animated_fixture().profile_hash);
    world.attach_animation(parsed(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0), linear(2, 20)}))}), 2, true)));
    world.start();
    std::vector<std::uint64_t> ticks;
    std::vector<double> xs;
    for (std::uint64_t step = 1; step <= 5; ++step) {
        check(world.fixed_step().completed, "step completes");
        ticks.push_back(world.animation_state().at(0).at("clipTick").get<std::uint64_t>());
        xs.push_back(x_of(world));
    }
    check((ticks == std::vector<std::uint64_t>{0, 1, 2, 0, 1}), "V06 loop period");
    check((xs == std::vector<double>{0, 10, 20, 0, 10}), "loop values include both ends");
    check(world.animation_state().at(0).at("finished") == false, "loop never finishes");
}

void binding_rejections() {
    const auto loaded = load(animated_fixture(), animated_profile);
    auto rejects = [&](const Json& source, const char* code) {
        WorldRunner world(id(1), loaded.bundle, loaded.graphs, animated_profile, animated_fixture().profile_hash);
        AnimationPlan out;
        const auto issues = parse_animation_plan(source, out);
        // 计划层就能判定的拒绝（重复 player、目标归属等）在解析时返回同一错误码。
        if (!issues.empty()) { check(issues.front().code == code, code); return; }
        bool thrown = false;
        try { world.attach_animation(std::move(out)); } catch (const Error& error) { thrown = true; check(error.code == code, code); }
        check(thrown, code);
    };
    // N02：初始 scaleX 为 +1，键为 -1 时在绑定时拒绝。
    rejects(plan(Json::array({scalar_track("local.scaleX", Json::array({linear(0, 1), linear(2, -1)}))}), 2, false), "ANIMATION_SCALE_SIGN");
    // tint 的组件必须是同一实体上启用的 sprite2d@2。
    auto bad_tint = tint_track(Json::array({{{"tick", 0}, {"easing", "linear"}, {"value", "#000000ff"}}}));
    bad_tint["targetComponentId"] = id(6);
    rejects(plan(Json::array({bad_tint}), 1, false), "ANIMATION_TRACK_TARGET");
    // 同一实体的两个 player。
    auto twice = plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0)}))}), 1, false);
    twice["players"].push_back(twice["players"][0]);
    rejects(twice, "ANIMATION_PLAYER_DUPLICATE");
    // 不存在的实体。
    rejects(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0)}))}), 1, false, id(999)), "ANIMATION_TRACK_TARGET");
    // 开发档没有计划不能开始；旧的精灵档不接受动画计划。
    {
        const auto bare = load(animated_fixture(), animated_profile);
        WorldRunner world(id(1), bare.bundle, bare.graphs, animated_profile, animated_fixture().profile_hash);
        bool thrown = false;
        try { world.start(); } catch (const Error& error) { thrown = error.code == "ANIMATION_PLAN_REQUIRED"; }
        check(thrown, "animated profile requires a plan before start");
    }
    {
        const auto legacy = load(Fixture{});
        WorldRunner world(id(1), legacy.bundle, legacy.graphs, profile, Fixture{}.profile_hash);
        bool thrown = false;
        try { world.attach_animation(parsed(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0)}))}), 1, false))); } catch (const Error& error) { thrown = error.code == "ANIMATION_PROFILE_REQUIRED"; }
        check(thrown, "legacy sprite profile rejects an animation plan");
    }
    // 运行中不能再登记。
    WorldRunner running(id(1), loaded.bundle, loaded.graphs, animated_profile, animated_fixture().profile_hash);
    running.attach_animation(parsed(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0)}))}), 1, false)));
    running.start();
    bool thrown = false;
    try { running.attach_animation(parsed(plan(Json::array({scalar_track("local.x", Json::array({linear(0, 0)}))}), 1, false))); } catch (const Error& error) { thrown = error.code == "RUNTIME_STATE_INVALID"; }
    check(thrown, "attach only before start");
}
}

int main() {
    try {
        normal_route_with_tint_in_quad80();
        graph_then_animation_order();
        loop_period_and_hold();
        binding_rejections();
        std::cout << "animation runner cases passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
