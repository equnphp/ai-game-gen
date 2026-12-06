#include "engine/physics_query.hpp"
#include "core/schema/value.hpp"
#include <algorithm>
#include <cmath>
#include <exception>
#include <map>
#include <tuple>

namespace gg::runtime::physics {
namespace {
constexpr unsigned max_visits = 200000;
// Box2D 3.1.1 的 B2_HUGE 乘以后端长度单位；本运行时固定后端长度单位为米。
constexpr double backend_coordinate_limit = 100000;
using Key = std::pair<std::string, std::string>;

bool valid_height(HeightInterval value) {
    return std::isfinite(value.min) && std::isfinite(value.max) && value.min <= value.max;
}

void validate(b2WorldId world, double units, const QueryFilter& filter) {
    require(b2World_IsValid(world), "PHYSICS_WORLD_INVALID");
    require(std::isfinite(units) && units > 0 && units <= 100000 && valid_height(filter.height)
        && filter.limit >= 1 && filter.limit <= 128, "PHYSICS_QUERY_INVALID");
}

b2Vec2 metres(engine::Vec2 value, double units) {
    value = {value.x / units, value.y / units};
    // 控制 Box2D 内部平方及差值运算的范围，单纯可表示为 float 仍有可能溢出。
    require(engine::finite(value) && std::abs(value.x) < backend_coordinate_limit
        && std::abs(value.y) < backend_coordinate_limit,
            "PHYSICS_PROFILE_RANGE");
    const b2Vec2 projected{static_cast<float>(value.x), static_cast<float>(value.y)};
    require(std::abs(projected.x) < backend_coordinate_limit && std::abs(projected.y) < backend_coordinate_limit,
            "PHYSICS_PROFILE_RANGE");
    return projected;
}

b2QueryFilter native_filter(const QueryFilter& view) {
    return {query_category_bit, view.mask};
}

struct QueryState {
    const QueryFilter& filter;
    unsigned visits{};
    std::exception_ptr error{};
    void charge(unsigned count) {
        require(count <= max_visits - visits, "PHYSICS_QUERY_BUDGET");
        visits += count;
    }
    void complete(b2TreeStats stats) {
        if (error) std::rethrow_exception(error);
        charge(static_cast<unsigned>(stats.nodeVisits));
        charge(static_cast<unsigned>(stats.leafVisits));
    }
    const ShapeIdentity* identity(b2ShapeId shape) {
        charge(1);
        const auto* value = static_cast<const ShapeIdentity*>(b2Shape_GetUserData(shape));
        require(value && value->category < 32 && valid_height(value->height), "PHYSICS_SHAPE_IDENTITY_INVALID");
        if ((!filter.include_sensors && value->sensor) || !height_intersects(filter.height, value->height)
            || !(category_bit(value->category) & filter.mask)) return nullptr;
        return value;
    }
};

struct RayQuery {
    QueryState state;
    b2Vec2 start;
    engine::Vec2 origin, translation;
    std::map<Key, RayHit> closest;

    void record(const ShapeIdentity& shape, float fraction, b2Vec2 normal, bool initial) {
        const auto point = origin + translation * double(fraction);
        const RayHit next{shape.entity, shape.collider, fraction, point, {normal.x, normal.y}, initial, shape.sensor};
        require(std::isfinite(fraction) && fraction >= 0 && fraction <= 1
            && engine::finite(point) && engine::finite(next.normal), "PHYSICS_QUERY_NON_FINITE");
        const auto [found, added] = closest.try_emplace({shape.entity, shape.collider}, next);
        if (added) return;
        const auto order = [](const RayHit& hit) {
            return std::tuple(hit.fraction, !hit.initial_overlap, hit.normal.x, hit.normal.y);
        };
        if (order(next) < order(found->second)) found->second = next;
    }
};

bool point_candidate(b2ShapeId shape, void* context) {
    auto& query = *static_cast<RayQuery*>(context);
    if (query.state.error) return false;
    try {
        if (const auto* id = query.state.identity(shape); id && b2Shape_TestPoint(shape, query.start)) {
            query.record(*id, 0, {}, true);
        }
        return true;
    } catch (...) {
        // C 库回调不能展开 C++ 异常。让访问停止并在回到 actor 后抛出原错误。
        query.state.error = std::current_exception();
        return false;
    }
}

float ray_candidate(b2ShapeId shape, b2Vec2, b2Vec2 normal, float fraction, void* context) {
    auto& query = *static_cast<RayQuery*>(context);
    if (query.state.error) return 0;
    try {
        if (const auto* id = query.state.identity(shape)) query.record(*id, fraction, normal, false);
        return 1; // 不因当前命中缩短查询，顺序和 limit 均在业务去重之后处理。
    } catch (...) {
        query.state.error = std::current_exception();
        return 0;
    }
}

b2ShapeProxy shape_proxy(b2ShapeId shape) {
    switch (b2Shape_GetType(shape)) {
    case b2_circleShape: {
        const auto c = b2Shape_GetCircle(shape);
        return b2MakeProxy(&c.center, 1, c.radius);
    }
    case b2_polygonShape: {
        const auto p = b2Shape_GetPolygon(shape);
        return b2MakeProxy(p.vertices, p.count, p.radius);
    }
    case b2_capsuleShape: {
        const auto c = b2Shape_GetCapsule(shape);
        const b2Vec2 points[]{c.center1, c.center2};
        return b2MakeProxy(points, 2, c.radius);
    }
    case b2_segmentShape: {
        const auto s = b2Shape_GetSegment(shape);
        const b2Vec2 points[]{s.point1, s.point2};
        return b2MakeProxy(points, 2, 0);
    }
    case b2_chainSegmentShape: {
        const auto s = b2Shape_GetChainSegment(shape).segment;
        const b2Vec2 points[]{s.point1, s.point2};
        return b2MakeProxy(points, 2, 0);
    }
    default: throw Error("PHYSICS_SHAPE_UNSUPPORTED");
    }
}

struct OverlapQuery {
    QueryState state;
    b2ShapeProxy bounds;
    std::map<Key, ColliderHit> colliders;
};

bool overlap_candidate(b2ShapeId shape, void* context) {
    auto& query = *static_cast<OverlapQuery*>(context);
    if (query.state.error) return false;
    try {
        const auto* id = query.state.identity(shape);
        if (!id) return true;
        const b2DistanceInput input{query.bounds, shape_proxy(shape), b2Transform_identity,
            b2Body_GetTransform(b2Shape_GetBody(shape)), true};
        b2SimplexCache cache{};
        const auto distance = b2ShapeDistance(&input, &cache, nullptr, 0).distance;
        require(std::isfinite(distance), "PHYSICS_QUERY_NON_FINITE");
        // Box2D 的内置 OverlapShape 接受近距离，本合同只返回已真实相交的形状。
        if (distance <= 0) query.colliders.try_emplace({id->entity, id->collider}, ColliderHit{id->entity, id->collider});
        return true;
    } catch (...) {
        query.state.error = std::current_exception();
        return false;
    }
}
}

RaycastResult raycast(b2WorldId world, double units, engine::Vec2 origin, engine::Vec2 translation,
                     const QueryFilter& filter) {
    validate(world, units, filter);
    const auto start = metres(origin, units);
    const auto displacement = metres(translation, units);
    (void)metres(origin + translation, units);
    RayQuery query{{filter}, start, origin, translation, {}};
    query.state.complete(b2World_OverlapAABB(world, {start, start}, native_filter(filter), point_candidate, &query));
    if (displacement.x != 0 || displacement.y != 0) {
        query.state.complete(b2World_CastRay(world, start, displacement, native_filter(filter), ray_candidate, &query));
    }
    RaycastResult result;
    for (auto& [key, hit] : query.closest) result.hits.push_back(std::move(hit));
    std::ranges::sort(result.hits, [](const RayHit& a, const RayHit& b) {
        return std::tie(a.fraction,a.entity,a.collider) < std::tie(b.fraction,b.entity,b.collider);
    });
    result.truncated = result.hits.size() > filter.limit;
    if (result.truncated) result.hits.resize(filter.limit);
    return result;
}

OverlapResult overlap_aabb(b2WorldId world, double units, engine::Rect bounds, const QueryFilter& filter) {
    validate(world, units, filter);
    require(bounds.minimum.x <= bounds.maximum.x && bounds.minimum.y <= bounds.maximum.y, "PHYSICS_QUERY_INVALID");
    const auto lower = metres(bounds.minimum, units), upper = metres(bounds.maximum, units);
    const b2Vec2 points[]{lower, {upper.x,lower.y}, upper, {lower.x,upper.y}};
    OverlapQuery query{{filter}, b2MakeProxy(points,4,0), {}};
    query.state.complete(b2World_OverlapAABB(world, {lower,upper}, native_filter(filter), overlap_candidate, &query));
    OverlapResult result;
    for (auto& [key, hit] : query.colliders) {
        if (result.colliders.size() == filter.limit) break;
        result.colliders.push_back(std::move(hit));
    }
    result.truncated = query.colliders.size() > filter.limit;
    return result;
}
}
