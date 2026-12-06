// 用真实静态 Box2D 形状核对查询过滤、几何和排序。
#include "engine/physics_query.hpp"
#include "core/schema/value.hpp"
#include <cmath>
#include <deque>
#include <iostream>
#include <limits>
#include <utility>

namespace {
using namespace gg::runtime::physics;
void check(bool condition, const char* description) {
    if (!condition) throw std::runtime_error(description);
}

struct Scene {
    std::deque<ShapeIdentity> identities;
    b2WorldId world;
    Scene() {
        auto def = b2DefaultWorldDef();
        def.workerCount = 0;
        world = b2CreateWorld(&def);
    }
    ~Scene() { b2DestroyWorld(world); }

    void circle(float x, float y, float radius, ShapeIdentity identity) {
        auto body = b2DefaultBodyDef();
        body.position = {x,y};
        const auto handle = b2CreateBody(world, &body);
        auto shape = b2DefaultShapeDef();
        shape.userData = &identities.emplace_back(std::move(identity));
        const auto& id = identities.back();
        shape.isSensor = id.sensor;
        shape.filter.categoryBits = category_bit(id.category);
        shape.filter.maskBits = query_category_bit | id.mask;
        const b2Circle circle{{},radius};
        b2CreateCircleShape(handle, &shape, &circle);
    }
};

void basic_queries() {
    Scene scene;
    scene.circle(3,0,1,{"z","duplicate",0,0,false,{0,1}});
    scene.circle(4,0,1,{"z","duplicate",0,0,false,{0,1}});
    scene.circle(3,0,1,{"a","tie",0,0,false,{1,2}});
    scene.circle(0,0,1,{"i","inside",0,0,false,{1,1}});
    scene.circle(2,0,.5,{"s","sensor",1,0,true,{1,1}});
    scene.circle(1,0,.2,{"h","unrelated-height",0,0,false,{2,3}});
    const QueryFilter vertical{.height={1,1}, .mask=3};
    const auto hits = raycast(scene.world, 10, {}, {100,0}, vertical);
    check(hits.hits.size()==3 && !hits.truncated, "ray deduplication or query mask with zero collision masks");
    const auto& first = hits.hits[0];
    check(first.entity=="i" && first.initial_overlap && first.fraction==0 && first.normal.x==0
          && first.normal.y==0 && first.point.x==0 && first.point.y==0, "initial hit semantics");
    check(hits.hits[1].entity=="a" && hits.hits[2].entity=="z", "ray equal-fraction stable order");
    check(std::abs(hits.hits[2].fraction-0.2)<1e-6 && std::abs(hits.hits[2].point.x-20)<1e-5
          && hits.hits[2].normal.x==-1 && hits.hits[2].normal.y==0, "nearest piece and author-unit hit location");
    auto with_sensor = vertical;
    with_sensor.include_sensors = true;
    with_sensor.limit = 2;
    const auto limited = raycast(scene.world,10,{}, {100,0},with_sensor);
    check(limited.hits.size()==2 && limited.truncated && limited.hits[1].entity=="s"
          && limited.hits[1].sensor, "ray sensor and truncate after sorting");
    auto different_mask = with_sensor;
    different_mask.mask = 2;
    const auto sensor_only = raycast(scene.world,10,{}, {100,0},different_mask);
    check(sensor_only.hits.size()==1 && sensor_only.hits[0].sensor, "query category mask");
    const auto point = raycast(scene.world,10,{}, {},vertical);
    check(point.hits.size()==1 && point.hits[0].initial_overlap, "zero ray tests containments only");
    const auto overlaps = overlap_aabb(scene.world,10,{{-20,-20},{60,20}},vertical);
    check(overlaps.colliders.size()==3 && overlaps.colliders[0].entity=="a" &&
          overlaps.colliders[1].entity=="i" && overlaps.colliders[2].entity=="z" && !overlaps.truncated,
          "overlap stable order and source piece deduplication");

    // 原点圆的代理 AABB 含 (0.9,0.9)m，但圆和查询盒不相交。
    const auto false_positive = overlap_aabb(scene.world,10,{{9,9},{9.5,9.5}},vertical);
    check(false_positive.colliders.empty(), "circle AABB corner is not exact intersection");
    const auto tangent = overlap_aabb(scene.world,10,{{10,0},{11,1}},vertical);
    check(tangent.colliders.size()==1 && tangent.colliders[0].entity=="i", "closed geometry tangent");
    const auto almost_touching = overlap_aabb(scene.world,10,{{10.001,0},{11,1}},vertical);
    check(almost_touching.colliders.empty(), "positive distance is rejected within Box2D default overlap tolerance");
}

void invalid_queries() {
    Scene scene;
    const QueryFilter filter{.height={0,0}};
    try {
        (void)raycast(scene.world,1,{}, {std::numeric_limits<double>::infinity(),0},filter);
        throw std::runtime_error("nonfinite geometry accepted");
    } catch (const gg::Error& error) {
        check(error.code=="PHYSICS_PROFILE_RANGE", "nonfinite geometry error");
    }
    try {
        (void)overlap_aabb(scene.world,1,{{2,2},{1,1}},filter);
        throw std::runtime_error("reversed AABB accepted");
    } catch (const gg::Error& error) {
        check(error.code=="PHYSICS_QUERY_INVALID", "reversed AABB error");
    }
}
}

int main() {
    try {
        basic_queries();
        invalid_queries();
        std::cout << "PASS committed Box2D ray and exact overlaps\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
