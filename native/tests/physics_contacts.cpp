// 独立物理接触向量。使用真实共享哈希和合同校验器，几何距离由可控样本提供。
#include "engine/physics_contacts.hpp"
#include <algorithm>
#include <array>
#include <cmath>
#include <cstdio>
#include <fstream>
#include <iostream>
#include <iterator>
#include <limits>

namespace {
using namespace gg::runtime::physics;
using gg::Json;

constexpr ContactEndpointView first{
    "00000000-0000-4000-8000-000000000001", "00000000-0000-4000-8000-000000000003"};
constexpr ContactEndpointView second{
    "00000000-0000-4000-8000-000000000002", "00000000-0000-4000-8000-000000000004"};
constexpr ContactEndpointView third{
    "00000000-0000-4000-8000-000000000005", "00000000-0000-4000-8000-000000000006"};

void check(bool ok, std::string_view message) {
    if (!ok) {
        throw std::runtime_error(std::string(message));
    }
}

template<class Work>
void expect_error(Work run, std::string_view code) {
    try {
        run();
    } catch (const gg::Error& error) {
        check(error.code == code, error.code);
        return;
    }
    throw std::runtime_error(std::string("expected ") + std::string(code));
}

void submit(ContactStep& step, const ContactSample& sample) {
    check(step.try_visit() && step.observe(sample), "valid candidate rejected");
}

ContactFrame reduce(const ContactFrame& previous, std::span<const ContactSample> samples) {
    ContactStep step(previous, previous.next_tick());
    for (const auto& sample : samples) {
        submit(step, sample);
    }
    return std::move(step).finish();
}

Json event_json(const ContactFrame& frame) {
    Json result = Json::array();
    for (const auto& event : frame.events_for_tick(frame.next_tick())) {
        result.push_back(contact_event_json(event));
    }
    return result;
}

void thresholds() {
    for (const auto kind : {ContactKind::collision, ContactKind::sensor}) {
        const auto enter = kind == ContactKind::collision ? ContactEventKind::collision_enter : ContactEventKind::sensor_enter;
        const auto exit = kind == ContactKind::collision ? ContactEventKind::collision_exit : ContactEventKind::sensor_exit;
        const auto just_over_enter = std::nextafter(contact_enter_distance_meters, 1.0);
        const auto just_over_keep = std::nextafter(contact_keep_distance_meters, 1.0);
        ContactFrame initial;
        auto miss = reduce(initial, std::array{ContactSample{kind, first, second, just_over_enter, {1, 4}}});
        check(miss.active_pairs().empty() && miss.events_for_tick(1).empty(), "false entry");
        auto touch = reduce(miss, std::array{ContactSample{kind, second, first, contact_enter_distance_meters, {1, 4}}});
        check(touch.active_pairs().size() == 1, "enter limit must include equality");
        const auto events = touch.events_for_tick(2);
        check(touch.events_for_tick(1).empty() && touch.events_for_tick(3).empty(), "event delivered outside T+1");
        check(events.size() == 1 && events[0].kind == enter && events[0].seq == 1 &&
            events[0].detected_at_tick == 1 && events[0].deliver_at_tick == 2, "enter timing or sequence");
        auto keep = reduce(touch, std::array{ContactSample{kind, first, second, contact_keep_distance_meters, {2, 2}}});
        check(keep.active_pairs().size() == 1 && keep.active_pairs()[0].height.min == 2 &&
            keep.events_for_tick(3).empty(), "keep limit or zero-thickness height");
        auto gone = reduce(keep, std::array{ContactSample{kind, first, second, just_over_keep, {2, 2}}});
        check(gone.active_pairs().empty(), "pair above keep distance retained");
        const auto exits = gone.events_for_tick(4);
        check(exits.size() == 1 && exits[0].kind == exit && exits[0].seq == 2 &&
            exits[0].pair.distance_meters == contact_keep_distance_meters, "exit sample or sequence");
    }
}

void normalize_and_filter(const Json& schema) {
    ContactFrame initial;
    std::array samples{
        ContactSample{ContactKind::collision, first, second, 0.004, {1, 4}},
        ContactSample{ContactKind::collision, second, first, 0.002, {1, 4}},
        ContactSample{ContactKind::sensor, first, second, 0, {1, 4}},
        ContactSample{ContactKind::sensor, third, first, 0, {2, 3}},
    };
    auto previous = reduce(initial, samples);
    std::ranges::reverse(samples);
    auto reversed = reduce(initial, samples);
    const auto events = event_json(previous);
    check(events.size() == 3 && events == event_json(reversed), "different piece order changed logical results");
    const auto active = previous.active_pairs();
    check(std::ranges::is_sorted(active, {}, &ContactPair::pair_key), "active records not sorted by pairKey");
    const auto left = std::ranges::find(active, ContactKind::collision, &ContactPair::kind);
    check(left != active.end() && left->a.component_id == first.component_id &&
        left->b.component_id == second.component_id && left->distance_meters == 0.002, "normalization or piece minimum");
    check(left->pair_key == "sha256:7e475b4b7f71c3c98af8fb3c57a204e97bb0ab236d629ab4e18441972c9dc5c8",
        "unexpected canonical SHA-256");
    gg::schema_check_definition(Json{{"completedTick", "1"}, {"bodies", Json::array()}, {"events", events}},
        schema, "/$defs/returns/PhysicsWorld.commit_step.v1");

    ContactStep change(previous, 1);
    // first/second 的碰撞失去高度交集，first/third 被类别掩码过滤。两个访问都计费。
    check(change.try_visit() && change.try_visit(), "failed to charge filtered candidate visits");
    submit(change, {ContactKind::sensor, second, first, 0.009, {1, 3}});
    const auto filtered = std::move(change).finish();
    const auto exits = filtered.events_for_tick(2);
    check(filtered.active_pairs().size() == 1 && exits.size() == 2, "filtered pair did not exit on same step");
    check(std::ranges::any_of(exits, [](const ContactEvent& e) {
        return e.kind == ContactEventKind::collision_exit && e.pair.height.min == 1 && e.pair.height.max == 4;
    }), "exit did not retain last known height intersection");
    check(exits[0].seq == 4 && exits[1].seq == 5 && exits[0].pair.pair_key < exits[1].pair.pair_key,
        "exit order or sequence after first delivery");
}

std::string identifier(unsigned n) {
    std::array<char, 37> buf{};
    std::snprintf(buf.data(), buf.size(), "00000000-0000-4000-8000-%012x", n);
    return buf.data();
}

bool submit_indexed(ContactStep& step, unsigned index) {
    const auto component = identifier(index);
    return step.try_visit() && step.observe({ContactKind::collision, first, {second.entity_id, component}, 0, {1, 2}});
}

void budgets() {
    ContactFrame initial;
    ContactStep exact(initial, 0);
    for (unsigned i = 0; i < max_active_contact_pairs; ++i) {
        check(submit_indexed(exact, 100 + i), "early active pair budget failure");
    }
    const auto full = std::move(exact).finish();
    check(full.active_pairs().size() == max_active_contact_pairs, "exact pair limit not accepted");
    ContactStep replace(full, 1);
    for (unsigned i = 0; i < max_active_contact_pairs; ++i) {
        check(submit_indexed(replace, 10000 + i), "old exits incorrectly consume the active budget");
    }
    const auto replaced = std::move(replace).finish();
    check(replaced.events_for_tick(2).size() == 2 * max_active_contact_pairs, "maximum full pair replacement truncated");

    ContactStep overflow(full, 1);
    for (unsigned i = 0; i < max_active_contact_pairs; ++i) {
        check(submit_indexed(overflow, 100 + i), "unexpected failure before cap");
    }
    check(!submit_indexed(overflow, 20000), "8193rd active pair admitted");
    expect_error([&] { std::move(overflow).finish(); }, "PHYSICS_CONTACT_PAIR_LIMIT");
    check(full.events_for_tick(1).size() == max_active_contact_pairs && full.next_tick() == 1,
        "pair budget failure modified the committed frame");

    ContactStep visits(initial, 0);
    for (std::size_t i = 0; i < max_contact_candidate_visits; ++i) {
        check(visits.try_visit(), "early visit budget failure");
    }
    check(std::move(visits).finish().active_pairs().empty(), "exactly 200000 filtered candidates must pass");
    ContactStep excess(full, 1);
    submit(excess, {ContactKind::collision, first, second, 0, {0, 0}});
    for (std::size_t i = 1; i < max_contact_candidate_visits; ++i) {
        check(excess.try_visit(), "early visit budget failure after an accepted sample");
    }
    check(!excess.try_visit(), "200001st visit admitted");
    expect_error([&] { std::move(excess).finish(); }, "PHYSICS_CONTACT_VISIT_LIMIT");
    check(full.active_pairs().size() == max_active_contact_pairs, "visit failure erased prior active contacts");
}

void failures() {
    ContactFrame initial;
    auto valid = ContactSample{ContactKind::collision, first, second, 0, {1, 2}};
    auto invalid = valid;
    invalid.distance_meters = std::numeric_limits<double>::quiet_NaN();
    ContactStep next(initial, 0);
    submit(next, valid);
    check(next.try_visit() && !next.observe(invalid), "nonfinite GJK accepted");
    check(!next.try_visit(), "failed callback allowed more processing");
    expect_error([&] { std::move(next).finish(); }, "PHYSICS_CONTACT_INVALID");
    check(initial.active_pairs().empty() && initial.events_for_tick(1).empty(), "failure published a partial frame");
    expect_error([&] { std::move(next).finish(); }, "PHYSICS_CONTACT_STEP_CONSUMED");

    ContactStep unbilled(initial, 0);
    check(!unbilled.observe(valid), "uncharged sample accepted");
    expect_error([&] { std::move(unbilled).finish(); }, "PHYSICS_CONTACT_VISIT_REQUIRED");
    auto conflicting = valid;
    conflicting.height = {1, 3};
    for (bool reverse : {false, true}) {
        ContactStep inconsistent(initial, 0);
        submit(inconsistent, reverse ? conflicting : valid);
        check(inconsistent.try_visit() && !inconsistent.observe(reverse ? valid : conflicting), "inconsistent pieces admitted");
        expect_error([&] { std::move(inconsistent).finish(); }, "PHYSICS_CONTACT_INVALID");
    }
    expect_error([&] { ContactStep bad_tick(initial, 1); }, "PHYSICS_CONTACT_TICK_MISMATCH");
    const auto max_tick = std::numeric_limits<std::uint64_t>::max();
    const ContactFrame at_end(max_tick);
    expect_error([&] { ContactStep exhausted(at_end, max_tick); }, "PHYSICS_CONTACT_TICK_EXHAUSTED");
}

}

int main(int argc, char** argv) {
    try {
        check(argc == 2, "expected the physics handler schema path");
        std::ifstream schema_file(argv[1], std::ios::binary);
        check(schema_file.is_open(), "physics handler schema unavailable");
        const std::string bytes{std::istreambuf_iterator<char>(schema_file), {}};
        const auto schema = gg::parse(bytes);
        thresholds();
        std::cout << "PASS collision and sensor thresholds, hysteresis, T+1\n";
        normalize_and_filter(schema);
        std::cout << "PASS piece minimum, golden SHA-256, sorting, filtered exits, schema\n";
        budgets();
        std::cout << "PASS 8192 active, 16384 transitions, 200000 visits, both overflows\n";
        failures();
        std::cout << "PASS invalid samples, unbilled samples and tick failures preserve the previous frame\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
