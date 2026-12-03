// 将已通过 Bundle 1.2 结构校验的渲染记录绑定到实际场景来源。
#pragma once
#include "engine/sprite_frame.hpp"

namespace gg::runtime {
SpriteScene bind_sprite_scene(const Json& bundle);
}
