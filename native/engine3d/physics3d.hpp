// 物理适配的进程内端口。实现可以替换为测试探针，公共 ABI 不暴露 Jolt body ID。
#pragma once
#include "engine3d/scene3d.hpp"
#include <string>
#include <memory>

namespace gg::engine3d {
struct CharacterSample {
    Vector3 position;
    Vector3 velocity;
    bool grounded = false;
    bool max_contacts_exceeded = false;
};

class PhysicsWorld3D {
public:
    virtual ~PhysicsWorld3D() = default;
    virtual void set_door_open(const std::string& object_id, bool open) = 0;
    virtual void step(const Vector3& desired_velocity, double gravity_y, double delta_seconds) = 0;
    virtual void teleport(const Vector3& position) = 0;
    virtual CharacterSample character() const = 0;
};

std::unique_ptr<PhysicsWorld3D> make_jolt_world(const Json& normalized_scene);
}

