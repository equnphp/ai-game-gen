// 精灵关键帧动画：轨道注册、计划解析与校验、采样与播放头。
// 合同 sprite-animation-tracks-dev.1：首片只接 playOnStart、speed=1、layer=0 的整数采样；
// 不含 seek、事件、控制器与宿主输出。固定档计算不用 FMA 重关联，颜色按编码后的 u8 逐通道插值。
#pragma once
#include "core/schema/value.hpp"
#include "engine/math2d.hpp"
#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <vector>
namespace gg::runtime {

enum class AnimEasing : std::uint8_t { step, linear, ease_in, ease_out, ease_in_out };
enum class AnimField : std::uint8_t { local_x, local_y, local_rotation, local_scale_x, local_scale_y, sprite_tint };

constexpr std::string_view anim_field_id(AnimField field) {
    switch (field) {
        case AnimField::local_x: return "local.x";
        case AnimField::local_y: return "local.y";
        case AnimField::local_rotation: return "local.rotation";
        case AnimField::local_scale_x: return "local.scaleX";
        case AnimField::local_scale_y: return "local.scaleY";
        case AnimField::sprite_tint: return "sprite.tint";
    }
    return "";
}
// 未知路径返回空，由调用方报 ANIMATION_TRACK_UNREGISTERED。
std::optional<AnimField> anim_field(std::string_view id);
constexpr bool anim_field_is_tint(AnimField field) { return field == AnimField::sprite_tint; }
constexpr bool anim_field_is_scale(AnimField field) { return field == AnimField::local_scale_x || field == AnimField::local_scale_y; }

struct AnimKey {
    std::uint64_t tick = 0;
    AnimEasing easing = AnimEasing::linear;
    double value = 0;                         // f64 轨道的值；旋转为弧度
    std::array<std::uint8_t, 4> rgba{255, 255, 255, 255};  // straight RGBA8
};
struct AnimTrack {
    AnimField field = AnimField::local_x;
    std::string target_entity, target_component;  // tint 轨道必须带组件；其余为空
    std::vector<AnimKey> keys;
};
struct AnimPlayer {
    std::string component_id, owner_entity, clip_id, clip_version, clip_source_hash;
    std::uint64_t duration_ticks = 0;
    bool loop = false;
    std::vector<AnimTrack> tracks;
    // 运行态：随候选一起提交或回滚。
    std::uint64_t committed_steps = 0;
    bool finished = false;
};
struct AnimationPlan {
    std::string track_registry_hash, source_kind;
    std::vector<AnimPlayer> players;
};

struct AnimIssue {
    // ANIMATION_TRACK_UNREGISTERED / _TYPE / _TARGET / _DUPLICATE、ANIMATION_PLAYER_DUPLICATE、
    // ANIMATION_KEY_ORDER / _RANGE、ANIMATION_SCALE_RANGE、ANIMATION_LOOP_ZERO、ANIMATION_PLAN_LIMIT
    std::string code, path;
};

// 解析已通过 Schema 校验的 animationPlan 对象；结构语义问题以 issues 返回，issues 非空时 out 不变。
std::vector<AnimIssue> parse_animation_plan(const Json& plan, AnimationPlan& out);
// 与场景无关的计划校验：限额、tick 顺序与范围、缩放幅值、重复轨道、目标归属。
std::vector<AnimIssue> validate_animation_plan(const AnimationPlan& plan);

// 采样：clip_tick 处的值。正好落在键上取键值，首键前保持首值、末键后保持末值。
double anim_sample_scalar(const AnimTrack& track, std::uint64_t clip_tick);
std::array<std::uint8_t, 4> anim_sample_rgba(const AnimTrack& track, std::uint64_t clip_tick);

struct AnimPlayhead {
    std::uint64_t clip_tick = 0;
    bool finished = false;
};
// 第 successful_step 次成功固定步后的播放头：首次采样 0，非循环到 durationTicks 结束，循环周期为 durationTicks+1。
AnimPlayhead anim_advance(const AnimPlayer& player, std::uint64_t successful_step);
}
