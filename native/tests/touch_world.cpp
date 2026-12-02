#include "engine/catalog.hpp"
#include "engine/runner.hpp"
#include <cmath>
#include <stdexcept>

namespace {
using namespace gg;
using namespace gg::runtime;
using engine::Vec2;

constexpr auto world_id = "00000000-0000-4000-8000-000000000013";
constexpr auto profile = "gg-wasm32-scalar-js-eh-2a";
constexpr auto compiler = "native-touch-graph1-fixture";
constexpr auto scene_id = "00000000-0000-4000-8000-000000000001";
constexpr auto graph_id = "00000000-0000-4000-8000-000000000002";
constexpr auto source_version = "00000000-0000-4000-8000-000000000003";
constexpr auto entity_id = "00000000-0000-4000-8000-000000000004";
constexpr auto plane_id = "00000000-0000-4000-8000-000000000005";
constexpr auto controller_id = "00000000-0000-4000-8000-000000000006";
constexpr auto behavior_id = "00000000-0000-4000-8000-000000000007";
constexpr auto camera_id = "00000000-0000-4000-8000-000000000008";
constexpr auto map_id = "00000000-0000-4000-8000-000000000009";
constexpr auto point_action = "00000000-0000-4000-8000-000000000010";
constexpr auto stick_action = "00000000-0000-4000-8000-000000000011";
constexpr auto graph_node_id = "00000000-0000-4000-8000-000000000012";

void check(bool valid, const std::string& message) {
    if (!valid) throw std::runtime_error(message);
}

Json component(const char* id, const char* type, Json data) {
    return {{"id", id}, {"type", type}, {"schemaVersion", 1}, {"enabled", true}, {"data", std::move(data)}};
}

Json vector_action(const std::string& control) {
    return {{"name", control}, {"valueType", "vec2"}, {"bindings", Json::array({
        {{"device", "touch"}, {"control", control + "/x"}, {"scale", 1}},
        {{"device", "touch"}, {"control", control + "/y"}, {"scale", 1}},
    })}};
}

WorldRunner make_world() {
    // 用最小 Bundle 1 / Graph1 IR 1.2 复用生产验证器，摘要由固定内容生成。
    const auto catalog = contracts::graph_nodes_hash();
    const auto profile_hash = hash("native-touch-test-profile");
    Json ir = {
        {"irVersion", 1}, {"irRevision", 2}, {"documentId", graph_id},
        {"unitsVersion", "gg-plane-down-degree-authoring-1"}, {"compilerBuild", compiler},
        {"runtimeProfile", profile}, {"catalogHash", catalog},
        {"constants", Json::array()}, {"variables", Json::array()},
        {"registerTypes", {"entity", "vec2", "vec2", "vec2"}},
        {"entries", Json::array({{{"event", "onTick"}, {"pc", 0},
                                  {"action", nullptr}, {"intervalTicks", nullptr}, {"signal", nullptr}}})},
        {"code", Json::array({
            {{"op", "SELF"}, {"dst", 0}},
            {{"op", "INPUT_VEC2"}, {"dst", 1}, {"action", point_action}},
            {{"op", "INPUT_VEC2"}, {"dst", 2}, {"action", stick_action}},
            {{"op", "ADD"}, {"dst", 3}, {"a", 1}, {"b", 2}},
            {{"op", "TRANSLATE"}, {"entity", 0}, {"delta", 3}},
            {{"op", "RETURN"}},
        })},
    };
    const auto execution_hash = hash(ir.dump());
    ir["sourceVersion"] = source_version;
    auto& source_map = ir["sourceMap"] = Json::array();
    for (std::size_t pc = 0; pc < ir.at("code").size(); ++pc) {
        source_map.push_back({{"pc", pc}, {"documentId", graph_id}, {"nodeId", graph_node_id},
                              {"sourcePath", std::string("/nodes/") + graph_node_id}});
    }
    const auto ir_bytes = ir.dump();
    const auto ir_hash = hash(ir_bytes);
    const Json target_map = {{"kind", "document"}, {"type", "input.map"},
                             {"id", map_id}, {"scopeDocumentId", nullptr}};
    const Json entity = {
        {"parentId", nullptr}, {"scheduleOrdinal", 0},
        {"transform", {{"x", 0}, {"y", 0}, {"rotationRadians", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"heightOffset", 0}, {"planeId", plane_id}, {"vertical", {{"min", 0}, {"max", 0}}},
                     {"visualOffset", {{"x", 0}, {"y", 0}}}}},
        {"components", {
            {camera_id, component(camera_id, "camera2d", {{"main", true}, {"projection", "orthographic"},
                {"zoom", 1}, {"viewport", {{"width", 200}, {"height", 200}}}, {"followEntity", nullptr}})},
            {controller_id, component(controller_id, "input.controller", {{"player", 0}, {"map", target_map},
                {"enabledWhenPaused", false}})},
            {behavior_id, component(behavior_id, "graph.behavior", {{"graphId", graph_id}, {"graphIRHash", ir_hash},
                {"defaultEntry", "onTick"}, {"initialVariables", Json::object()}, {"inputControllerId", controller_id}})},
        }},
    };
    const Json bundle = {
        {"bundleFormat", "gg-runtime-bundle-1"}, {"capabilitySet", "scene2-graph1-first-path-1"},
        {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", compiler},
        {"catalogHash", catalog}, {"schemaCatalogHash", hash("native-touch-test-schema")},
        {"runtimeProfileId", profile}, {"runtimeProfileHash", profile_hash},
        {"fixedStepHz", 60}, {"entrySceneId", scene_id}, {"assets", Json::array()},
        {"blocks", Json::array({{{"bytes", std::to_string(ir_bytes.size())}, {"hash", ir_hash},
                                 {"purpose", "graph_ir"}, {"mediaType", "application/vnd.gamegen.ir+json"}}})},
        {"graphs", Json::array({{{"documentId", graph_id}, {"graphIRHash", ir_hash},
                                 {"sourceVersion", source_version}, {"irExecutionHash", execution_hash}}})},
        {"inputMaps", {{map_id, {{"actions", {{point_action, vector_action("primary/position")},
                                             {stick_action, vector_action("virtual/stick")}}}}}}},
        {"scene", {{"documentId", scene_id}, {"planes", {{plane_id, {{"baseHeight", 0}, {"name", "Test"}}}}},
                   {"activeCamera", {{"entityId", entity_id}, {"componentId", camera_id}}},
                   {"entities", {{entity_id, entity}}}}},
    };
    return WorldRunner(world_id, bundle, {{ir_hash, ir_bytes}}, profile, profile_hash);
}

void expect_position(const WorldRunner& world, Vec2 expected, const char* phase) {
    const auto& actual = world.published_scene().entity(entity_id).transform.position;
    check(std::abs(actual.x - expected.x) <= engine::geometry_epsilon &&
          std::abs(actual.y - expected.y) <= engine::geometry_epsilon,
          std::string(phase) + ": published position (" + std::to_string(actual.x) + ", " +
              std::to_string(actual.y) + ")");
}
}

void world_touch_test() {
    using namespace gg::runtime;
    auto world = make_world();
    world.start();
    const TouchSpace screen{{{0, 0}, {200, 200}}, gg::engine::Affine2D{}};
    const TouchSpace joystick{{{0, 0}, {100, 100}}, gg::engine::Affine2D{}};
    const TouchFrame frame{
        .world = world_id, .surface_generation = 1, .frame_id = 1,
        .viewports = {{.player = 0, .geometry = screen, .camera = {.viewport = {200, 200}}}},
        .items = {{.root = "root", .node = "stick", .control = "stick", .generation = 1,
                   .paint_ordinal = 1, .kind = TouchKind::stick, .player = 0, .action = stick_action,
                   .geometry = joystick, .radius = 50, .deadzone = 0.2}},
    };
    world.present_touch_frame(frame);

    auto wrong_frame = frame;
    wrong_frame.world = "00000000-0000-4000-8000-000000000014";
    wrong_frame.frame_id = 2;
    wrong_frame.viewports.clear();
    bool rejected = false;
    try {
        world.present_touch_frame(wrong_frame);
    } catch (const gg::Error& error) {
        rejected = error.code == "TOUCH_WORLD_MISMATCH";
    }
    check(rejected, "wrong world frame must be rejected");

    auto pointer = [&](TouchPhase phase, std::uint64_t serial, std::uint64_t sequence, Vec2 point = {}) {
        world.touch_pointer({1, 7, serial, sequence, phase, point});
    };
    auto step = [&](Vec2 expected, const char* phase) {
        const auto receipt = world.fixed_step();
        check(receipt.completed && receipt.diagnostics.empty(),
              std::string(phase) + ": fixed-step diagnostics " + receipt.diagnostics.dump());
        expect_position(world, expected, phase);
    };

    step({}, "no pointer");
    pointer(TouchPhase::down, 1, 1, {103, 104});
    step({3, 4}, "unprojected viewport contact translates the Graph1 entity");
    pointer(TouchPhase::up, 1, 2);
    pointer(TouchPhase::move, 1, 3, {190, 190});
    step({6, 8}, "viewport up retains the last position and ignores late motion");
    world.cancel_touch(1);
    step({6, 8}, "surface cancel resets the retained viewport position");

    pointer(TouchPhase::down, 2, 1, {50, 50});
    pointer(TouchPhase::move, 2, 2, {130, 50});
    step({7, 8}, "viewport stick remains captured outside its bounds");
    const auto paused = world.fixed_step({.single_instruction = true});
    check(!paused.completed && paused.paused.has_value(), "single instruction pauses a real Graph1 tick");
    expect_position(world, {7, 8}, "paused tick leaves published scene unchanged");
    pointer(TouchPhase::up, 2, 3);
    world.resume();
    step({8, 8}, "resumed tick uses the input frozen before release");
    step({8, 8}, "next fixed tick sees released stick and does not translate");
}
