// Box2D 固定步之后的真实接触距离采样。候选耗尽时不交付部分结果。
#pragma once
#include "engine/physics_geometry.hpp"
#include <box2d/id.h>
#include <string>

namespace gg::runtime::physics {
struct ContactCandidate {
    std::string entity_a, collider_a, entity_b, collider_b;
    bool sensor{};
    double distance_meters{};
    HeightInterval height;
};
struct ContactCandidates {
    std::vector<ContactCandidate> pairs;
    std::size_t visits{};
};
// world 必须由调用方独占。输入为仍存活的受管 shape，UserData 在查询期间保持只读。
ContactCandidates collect_contact_candidates(b2WorldId world,std::span<const b2ShapeId> shapes,
    std::size_t visit_limit=200000);
}
