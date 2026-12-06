// 物理查询只读最近提交的 Box2D world。调用方在世界 actor 上保证后端及 userData 的生命周期。
#pragma once
#include "engine/physics_geometry.hpp"
#include <box2d/box2d.h>
#include <string>

namespace gg::runtime::physics {
// 给 Box2D 查询保留专用 mask 位。实体 categoryBits 只使用低 32 位，保留位不产生求解器配对。
inline constexpr std::uint64_t query_category_bit = std::uint64_t{1} << 63;
struct ShapeIdentity {
    std::string entity, collider;
    unsigned category{};
    std::uint32_t mask{};
    bool sensor{};
    HeightInterval height;
};

struct QueryFilter {
    HeightInterval height;
    std::uint32_t mask = ~std::uint32_t{};
    bool include_sensors = false;
    unsigned limit = 128;
};
struct RayHit {
    std::string entity, collider;
    double fraction{};
    engine::Vec2 point, normal;
    bool initial_overlap{}, sensor{};
};
struct ColliderHit { std::string entity, collider; };
struct RaycastResult { std::vector<RayHit> hits; bool truncated{}; };
struct OverlapResult { std::vector<ColliderHit> colliders; bool truncated{}; };

// 坐标的入参和返回位置都使用作者单位；方向和 fraction 不转单位。
RaycastResult raycast(b2WorldId world, double units_per_meter, engine::Vec2 origin,
                     engine::Vec2 translation, const QueryFilter& filter);
OverlapResult overlap_aabb(b2WorldId world, double units_per_meter, engine::Rect bounds,
                           const QueryFilter& filter);
}
