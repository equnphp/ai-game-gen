// 聚合 piece 距离并构建候选帧。上一个已提交帧始终只读。
#include "engine/physics_contacts.hpp"
#include <algorithm>
#include <cmath>
#include <exception>
#include <limits>
#include <map>
#include <tuple>

namespace gg::runtime::physics {
namespace {

constexpr auto max_counter = std::numeric_limits<std::uint64_t>::max();

std::string_view kind_name(ContactKind kind) {
    switch (kind) {
        case ContactKind::collision: return "collision";
        case ContactKind::sensor: return "sensor";
    }
    throw Error("PHYSICS_CONTACT_INVALID");
}

std::string_view event_name(ContactEventKind kind) {
    switch (kind) {
        case ContactEventKind::collision_enter: return "collision_enter";
        case ContactEventKind::collision_exit: return "collision_exit";
        case ContactEventKind::sensor_enter: return "sensor_enter";
        case ContactEventKind::sensor_exit: return "sensor_exit";
    }
    throw Error("PHYSICS_CONTACT_INVALID");
}

ContactEventKind event_kind(ContactKind kind, bool entering) {
    if (kind == ContactKind::collision) {
        return entering ? ContactEventKind::collision_enter : ContactEventKind::collision_exit;
    }
    return entering ? ContactEventKind::sensor_enter : ContactEventKind::sensor_exit;
}

bool same_endpoint(ContactEndpointView input, const ContactEndpoint& stored) {
    return input.entity_id == stored.entity_id && input.component_id == stored.component_id;
}

double canonical_zero(double value) { return value == 0 ? 0.0 : value; }

Json endpoint_json(const ContactEndpoint& endpoint) {
    return {{"entityId", endpoint.entity_id}, {"componentId", endpoint.component_id}};
}

}

struct ContactStep::Impl {
    using Key = std::tuple<ContactKind, std::string, std::string>;
    struct PairState {
        const ContactPair* previous = nullptr;
        std::optional<ContactPair> next;
    };

    Impl(const ContactFrame& previous, std::uint64_t tick) : tick(tick), sequence(previous.last_sequence()) {
        for (const auto& pair : previous.active_pairs()) {
            pairs.emplace(Key{pair.kind, pair.a.component_id, pair.b.component_id}, PairState{&pair, {}});
        }
    }

    void add(const ContactSample& sample) {
        const auto name = kind_name(sample.kind);
        auto [a, b] = std::pair{sample.a, sample.b};
        if (b.component_id < a.component_id) {
            std::swap(a, b);
        }
        require(a.component_id != b.component_id &&
            std::isfinite(sample.distance_meters) && sample.distance_meters >= 0 &&
            std::isfinite(sample.height.min) && std::isfinite(sample.height.max) &&
            sample.height.min <= sample.height.max, "PHYSICS_CONTACT_INVALID");
        const double distance = canonical_zero(sample.distance_meters);
        const HeightInterval height{canonical_zero(sample.height.min), canonical_zero(sample.height.max)};

        const auto found = pairs.find(std::tuple{sample.kind, a.component_id, b.component_id});
        const bool was_active = found != pairs.end() && found->second.previous;
        // 远距 piece 不可能改变最小有效距离，先统一忽略，再核对能形成接触的元数据。
        const double threshold = was_active ? contact_keep_distance_meters : contact_enter_distance_meters;
        if (distance > threshold) {
            return;
        }
        if (found != pairs.end()) {
            auto& state = found->second;
            const auto& known = state.next ? *state.next : *state.previous;
            require(same_endpoint(a, known.a) && same_endpoint(b, known.b), "PHYSICS_CONTACT_INVALID");
            if (state.next) {
                require(height.min == known.height.min && height.max == known.height.max, "PHYSICS_CONTACT_INVALID");
                state.next->distance_meters = std::min(known.distance_meters, distance);
                return;
            }
            add_active();
            state.next = ContactPair{known.pair_key, sample.kind, known.a, known.b, distance, height};
            return;
        }

        require(uuid(a.entity_id) && uuid(b.entity_id) && uuid(a.component_id) && uuid(b.component_id),
            "PHYSICS_CONTACT_INVALID");
        add_active();
        // 使用现有的规范 JSON 与 SHA-256；身份只含类别和排序后的组件 ID。
        auto pair_key = hash(Json{{"a", a.component_id}, {"b", b.component_id}, {"kind", name}}.dump());
        ContactPair pair{std::move(pair_key), sample.kind,
            {std::string(a.entity_id), std::string(a.component_id)},
            {std::string(b.entity_id), std::string(b.component_id)}, distance, height};
        pairs.emplace(Key{sample.kind, pair.a.component_id, pair.b.component_id},
            PairState{nullptr, std::move(pair)});
    }

    void add_active() {
        require(active_count < max_active_contact_pairs, "PHYSICS_CONTACT_PAIR_LIMIT");
        ++active_count;
    }

    const std::uint64_t tick, sequence;
    std::map<Key, PairState, std::less<>> pairs;
    std::size_t visits = 0, active_count = 0;
    bool visit_open = false, budget_exceeded = false;
    std::exception_ptr failure;
};

std::span<const ContactEvent> ContactFrame::events_for_tick(std::uint64_t tick) const noexcept {
    return tick == next_tick_ ? std::span<const ContactEvent>(events_) : std::span<const ContactEvent>{};
}

ContactStep::ContactStep(const ContactFrame& previous, std::uint64_t detected_at_tick) {
    require(detected_at_tick == previous.next_tick(), "PHYSICS_CONTACT_TICK_MISMATCH");
    require(detected_at_tick < max_counter, "PHYSICS_CONTACT_TICK_EXHAUSTED");
    impl_ = std::make_unique<Impl>(previous, detected_at_tick);
}

ContactStep::~ContactStep() = default;

bool ContactStep::try_visit() noexcept {
    if (!impl_ || impl_->failure || impl_->budget_exceeded) {
        return false;
    }
    impl_->visit_open = false;
    if (impl_->visits == max_contact_candidate_visits) {
        impl_->budget_exceeded = true;
        return false;
    }
    ++impl_->visits;
    impl_->visit_open = true;
    return true;
}

bool ContactStep::observe(const ContactSample& sample) noexcept {
    if (!impl_ || impl_->failure || impl_->budget_exceeded) {
        return false;
    }
    try {
        require(std::exchange(impl_->visit_open, false), "PHYSICS_CONTACT_VISIT_REQUIRED");
        impl_->add(sample);
        return true;
    } catch (...) {
        // C 回调只停止枚举，异常在离开 Box2D 后由 finish 原样报告。
        impl_->failure = std::current_exception();
        return false;
    }
}

ContactFrame ContactStep::finish() && {
    auto step = std::move(impl_);
    require(step != nullptr, "PHYSICS_CONTACT_STEP_CONSUMED");
    require(!step->budget_exceeded, "PHYSICS_CONTACT_VISIT_LIMIT");
    if (step->failure) {
        std::rethrow_exception(step->failure);
    }

    const auto tick = step->tick;
    ContactFrame next(tick + 1);
    next.active_.reserve(step->active_count);
    for (auto& [_, state] : step->pairs) {
        if (state.next && !state.previous) {
            next.events_.push_back({0, tick, tick + 1, event_kind(state.next->kind, true), *state.next});
        } else if (!state.next && state.previous) {
            // 离开时高度交集可能已不存在。事件携带最后一次有效的接触样本。
            next.events_.push_back({0, tick, tick + 1, event_kind(state.previous->kind, false), *state.previous});
        }
        if (state.next) {
            next.active_.push_back(std::move(*state.next));
        }
    }
    std::ranges::sort(next.active_, {}, &ContactPair::pair_key);
    std::ranges::sort(next.events_, [](const ContactEvent& a, const ContactEvent& b) {
        return std::tie(a.pair.pair_key, a.kind) < std::tie(b.pair.pair_key, b.kind);
    });
    require(next.events_.size() <= max_counter - step->sequence, "PHYSICS_CONTACT_SEQUENCE_EXHAUSTED");
    next.last_sequence_ = step->sequence;
    for (auto& event : next.events_) {
        event.seq = ++next.last_sequence_;
    }
    return next;
}

Json contact_pair_json(const ContactPair& pair) {
    return {
        {"pairKey", pair.pair_key}, {"kind", kind_name(pair.kind)},
        {"a", endpoint_json(pair.a)}, {"b", endpoint_json(pair.b)}, {"distanceMeters", pair.distance_meters},
        {"heightIntervalAuthorUnits", {{"min", pair.height.min}, {"max", pair.height.max}}},
    };
}

Json contact_event_json(const ContactEvent& event) {
    return {
        {"seq", std::to_string(event.seq)},
        {"detectedAtTick", std::to_string(event.detected_at_tick)},
        {"deliverAtTick", std::to_string(event.deliver_at_tick)},
        {"kind", event_name(event.kind)}, {"pair", contact_pair_json(event.pair)},
    };
}

}
