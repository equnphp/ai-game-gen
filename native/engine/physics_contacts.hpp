// Box2D 求解后的业务接触差分。调用方只在整个物理固定步成功时发布结果。
#pragma once
#include "core/schema/value.hpp"
#include "engine/physics_geometry.hpp"
#include <memory>
#include <span>

namespace gg::runtime::physics {

inline constexpr double contact_enter_distance_meters = 0.005;
inline constexpr double contact_keep_distance_meters = 0.01;
inline constexpr std::size_t max_active_contact_pairs = 8192;
inline constexpr std::size_t max_contact_candidate_visits = 200000;

enum class ContactKind { collision, sensor };
enum class ContactEventKind { collision_enter, collision_exit, sensor_enter, sensor_exit };

struct ContactEndpointView {
    std::string_view entity_id, component_id;
};

struct ContactSample {
    ContactKind kind;
    ContactEndpointView a, b;
    double distance_meters;
    HeightInterval height;  // 两碰撞体有效高度闭区间的交集，使用作者单位。
};

struct ContactEndpoint {
    std::string entity_id, component_id;
    bool operator==(const ContactEndpoint&) const = default;
};

struct ContactPair {
    std::string pair_key;
    ContactKind kind;
    ContactEndpoint a, b;
    double distance_meters;
    HeightInterval height;
};

struct ContactEvent {
    std::uint64_t seq, detected_at_tick, deliver_at_tick;
    ContactEventKind kind;
    ContactPair pair;
};

class ContactFrame {
public:
    explicit ContactFrame(std::uint64_t first_tick = 0) : next_tick_(first_tick) {}

    std::uint64_t next_tick() const noexcept { return next_tick_; }
    std::uint64_t last_sequence() const noexcept { return last_sequence_; }
    std::span<const ContactPair> active_pairs() const noexcept { return active_; }
    // 只在规定的目标固定步打开本批事件。重复读取不消费，由世界提交决定是否交付。
    std::span<const ContactEvent> events_for_tick(std::uint64_t tick) const noexcept;

private:
    friend class ContactStep;
    std::uint64_t next_tick_, last_sequence_ = 0;
    std::vector<ContactPair> active_;
    std::vector<ContactEvent> events_;
};

class ContactStep {
public:
    // 枚举和 finish 期间保留 previous 实例及其内容。
    ContactStep(const ContactFrame& previous, std::uint64_t detected_at_tick);
    ContactStep(const ContactFrame&&, std::uint64_t) = delete;
    ~ContactStep();
    ContactStep(const ContactStep&) = delete;
    ContactStep& operator=(const ContactStep&) = delete;

    // 每次候选访问在过滤或 GJK 前计费，包括被过滤、重复和远距访问。
    // C 回调可在 false 时立即停止。每次成功计费最多提交一个已通过过滤的样本。
    bool try_visit() noexcept;
    bool observe(const ContactSample& sample) noexcept;

    // 保留 previous 直到完成；任何失败都不产生可发布的帧。
    ContactFrame finish() &&;

private:
    struct Impl;
    std::unique_ptr<Impl> impl_;
};

Json contact_pair_json(const ContactPair& pair);
Json contact_event_json(const ContactEvent& event);

}
