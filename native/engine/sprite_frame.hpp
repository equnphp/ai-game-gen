// 此入口只消费已绑定的整图精灵与已发布场景。首版使用正交主相机。
#pragma once
#include "engine/world.hpp"
#include <array>

namespace gg::runtime {
struct SpriteDraw {
    std::string entity,component;
    std::uint16_t texture_index{};
    engine::Vec2 size,anchor;
    std::array<engine::Vec2,4> uv;
    std::array<std::uint8_t,4> tint;
    bool flip_x{},flip_y{};
    std::int32_t layer{},order{},schedule_ordinal{};
};
struct SpriteScene {
    std::string camera_entity,clear_color;
    std::uint32_t viewport_width{},viewport_height{};
    double zoom{};
    std::vector<std::string> textures;
    std::vector<SpriteDraw> draws;
};
struct SpriteFrame {
    Json payload;
    // 与最终 quad 同序；不将源身份发送给图形执行器。
    std::vector<std::pair<std::string,std::string>> sources;
};
SpriteFrame render_sprite_frame(const SpriteScene& layout,const SceneWorld& world,double alpha,
    std::uint64_t tick,std::uint64_t frame_id,std::uint64_t context_generation);
}
