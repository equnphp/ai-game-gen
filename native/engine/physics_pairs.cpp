// 只读后端 piece，候选宽相使用 Box2D 树，实际距离使用公开的 GJK 接口。
#include "engine/physics_pairs.hpp"
#include "engine/physics_query.hpp"
#include "engine/physics_contacts.hpp"
#include <box2d/box2d.h>
#include <algorithm>
#include <cmath>
#include <exception>
#include <map>

namespace gg::runtime::physics {
namespace {
struct Piece {
    b2ShapeId shape;
    b2BodyId body;
    const ShapeIdentity* source;
    b2ShapeProxy proxy;
    b2Transform transform;
};
using Pieces = std::map<std::uint64_t,Piece>;
using Key = std::pair<std::string_view,std::string_view>;
using Pairs = std::map<Key,ContactCandidate>;

b2ShapeProxy proxy(b2ShapeId shape) {
    switch(b2Shape_GetType(shape)) {
    case b2_circleShape: {
        const auto circle=b2Shape_GetCircle(shape);
        return b2MakeProxy(&circle.center,1,circle.radius);
    }
    case b2_polygonShape: {
        const auto polygon=b2Shape_GetPolygon(shape);
        return b2MakeProxy(polygon.vertices,polygon.count,polygon.radius);
    }
    default:throw Error("PHYSICS_SHAPE_UNSUPPORTED");
    }
}

b2AABB search_bounds(b2ShapeId shape) {
    const auto aabb=b2Shape_GetAABB(shape);
    constexpr auto extension=static_cast<float>(contact_keep_distance_meters);
    return {{aabb.lowerBound.x-extension,aabb.lowerBound.y-extension},
        {aabb.upperBound.x+extension,aabb.upperBound.y+extension}};
}

bool same_collider(const Piece& a,const Piece& b) {
    const auto& x=*a.source;
    const auto& y=*b.source;
    return B2_ID_EQUALS(a.body,b.body) && x.entity==y.entity && x.category==y.category
        && x.mask==y.mask && x.sensor==y.sensor && x.height.min==y.height.min && x.height.max==y.height.max;
}

struct Query {
    const Pieces& pieces;
    Pairs pairs;
    std::size_t limit,visits=0;
    const Piece* source=nullptr;
    std::uint64_t source_id{};
    bool exhausted=false;
    std::exception_ptr error;

    void examine(b2ShapeId shape) {
        const auto id=b2StoreShapeId(shape);
        if(id<=source_id)return; // 自件和反向重复从预算中收费，但不再运行 GJK。
        const auto found=pieces.find(id);
        if(found==pieces.end())return;
        const auto& other=found->second;
        if(B2_ID_EQUALS(source->body,other.body))return;
        const auto left=source->source->collider<other.source->collider?source:&other;
        const auto right=left==source?&other:source;
        const auto& a=*left->source;
        const auto& b=*right->source;
        if(a.collider==b.collider || !height_intersects(a.height,b.height) ||
            !collision_masks_allow(a.category,a.mask,b.category,b.mask))return;

        b2DistanceInput input{left->proxy,right->proxy,left->transform,right->transform,true};
        auto cache=b2_emptySimplexCache;
        const double distance=b2ShapeDistance(&input,&cache,nullptr,0).distance;
        require(std::isfinite(distance) && distance>=0,"PHYSICS_CONTACT_DISTANCE_INVALID");
        if(distance>contact_keep_distance_meters)return;
        const Key key{a.collider,b.collider};
        const auto pair=pairs.find(key);
        if(pair!=pairs.end()) {
            pair->second.distance_meters=std::min(pair->second.distance_meters,distance);
            return;
        }
        pairs.emplace(key,ContactCandidate{a.entity,a.collider,b.entity,b.collider,a.sensor||b.sensor,distance,
            {std::max(a.height.min,b.height.min),std::min(a.height.max,b.height.max)}});
    }
};

bool candidate(b2ShapeId shape,void* opaque) noexcept {
    auto& query=*static_cast<Query*>(opaque);
    if(query.error || query.exhausted)return false;
    if(query.visits==query.limit) {
        query.exhausted=true;
        return false;
    }
    ++query.visits;
    try {
        query.examine(shape);
        return true;
    } catch (...) {
        // C 回调终止查询；在回到 C++ 主调用之后抛出原失败。
        query.error=std::current_exception();
        return false;
    }
}
}

ContactCandidates collect_contact_candidates(b2WorldId world,std::span<const b2ShapeId> shapes,std::size_t limit) {
    require(b2World_IsValid(world),"PHYSICS_WORLD_INVALID");
    require(shapes.size()<=40000,"PHYSICS_SHAPE_LIMIT");
    require(limit<=max_contact_candidate_visits,"PHYSICS_CONTACT_VISIT_LIMIT");
    Pieces pieces;
    std::map<std::string_view,const Piece*> colliders;
    for(const auto shape:shapes) {
        require(b2Shape_IsValid(shape) && b2StoreWorldId(b2Shape_GetWorld(shape))==b2StoreWorldId(world),
            "PHYSICS_SHAPE_INVALID");
        const auto id=b2StoreShapeId(shape);
        if(pieces.contains(id))continue;
        const auto body=b2Shape_GetBody(shape);
        if(!b2Body_IsEnabled(body))continue;
        const auto* identity=static_cast<const ShapeIdentity*>(b2Shape_GetUserData(shape));
        require(identity && !identity->entity.empty() && !identity->collider.empty()
            && identity->sensor==b2Shape_IsSensor(shape),"PHYSICS_SHAPE_IDENTITY_INVALID");
        (void)category_bit(identity->category);
        require(std::isfinite(identity->height.min) && std::isfinite(identity->height.max) &&
            identity->height.min<=identity->height.max,"PHYSICS_HEIGHT_INVALID");
        const auto& bound=pieces.emplace(id,Piece{shape,body,identity,proxy(shape),b2Body_GetTransform(body)}).first->second;
        const auto [collider,first]=colliders.emplace(identity->collider,&bound);
        require(first || same_collider(*collider->second,bound),"PHYSICS_SHAPE_IDENTITY_INVALID");
    }
    Query query{pieces,{},limit,0,nullptr,0,false,{}};
    const b2QueryFilter filter{query_category_bit,UINT32_MAX};
    for(const auto& [id,source]:pieces) {
        query.source=&source;
        query.source_id=id;
        b2World_OverlapAABB(world,search_bounds(source.shape),filter,candidate,&query);
        if(query.error)std::rethrow_exception(query.error);
        require(!query.exhausted,"PHYSICS_CONTACT_VISIT_LIMIT");
    }
    ContactCandidates result;
    result.visits=query.visits;
    result.pairs.reserve(query.pairs.size());
    for(auto& [key,pair]:query.pairs)result.pairs.push_back(std::move(pair));
    return result;
}
}
