#include "engine/animation.hpp"
#include <algorithm>
#include <cmath>
#include <numbers>
#include <set>
#include <tuple>
namespace gg::runtime {
namespace {
// 固定档计算：禁止把 a+(b-a)*u 收缩成 FMA，先算差与积再相加。
#pragma float_control(precise, on, push)
#pragma fp_contract(off)
double mix(double a, double b, double u) {
    const double difference = b - a;
    const double scaled = difference * u;
    return a + scaled;
}
#pragma float_control(pop)

double eased(double t, AnimEasing easing) {
    switch (easing) {
        case AnimEasing::linear: return t;
        case AnimEasing::ease_in: return t * t;
        case AnimEasing::ease_out: { const double rest = 1 - t; return 1 - rest * rest; }
        case AnimEasing::ease_in_out: return t * t * (3 - 2 * t);
        case AnimEasing::step: return 0;
    }
    return 0;
}

// 命中的左右键：right 为空表示已到或超过末键。
struct Bracket { const AnimKey* left; const AnimKey* right; };
Bracket bracket(const AnimTrack& track, std::uint64_t clip_tick) {
    const auto& keys = track.keys;
    if (keys.empty()) return {nullptr, nullptr};
    if (clip_tick < keys.front().tick) return {&keys.front(), nullptr};
    std::size_t right = 0;
    while (right < keys.size() && keys[right].tick <= clip_tick) ++right;
    if (right >= keys.size()) return {&keys.back(), nullptr};
    return {&keys[right - 1], &keys[right]};
}

double fraction(const Bracket& span, std::uint64_t clip_tick) {
    if (!span.right) return 1;
    if (span.left->easing == AnimEasing::step) return 0;
    const double width = static_cast<double>(span.right->tick - span.left->tick);
    return width > 0 ? static_cast<double>(clip_tick - span.left->tick) / width : 1;
}

// 计划里的 tick 与 durationTicks 是 JSON 整数（不是协议层的十进制字符串）。
std::uint64_t integer(const Json& value) {
    require(value.is_number_integer(), "TYPE_MISMATCH");
    const auto number = value.get<std::int64_t>();
    require(number >= 0, "TYPE_MISMATCH");
    return static_cast<std::uint64_t>(number);
}

std::uint8_t hex(std::string_view text, std::size_t at) {
    const char c = text.at(at);
    if (c >= '0' && c <= '9') return static_cast<std::uint8_t>(c - '0');
    if (c >= 'a' && c <= 'f') return static_cast<std::uint8_t>(c - 'a' + 10);
    return 255;
}
}

std::optional<AnimField> anim_field(std::string_view id) {
    for (const auto field : {AnimField::local_x, AnimField::local_y, AnimField::local_rotation, AnimField::local_scale_x, AnimField::local_scale_y, AnimField::sprite_tint})
        if (anim_field_id(field) == id) return field;
    return std::nullopt;
}

std::vector<AnimIssue> parse_animation_plan(const Json& plan, AnimationPlan& out) {
    std::vector<AnimIssue> issues;
    AnimationPlan parsed;
    parsed.track_registry_hash = text(plan.at("trackRegistryHash"));
    parsed.source_kind = text(plan.at("sourceKind"));
    for (const auto& source : plan.at("players")) {
        AnimPlayer player;
        player.component_id = text(source.at("componentId"));
        player.owner_entity = text(source.at("ownerEntityId"));
        player.clip_id = text(source.at("clipId"));
        player.clip_version = text(source.at("clipVersionId"));
        player.clip_source_hash = text(source.at("clipSourceHash"));
        player.duration_ticks = integer(source.at("durationTicks"));
        player.loop = source.at("loop").get<bool>();
        for (const auto& row : source.at("tracks")) {
            AnimTrack track;
            const auto field_id = text(row.at("fieldId"));
            const auto field = anim_field(field_id);
            if (!field) issues.push_back({"ANIMATION_TRACK_UNREGISTERED", "#/players/" + player.component_id + "/tracks/" + field_id});
            track.field = field.value_or(AnimField::local_x);
            track.target_entity = text(row.at("targetEntityId"));
            if (!row.at("targetComponentId").is_null()) track.target_component = text(row.at("targetComponentId"));
            const bool tint = anim_field_is_tint(track.field);
            const auto expected = tint ? "rgba" : "f64";
            if (text(row.at("valueType")) != expected) issues.push_back({"ANIMATION_TRACK_TYPE", "#/players/" + player.component_id + "/tracks/" + field_id});
            for (const auto& key : row.at("keys")) {
                AnimKey parsed_key;
                parsed_key.tick = integer(key.at("tick"));
                const auto easing = text(key.at("easing"));
                parsed_key.easing = easing == "step" ? AnimEasing::step : easing == "ease_in" ? AnimEasing::ease_in :
                    easing == "ease_out" ? AnimEasing::ease_out : easing == "ease_in_out" ? AnimEasing::ease_in_out : AnimEasing::linear;
                if (tint) {
                    const auto color = text(key.at("value"));
                    if (color.size() == 9 && color.front() == '#')
                        for (std::size_t channel = 0; channel < 4; ++channel)
                            parsed_key.rgba[channel] = static_cast<std::uint8_t>(hex(color, 1 + channel * 2) * 16 + hex(color, 2 + channel * 2));
                } else parsed_key.value = key.at("value").get<double>();
                track.keys.push_back(parsed_key);
            }
            player.tracks.push_back(std::move(track));
        }
        parsed.players.push_back(std::move(player));
    }
    auto plan_issues = validate_animation_plan(parsed);
    issues.insert(issues.end(), plan_issues.begin(), plan_issues.end());
    if (issues.empty()) out = std::move(parsed);
    return issues;
}

std::vector<AnimIssue> validate_animation_plan(const AnimationPlan& plan) {
    std::vector<AnimIssue> issues;
    if (plan.players.size() > 256) issues.push_back({"ANIMATION_PLAN_LIMIT", "#/players"});
    std::size_t tracks = 0, keys = 0;
    std::set<std::string> owners;
    std::set<std::tuple<std::string, std::string, std::string>> channels;
    for (const auto& player : plan.players) {
        const auto root = "#/players/" + player.component_id;
        if (!owners.insert(player.owner_entity).second) issues.push_back({"ANIMATION_PLAYER_DUPLICATE", root});
        if (player.duration_ticks > 36000) issues.push_back({"ANIMATION_KEY_RANGE", root + "/durationTicks"});
        if (player.loop && player.duration_ticks == 0) issues.push_back({"ANIMATION_LOOP_ZERO", root + "/loop"});
        if (player.tracks.empty()) issues.push_back({"ANIMATION_PLAN_LIMIT", root + "/tracks"});
        for (std::size_t index = 0; index < player.tracks.size(); ++index) {
            const auto& track = player.tracks[index];
            ++tracks;
            const auto path = root + "/tracks/" + std::to_string(index);
            if (track.keys.empty() || track.keys.size() > 1024) issues.push_back({"ANIMATION_PLAN_LIMIT", path});
            if (track.target_entity != player.owner_entity) issues.push_back({"ANIMATION_TRACK_TARGET", path + "/targetEntityId"});
            if (anim_field_is_tint(track.field) ? track.target_component.empty() : !track.target_component.empty())
                issues.push_back({"ANIMATION_TRACK_TARGET", path + "/targetComponentId"});
            if (!channels.insert({track.target_entity, std::string(anim_field_id(track.field)), track.target_component}).second)
                issues.push_back({"ANIMATION_TRACK_DUPLICATE", path});
            const AnimKey* previous = nullptr;
            for (const auto& key : track.keys) {
                ++keys;
                if (previous && key.tick <= previous->tick) issues.push_back({"ANIMATION_KEY_ORDER", path});
                if (key.tick > player.duration_ticks) issues.push_back({"ANIMATION_KEY_RANGE", path});
                if (!anim_field_is_tint(track.field)) {
                    if (!std::isfinite(key.value)) issues.push_back({"ANIMATION_KEY_RANGE", path});
                    if (anim_field_is_scale(track.field) && (std::fabs(key.value) < 1e-6 || std::fabs(key.value) > 10000))
                        issues.push_back({"ANIMATION_SCALE_RANGE", path});
                    if (track.field == AnimField::local_rotation && std::fabs(key.value) > 2000 * std::numbers::pi)
                        issues.push_back({"ANIMATION_KEY_RANGE", path});
                }
                previous = &key;
            }
        }
    }
    if (tracks > 1024 || keys > 65536) issues.push_back({"ANIMATION_PLAN_LIMIT", "#/players"});
    return issues;
}

double anim_sample_scalar(const AnimTrack& track, std::uint64_t clip_tick) {
    const auto span = bracket(track, clip_tick);
    if (!span.left || !span.right) return span.left ? span.left->value : 0;
    const double u = eased(fraction(span, clip_tick), span.left->easing);
    if (track.field == AnimField::local_rotation) {
        // 与场景插值同一口径：最短弧，精确半圈走 +π（y 向下的顺时针）。
        return engine::interpolate_rotation_radians(span.left->value, span.right->value, u);
    }
    return mix(span.left->value, span.right->value, u);
}

std::array<std::uint8_t, 4> anim_sample_rgba(const AnimTrack& track, std::uint64_t clip_tick) {
    const auto span = bracket(track, clip_tick);
    if (!span.left || !span.right) return span.left ? span.left->rgba : std::array<std::uint8_t, 4>{255, 255, 255, 255};
    const double u = eased(fraction(span, clip_tick), span.left->easing);
    std::array<std::uint8_t, 4> out{};
    for (std::size_t channel = 0; channel < 4; ++channel) {
        const double mixed = mix(span.left->rgba[channel], span.right->rgba[channel], u);
        // 就近取整、正中取偶；不做 sRGB 转换，也不预乘。
        out[channel] = static_cast<std::uint8_t>(std::clamp(std::nearbyint(mixed), 0.0, 255.0));
    }
    return out;
}

AnimPlayhead anim_advance(const AnimPlayer& player, std::uint64_t successful_step) {
    if (successful_step == 0) return {0, false};
    const std::uint64_t index = successful_step - 1;
    if (player.loop && player.duration_ticks > 0) return {index % (player.duration_ticks + 1), false};
    const auto tick = std::min(index, player.duration_ticks);
    return {tick, tick >= player.duration_ticks};
}
}
