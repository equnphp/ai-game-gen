// 物理实例只属于一个固定步执行器。对外读取最近发布的状态，不暴露 Box2D 句柄。
#pragma once
#include "engine/world.hpp"
#include "engine/physics_contacts.hpp"
#include "engine/physics_query.hpp"

namespace gg::runtime::physics {
class PhysicsWorld {
    class Impl;
    std::unique_ptr<Impl> impl_;
public:
    PhysicsWorld(const SceneWorld& scene,const Json& bundle);
    ~PhysicsWorld();
    PhysicsWorld(const PhysicsWorld&)=delete;
    void prepare(const SceneWorld& candidate,std::uint64_t tick);
    void abort_prepare() noexcept;
    void commit_step(SceneWorld& candidate,std::uint64_t tick);
    const Json& read_body(const std::string& entity)const;
    const ContactFrame& contacts()const;
    RaycastResult ray(engine::Vec2 origin,engine::Vec2 translation,const QueryFilter&)const;
    OverlapResult overlap(engine::Rect bounds,const QueryFilter&)const;
};
}
