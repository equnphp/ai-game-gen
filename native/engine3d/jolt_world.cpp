#include "engine3d/physics3d.hpp"
#include <Jolt/Jolt.h>
#include <Jolt/RegisterTypes.h>
#include <Jolt/Core/Factory.h>
#include <Jolt/Core/TempAllocator.h>
#include <Jolt/Core/JobSystemSingleThreaded.h>
#include <Jolt/Physics/PhysicsSystem.h>
#include <Jolt/Physics/Body/BodyCreationSettings.h>
#include <Jolt/Physics/Collision/Shape/BoxShape.h>
#include <Jolt/Physics/Collision/Shape/CapsuleShape.h>
#include <Jolt/Physics/Collision/BroadPhase/BroadPhaseLayerInterfaceTable.h>
#include <Jolt/Physics/Collision/ObjectLayerPairFilterTable.h>
#include <Jolt/Physics/Collision/BroadPhase/ObjectVsBroadPhaseLayerFilterTable.h>
#include <Jolt/Physics/Character/CharacterVirtual.h>
#include <cmath>
#include <map>
#include <memory>
#include <mutex>
#include <iostream>

namespace gg::engine3d {
namespace {
constexpr JPH::ObjectLayer non_moving_layer = 0;
constexpr JPH::ObjectLayer moving_layer = 1;
struct JoltRegistration {
    JoltRegistration() {
        JPH::RegisterDefaultAllocator();
        JPH::Factory::sInstance = new JPH::Factory();
        JPH::RegisterTypes();
    }
    ~JoltRegistration() {
        delete JPH::Factory::sInstance;
        JPH::Factory::sInstance = nullptr;
        JPH::UnregisterTypes();
    }
};
void ensure_registration() { static JoltRegistration registration; }
JPH::Vec3 vec3(const Vector3& value) { return JPH::Vec3(static_cast<float>(value[0]), static_cast<float>(value[1]), static_cast<float>(value[2])); }
Vector3 vector3(JPH::Vec3Arg value) {
    return Vector3{{static_cast<double>(value.GetX()), static_cast<double>(value.GetY()), static_cast<double>(value.GetZ())}};
}
JPH::Quat quat(const Quaternion& value) {
    return JPH::Quat(static_cast<float>(value.value[0]), static_cast<float>(value.value[1]),
                     static_cast<float>(value.value[2]), static_cast<float>(value.value[3]));
}
Quaternion quaternion(JPH::QuatArg value) {
    return Quaternion{{static_cast<double>(value.GetX()), static_cast<double>(value.GetY()),
                       static_cast<double>(value.GetZ()), static_cast<double>(value.GetW())}};
}
JPH::RVec3 position(const Vector3& value) { return JPH::RVec3(static_cast<double>(value[0]), static_cast<double>(value[1]), static_cast<double>(value[2])); }

class JoltWorld final : public PhysicsWorld3D {
public:
    explicit JoltWorld(const Json& scene) : worlds_(world_transforms(scene)), scene_(scene) {

        broad_phase_.MapObjectToBroadPhaseLayer(non_moving_layer, JPH::BroadPhaseLayer(0));
        broad_phase_.MapObjectToBroadPhaseLayer(moving_layer, JPH::BroadPhaseLayer(1));
        pair_filter_.EnableCollision(non_moving_layer, moving_layer);
        broad_filter_ = std::make_unique<JPH::ObjectVsBroadPhaseLayerFilterTable>(broad_phase_, 2, pair_filter_, 2);
        allocator_ = std::make_unique<JPH::TempAllocatorImpl>(2 * 1024 * 1024);
        jobs_ = std::make_unique<JPH::JobSystemSingleThreaded>(JPH::cMaxPhysicsJobs);
        physics_.SetGravity(JPH::Vec3(0, static_cast<float>(scene.at("gravity")[1].get<double>()), 0));
        physics_.Init(static_cast<unsigned>(scene.at("objects").size() + 4), 0, 4096, 1024,
                      broad_phase_, *broad_filter_, pair_filter_);
        for (const Json& object : scene.at("objects")) {
            const auto kind = object.at("kind").get<std::string>();
            if (kind == "static" || kind == "door") create_static(object);
            if (kind == "character") create_character(object);
        }

        if (!character_) throw SceneError("SCENE3D_CHARACTER_COUNT", "#/objects");

    }

    void set_door_open(const std::string& id, bool open) override {
        const auto found = doors_.find(id);
        if (found == doors_.end()) throw SceneError("SCENE3D_DOOR_UNKNOWN", "#/objects/" + id);
        const auto state = door_open_.find(id);
        if (state != door_open_.end() && state->second == open) return;
        auto& bodies = physics_.GetBodyInterface();
        if (open) bodies.RemoveBody(found->second);
        else bodies.AddBody(found->second, JPH::EActivation::DontActivate);
        door_open_[id] = open;
    }

    void step(const Vector3& desired_velocity, double gravity_y, double delta_seconds) override {
        if (!character_) throw SceneError("SCENE3D_CHARACTER_MISSING", "#/objects");
        const auto up = character_->GetUp();
        float vertical = character_->GetLinearVelocity().Dot(up);
        if (character_->IsSupported()) vertical = character_->GetGroundVelocity().Dot(up);
        JPH::Vec3 velocity = vec3(desired_velocity);
        velocity.SetY(vertical + static_cast<float>(gravity_y * delta_seconds));
        if (character_->IsSupported() && character_->IsSlopeTooSteep(character_->GetGroundNormal()))
            velocity = character_->CancelVelocityTowardsSteepSlopes(velocity);
        character_->SetLinearVelocity(velocity);
        JPH::CharacterVirtual::ExtendedUpdateSettings settings;
        settings.mStickToFloorStepDown = JPH::Vec3(0, -0.3f, 0);
        settings.mWalkStairsStepUp = JPH::Vec3(0, 0, 0);
        character_->ExtendedUpdate(static_cast<float>(delta_seconds), JPH::Vec3(0, static_cast<float>(gravity_y), 0),
            settings, physics_.GetDefaultBroadPhaseLayerFilter(moving_layer),
            physics_.GetDefaultLayerFilter(moving_layer), {}, {}, *allocator_);
    }

    void teleport(const Vector3& value) override {
        if (!character_) throw SceneError("SCENE3D_CHARACTER_MISSING", "#/objects");
        character_->SetPosition(position(value));
        character_->SetLinearVelocity(JPH::Vec3::sZero());
        character_->RefreshContacts(physics_.GetDefaultBroadPhaseLayerFilter(moving_layer),
            physics_.GetDefaultLayerFilter(moving_layer), {}, {}, *allocator_);
    }

    CharacterSample character() const override {
        if (!character_) throw SceneError("SCENE3D_CHARACTER_MISSING", "#/objects");
        return {vector3(character_->GetPosition()), vector3(character_->GetLinearVelocity()),
                character_->GetGroundState() == JPH::CharacterBase::EGroundState::OnGround,
                character_->GetMaxHitsExceeded()};
    }

private:
    void create_static(const Json& object) {
        const auto id = object.at("id").get<std::string>();
        const Transform& transform = worlds_.at(id);
        const auto& collider = object.at("collider");
        const auto size = collider.at("size");
        const double uniform_scale = transform.scale[0];
        JPH::RefConst<JPH::Shape> shape;
        Vector3 center = transform.translation;
        Quaternion rotation = transform.rotation;
        if (collider.at("shape") == "ramp") {
            if (!collider.contains("rise")) throw SceneError("SCENE3D_RAMP_RISE", "#/objects/" + id + "/collider/rise");
            const double run = size[2].get<double>() * uniform_scale;
            const double rise = collider.at("rise").get<double>() * uniform_scale;
            const double thickness = size[1].get<double>() * uniform_scale;
            const double slope = std::sqrt(run * run + rise * rise);
            const double angle = std::atan2(rise, run);
            const Quaternion local{{-std::sin(angle / 2), 0, 0, std::cos(angle / 2)}};
            const auto normal = rotate(transform.rotation, rotate(local, Vector3{{0, 1, 0}}));
            // 作者位置是坡底中点；盒体中心还需沿世界Y上移半个rise。
            center = Vector3{{center[0], center[1] + rise / 2, center[2]}};
            center = Vector3{{center[0] - normal[0] * thickness / 2,
                              center[1] - normal[1] * thickness / 2,
                              center[2] - normal[2] * thickness / 2}};
            rotation = multiply(transform.rotation, local);
            shape = new JPH::BoxShape(JPH::Vec3(static_cast<float>(size[0].get<double>() * uniform_scale / 2),
                                                static_cast<float>(thickness / 2), static_cast<float>(slope / 2)));
        } else {
            shape = new JPH::BoxShape(JPH::Vec3(static_cast<float>(size[0].get<double>() * uniform_scale / 2),
                                                static_cast<float>(size[1].get<double>() * uniform_scale / 2),
                                                static_cast<float>(size[2].get<double>() * uniform_scale / 2)));
        }
        JPH::BodyCreationSettings settings(shape, position(center), quat(rotation),
                                           JPH::EMotionType::Static, non_moving_layer);
        const auto body = physics_.GetBodyInterface().CreateAndAddBody(settings, JPH::EActivation::DontActivate);
        if (body.IsInvalid()) throw SceneError("SCENE3D_BODY_CREATE", "#/objects/" + id);
        if (object.at("kind") == "door") doors_.emplace(id, body);
    }

    void create_character(const Json& object) {
        const auto id = object.at("id").get<std::string>();
        const Transform& transform = worlds_.at(id);
        const auto& config = object.at("character");
        const double height = config.at("height").get<double>();
        const double radius = config.at("radius").get<double>();
        if (height <= radius * 2 || radius <= 0 || height > 3 || radius > 1)
            throw SceneError("SCENE3D_CAPSULE_DIMENSIONS", "#/objects/" + id + "/character");
        JPH::RefConst<JPH::Shape> capsule = new JPH::CapsuleShape(
            static_cast<float>(height / 2 - radius), static_cast<float>(radius));
        settings_ = new JPH::CharacterVirtualSettings();
        settings_->mShape = capsule;
        settings_->mInnerBodyShape = capsule;
        settings_->mInnerBodyLayer = moving_layer;
        settings_->mShapeOffset = JPH::Vec3(0, static_cast<float>(height / 2), 0);
        settings_->mSupportingVolume = JPH::Plane(JPH::Vec3::sAxisY(), -static_cast<float>(radius));
        settings_->mMaxSlopeAngle = JPH::DegreesToRadians(50.0f);
        settings_->mCharacterPadding = 0.01f;
        settings_->mMaxNumHits = 256;
        character_ = std::make_unique<JPH::CharacterVirtual>(settings_, position(transform.translation),
            quat(transform.rotation), 0, &physics_);
    }

    std::map<std::string, Transform> worlds_;
    const Json& scene_;
    JPH::BroadPhaseLayerInterfaceTable broad_phase_{2, 2};
    JPH::ObjectLayerPairFilterTable pair_filter_{2};
    std::unique_ptr<JPH::ObjectVsBroadPhaseLayerFilterTable> broad_filter_;
    std::unique_ptr<JPH::TempAllocatorImpl> allocator_;
    std::unique_ptr<JPH::JobSystemSingleThreaded> jobs_;
    JPH::PhysicsSystem physics_;
    JPH::Ref<JPH::CharacterVirtualSettings> settings_;
    std::unique_ptr<JPH::CharacterVirtual> character_;
    std::map<std::string, JPH::BodyID> doors_;
    std::map<std::string, bool> door_open_;
};
}

std::unique_ptr<PhysicsWorld3D> make_jolt_world(const Json& scene) {
    // Jolt成员在构造函数体之前初始化，必须先完成Factory与类型注册。
    ensure_registration();
    return std::make_unique<JoltWorld>(scene);
}
}









