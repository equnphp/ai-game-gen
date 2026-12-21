// 私有的 Jolt 角色控制器桥。场景来自 Core 固定快照，禁止从对话文本构造世界。
#include "engine3d/physics3d.hpp"
#include <cmath>
#include <cstdint>

namespace {
using namespace gg::engine3d;
struct Preview {
    std::unique_ptr<PhysicsWorld3D> world;
    double gravity;
    double speed;
};
bool sample(Preview& state, float* xyz) {
    const auto current = state.world->character();
    if (current.max_contacts_exceeded) return false;
    for (unsigned i=0; i<3; ++i) {
        xyz[i] = static_cast<float>(current.position[i]);
        if (!std::isfinite(xyz[i])) return false;
    }
    return true;
}
}

extern "C" Preview* gg_fps_open(const char* bytes, size_t size, float* xyz) noexcept {
    try {
        if (!bytes || !size || size>1048576 || !xyz) return nullptr;
        const auto body=normalize_scene(gg::Json::parse(bytes, bytes+size));
        if (body.at("objects").size()>64 || !body.at("resources").empty()) return nullptr;
        auto state=std::make_unique<Preview>();
        state->gravity=body.at("gravity")[1].get<double>();
        state->speed=body.at("moveSpeed").get<double>();
        state->world=make_jolt_world(body);
        if (!state->world || !sample(*state,xyz)) return nullptr;
        return state.release();
    } catch (...) {return nullptr;}
}

extern "C" int gg_fps_step(Preview* state, float x, float z, float* xyz) noexcept {
    try {
        if (!state || !xyz || !std::isfinite(x) || !std::isfinite(z) || std::hypot(x,z)>1.0000001) return 0;
        state->world->step(Vector3{{x*state->speed,0,z*state->speed}},state->gravity,1.0/60);
        return sample(*state,xyz)?1:0;
    } catch (...) {return 0;}
}

extern "C" void gg_fps_close(Preview* state) noexcept { delete state; }
