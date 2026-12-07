// 共享规则以 60 Hz 提交；渲染只能读取最近两个已提交帧，异常不发布部分结果。
#pragma once
#include "engine3d/scene3d.hpp"
#include "engine3d/physics3d.hpp"
#include <deque>
#include <memory>
#include <optional>

namespace gg::engine3d {
inline constexpr std::uint32_t scene3d_tick_rate = 60;
inline constexpr double scene3d_delta_seconds = 1.0 / 60.0;
inline constexpr std::size_t scene3d_max_events_per_tick = 256;
inline constexpr std::size_t scene3d_max_save_bytes = 1048576;

struct InputFrame {
    std::uint64_t tick = 0;
    std::uint64_t sequence = 0;
    double move_x = 0;
    double move_z = 0;
    bool respawn = false;
};

struct DomainEvent {
    std::uint64_t tick = 0;
    std::string type;
    std::string object_id;
    std::string key_id;
    std::uint32_t order = 0;
};

struct ObjectRenderState {
    std::string object_id;
    bool visible = true;
    bool collected = false;
    bool open = false;
    Vector3 translation;
    Quaternion rotation;
};

struct RenderFrame {
    std::uint64_t tick = 0;
    std::uint64_t sequence = 0;
    std::string snapshot_hash;
    Vector3 character_position;
    Quaternion character_rotation;
    bool grounded = false;
    std::uint32_t next_checkpoint = 1;
    bool completed = false;
    std::vector<ObjectRenderState> objects;
};

class Runtime {
public:
    // injected_world 仅供测试注入探针世界；生产路径留空使用 Jolt。
    explicit Runtime(const CompiledScene& scene, const std::optional<Json>& saved = std::nullopt,
                     std::unique_ptr<PhysicsWorld3D> injected_world = {});
    ~Runtime();
    Runtime(const Runtime&) = delete;
    Runtime& operator=(const Runtime&) = delete;

    // tick 与 sequence 必须严格递增。宿主暂停后只提交下一逻辑帧，不补后台欠步。
    const std::vector<DomainEvent>& step(const InputFrame& input);
    RenderFrame interpolated_frame(double alpha) const;
    const RenderFrame& current_frame() const;
    Json save_state() const;
    const std::string& snapshot_hash() const;
    std::uint64_t tick() const;
    bool completed() const;
    bool failed() const;

private:
    void commit(const InputFrame& input, const CharacterSample& character);
    std::unique_ptr<PhysicsWorld3D> physics_;
    Json scene_;
    std::string snapshot_hash_;
    std::map<std::string, Transform> world_;
    std::map<std::string, Json> objects_;
    std::map<std::string, bool> collected_;
    std::map<std::string, bool> open_;
    std::map<std::string, Vector3> checkpoints_;
    std::map<std::string, std::array<double, 3>> triggers_;
    Vector3 character_position_;
    Quaternion character_rotation_;
    double character_height_ = 0;
    double character_radius_ = 0;
    double gravity_y_ = -9.81;
    double move_speed_ = 0;
    std::uint64_t tick_ = 0;
    std::uint64_t sequence_ = 0;
    std::uint32_t next_checkpoint_ = 1;
    std::uint32_t checkpoint_count_ = 0;
    bool completed_ = false;
    bool failed_ = false;
    std::deque<RenderFrame> frames_;
    std::vector<DomainEvent> events_;
};
}

