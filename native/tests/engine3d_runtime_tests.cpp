#include "engine3d_fixture.hpp"
#include <iostream>
using gg::Json;
using namespace gg::engine3d;
using namespace engine3d_test;

namespace {
std::vector<DomainEvent> advance(Runtime& runtime, std::uint64_t& tick, std::uint64_t count, double x, double z) {
    std::vector<DomainEvent> events;
    for (std::uint64_t i = 0; i < count && !runtime.completed(); ++i) {
        InputFrame input;
        input.tick = ++tick;
        input.sequence = tick;
        input.move_x = x;
        input.move_z = z;
        const auto& emitted = runtime.step(input);
        events.insert(events.end(), emitted.begin(), emitted.end());
    }
    return events;
}
std::vector<DomainEvent> route(Runtime& runtime, std::uint64_t stop_after = 7) {
    std::uint64_t tick = 0;
    std::vector<DomainEvent> events;
    const std::vector<std::pair<std::uint64_t, std::pair<double, double>>> moves = {
        {1, {0, 0}}, {180, {0, 1}}, {60, {0, 1}}, {60, {1, 0}},
        {60, {-1, 0}}, {45, {0, 1}}, {60, {0, 1}}};
    for (std::uint64_t stage = 0; stage < stop_after; ++stage) {
        auto part = advance(runtime, tick, moves[stage].first, moves[stage].second.first, moves[stage].second.second);
        events.insert(events.end(), part.begin(), part.end());
    }
    return events;
}
CompiledScene compiled() {
    MemoryResources resources;
    auto result = compile_scene(author_scene(false), resources);
    return result;
}
void expect_error(const char* code, const std::function<void()>& work) {
    try { work(); }
    catch (const SceneError& error) {
        check(error.code == code, "expected " + std::string(code) + " actual " + error.code + " at " + error.path);
        return;
    }
    throw std::runtime_error("expected SceneError " + std::string(code));
}
}

int run_runtime_tests() {
    const CompiledScene snapshot = compiled();
    Runtime reference(snapshot);
    const auto reference_events = route(reference);
    check(reference.completed(), "reference route completes");
    check(reference_events.size() == 4, "exact event count actual " + std::to_string(reference_events.size()));
    check(reference_events[0].type == "key.collected" && reference_events[1].type == "door.unlocked" &&
          reference_events[2].type == "checkpoint.entered" && reference_events[3].type == "run.completed", "event order");
    check(reference_events[0].key_id == key_id && reference_events[1].key_id == key_id, "key identity");
    check(reference_events[2].order == 1, "checkpoint order");
    const RenderFrame final = reference.current_frame();
    check(final.character_position[1] > 1.1 && final.character_position[2] > 7, "ramp platform and checkpoint reached");
    std::cout << "final position " << final.character_position[0] << "," << final.character_position[1] << ","
              << final.character_position[2] << '\n';

    Runtime replay(snapshot);
    const auto replay_events = route(replay);
    check(reference_events.size() == replay_events.size(), "replay event count");
    for (std::size_t i = 0; i < reference_events.size(); ++i) {
        check(reference_events[i].tick == replay_events[i].tick && reference_events[i].type == replay_events[i].type &&
              reference_events[i].object_id == replay_events[i].object_id, "replay event order");
    }
    check(reference.save_state().dump() == replay.save_state().dump(), "replay exact save");

    Runtime interrupted(snapshot);
    const auto before = route(interrupted, 5);
    check(before.size() == 2 && before[0].type == "key.collected" && before[1].type == "door.unlocked", "interrupted after door");
    const Json saved = interrupted.save_state();
    Runtime resumed(snapshot, saved);
    check(resumed.tick() == interrupted.tick() && resumed.snapshot_hash() == snapshot.snapshot_hash, "restore identity");
    std::uint64_t tick = resumed.tick();
    auto remaining = advance(resumed, tick, 120, 0, 1);
    check(resumed.completed(), "resumed route completes");
    check(resumed.save_state().dump() == reference.save_state().dump(), "restore exact final state");
    check(remaining.size() == 2 && remaining[0].type == "checkpoint.entered" && remaining[1].type == "run.completed", "restore remaining events");

    Runtime interpolation(snapshot);
    std::uint64_t tick2 = 0;
    advance(interpolation, tick2, 2, 0, 0);
    check(interpolation.interpolated_frame(0).tick == 1, "interpolation previous tick");
    check(interpolation.interpolated_frame(1).tick == 2, "interpolation current tick");
    check(interpolation.interpolated_frame(0.5).tick == 2, "interpolation committed target tick");
    expect_error("SCENE3D_INTERPOLATION_ALPHA", [&] { interpolation.interpolated_frame(1.5); });

    Runtime invalid_tick(snapshot);
    std::uint64_t invalid_tick_value = 0;
    advance(invalid_tick, invalid_tick_value, 1, 0, 0);
    expect_error("SCENE3D_TICK_SEQUENCE", [&] {
        InputFrame input;
        input.tick = 3;
        input.sequence = 3;
        invalid_tick.step(input);
    });
    check(invalid_tick.failed() && invalid_tick.current_frame().tick == 1, "failed runtime keeps last committed frame");
    expect_error("SCENE3D_RUNTIME_FAILED", [&] { invalid_tick.save_state(); });

    Runtime bad_save(snapshot);
    expect_error("SCENE3D_SAVE_VECTOR", [&] {
        Json state = reference.save_state();
        state["characterPosition"] = Json::array({1, 2});
        Runtime invalid(snapshot, state);
    });

    Runtime bad_snapshot(snapshot);
    expect_error("SCENE3D_SNAPSHOT_HASH", [&] {
        CompiledScene changed = snapshot;
        changed.preimage["author"]["name"] = "changed";
        Runtime invalid(changed);
    });
    std::cout << "runtime tests passed\n";
    return 0;
}






