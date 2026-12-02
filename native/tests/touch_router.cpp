#include "engine/touch.hpp"
#include <cmath>
#include <iostream>
#include <numbers>
#include <span>
#include <stdexcept>
#include <string_view>

void world_touch_test();

namespace {
using namespace gg;
using namespace gg::runtime;
using engine::Affine2D;
using engine::Vec2;

constexpr auto button = "c515409e-55c1-4308-8e05-8ae08931cd52";
constexpr auto stick = "1fb89c0c-1a05-4211-9c74-b145a0eceec5";
constexpr auto dpad = "8a4e930f-b1e6-4766-93fe-3e7da2d1c48b";
constexpr auto primary = "d19f1902-eab9-470c-a8a8-4a86b13a3380";
constexpr auto position = "89790b63-130c-4779-94c1-a8909f15b53c";
constexpr auto keyboard = "564e7308-765d-4917-bfe3-d2dd77b6b433";
constexpr auto other_touch = "b34b2411-eda3-4e3a-8cbd-8936d9af4a80";

void expect(bool condition, std::string_view detail) {
    if (!condition) throw std::runtime_error(std::string(detail));
}

Json binding(std::string device, std::string control) {
    return {{"device", device}, {"control", control}, {"scale", 1}};
}

Json action(std::string type, std::initializer_list<Json> bindings) {
    Json entries = Json::array();
    for (const auto& entry : bindings) entries.push_back(entry);
    return {{"valueType", type}, {"bindings", std::move(entries)}};
}

const Json input_map = {{"actions", {
    {button, action("bool", {binding("touch", "virtual/button/pressed")})},
    {stick, action("vec2", {binding("touch", "virtual/stick/x"), binding("touch", "virtual/stick/y")})},
    {dpad, action("vec2", {binding("touch", "virtual/dpad/x"), binding("touch", "virtual/dpad/y")})},
    {primary, action("bool", {binding("touch", "primary/pressed")})},
    {position, action("vec2", {binding("touch", "primary/position/x"), binding("touch", "primary/position/y")})},
    {keyboard, action("bool", {binding("keyboard", "key/ArrowRight")})},
    {other_touch, action("bool", {binding("touch", "virtual/button/pressed")})}
}}};

TouchSpace space(Vec2 minimum = {}, Vec2 maximum = {100, 100}, Affine2D inverse = {}) {
    return {{minimum, maximum}, inverse};
}

TouchItem control(TouchKind kind, std::string id, const char* target,
                  std::uint64_t ordinal, TouchSpace geometry = space()) {
    return {
        .root = "root", .node = id, .control = id,
        .generation = 1, .paint_ordinal = ordinal,
        .kind = kind, .action = target, .geometry = geometry, .clips = {},
        .radius = 50, .deadzone = 0.2,
    };
}

TouchViewport viewport(unsigned player = 0, Vec2 start = {}) {
    return {
        .player = player,
        .geometry = space({}, {200, 200}, {.tx = -start.x, .ty = -start.y}),
        .camera = {.position = {10, 20}, .viewport = {200, 200}},
    };
}

struct Fixture {
    TouchRouter touch;
    InputRouter input;
    std::uint64_t order = 0;

    void present(std::vector<TouchItem> items = {}, std::vector<TouchViewport> views = {},
                 std::uint64_t frame = 1, std::uint64_t surface = 1) {
        touch.present({"world", surface, frame, std::move(views), std::move(items)}, input, order);
    }

    void event(TouchPhase phase, std::uint64_t pointer, std::uint64_t down,
               std::uint64_t sequence, Vec2 point = {}, std::uint64_t surface = 1) {
        touch.pointer({surface, pointer, down, sequence, phase, point}, input, order);
    }

    void flag(const char* id, bool expected, std::string_view detail, unsigned player = 0) const {
        expect(input.sample(player, input_map).at(id) == expected, detail);
    }

    void vector(const char* id, Vec2 expected, std::string_view detail) const {
        const auto value = input.sample(0, input_map).at(id);
        expect(std::abs(value.at("x").get<double>() - expected.x) <= engine::geometry_epsilon &&
               std::abs(value.at("y").get<double>() - expected.y) <= engine::geometry_epsilon, detail);
    }
};

void hit() {
    Fixture f;
    f.present({control(TouchKind::button, "button", button, 1)});
    struct Vector { Vec2 point; bool inside; };
    const Vector points[] = {{{0, 0}, true}, {{99, 99}, true}, {{100, 50}, false}, {{50, 100}, false}};
    std::uint64_t down = 0;
    for (const auto& [point, inside] : points) {
        ++down;
        f.event(TouchPhase::down, 7, down, 1, point);
        f.flag(button, inside, "HIT-01 half-open rectangle");
        f.event(TouchPhase::up, 7, down, 2, point);
    }

    // 命中采用实际绘制顺序、局部逆变换以及裁剪链；装饰不吞掉触点。
    auto upper = control(TouchKind::button, "upper", other_touch, 2,
                         space({}, {30, 30}, {.tx = -20, .ty = -20}));
    upper.clips.push_back(space({30, 30}, {45, 45}));
    f.present({control(TouchKind::button, "lower", button, 1), upper,
               control(TouchKind::pass, "decoration", "", 3)}, {}, 2);
    f.event(TouchPhase::down, 7, ++down, 1, {40, 40});
    f.flag(other_touch, true, "topmost transformed and clipped control");
    f.flag(button, false, "upper control consumes down");
    f.event(TouchPhase::up, 7, down, 2);
    f.event(TouchPhase::down, 7, ++down, 1, {45, 40});
    f.flag(button, true, "right clip edge falls through to lower control");
    f.flag(other_touch, false, "clip excludes its rightmost edge");
}

struct AxisVector { Vec2 point, expected; };

void axis_path(TouchKind kind, const char* target, std::span<const AxisVector> points) {
    Fixture f;
    f.present({control(kind, "axis", target, 1)});
    f.event(TouchPhase::down, 8, 1, 1, {50, 50});
    std::uint64_t sequence = 1;
    for (const auto& [point, expected] : points) {
        f.event(TouchPhase::move, 8, 1, ++sequence, point);
        f.vector(target, expected, kind == TouchKind::stick ? "STICK-01 axes" : "DPAD-01 axes");
    }
    f.event(TouchPhase::up, 8, 1, ++sequence);
    f.vector(target, {}, "axis returns to neutral when captured contact ends");
}

void dpad_vectors() {
    constexpr double diagonal = 1 / std::numbers::sqrt2;
    const AxisVector points[] = {
        {{50, 50}, {}}, {{60, 50}, {}}, {{61, 50}, {1, 0}},
        {{80, 80}, {diagonal, diagonal}}, {{50, -30}, {0, -1}}
    };
    axis_path(TouchKind::dpad, dpad, points);

    // 使用原点作为中心，边界坐标不会因加减中心而漂移到不同的扇区。
    Fixture f;
    f.present({control(TouchKind::dpad, "dpad", dpad, 1, space({-50, -50}, {50, 50}))});
    f.event(TouchPhase::down, 8, 1, 1);
    constexpr double edge = 40 * (std::numbers::sqrt2 - 1);
    f.event(TouchPhase::move, 8, 1, 2, {40, edge});
    f.vector(dpad, {diagonal, diagonal}, "horizontal equality is diagonal");
    f.event(TouchPhase::move, 8, 1, 3, {edge, -40});
    f.vector(dpad, {diagonal, -diagonal}, "vertical equality is diagonal");
}

void stick_vectors() {
    const AxisVector points[] = {{{60, 50}, {}}, {{80, 50}, {0.5, 0}}, {{150, 50}, {1, 0}}};
    axis_path(TouchKind::stick, stick, points);
}

void capture() {
    Fixture f;
    f.present({control(TouchKind::button, "button", button, 1)}, {viewport()});
    f.event(TouchPhase::down, 10, 1, 1, {50, 50});
    f.flag(button, true, "CAPTURE-01 first touch owns button");
    f.event(TouchPhase::down, 20, 2, 1, {60, 60});
    f.flag(button, true, "second touch does not displace owner");
    f.flag(primary, false, "second touch is consumed");
    f.event(TouchPhase::move, 10, 1, 2, {150, 150});
    f.flag(button, true, "owner keeps button outside its geometry");
    f.event(TouchPhase::up, 10, 1, 3, {150, 150});
    f.flag(button, false, "button releases when owner lifts");
    f.event(TouchPhase::move, 20, 2, 2, {130, 130});
    f.flag(button, false, "consumed touch never takes over");
    f.flag(primary, false, "consumed touch never falls through");
    f.event(TouchPhase::up, 20, 2, 3);
    f.flag(button, false, "ending consumed touch leaves button neutral");
}

void primary_vectors() {
    Fixture f;
    f.present({}, {viewport()});
    f.event(TouchPhase::down, 10, 1, 1, {130, 70});
    f.flag(primary, true, "PRIMARY-01 first viewport touch is pressed");
    f.vector(position, {40, -10}, "first touch is unprojected through actual camera");
    f.event(TouchPhase::down, 20, 2, 1, {150, 90});
    f.event(TouchPhase::move, 20, 2, 2, {160, 100});
    f.event(TouchPhase::move, 20, 2, 2, {10, 10});
    f.flag(primary, true, "second touch leaves primary pressed");
    f.vector(position, {40, -10}, "secondary movement cannot update primary position");
    f.event(TouchPhase::up, 10, 1, 2);
    f.flag(primary, true, "handoff keeps pressed true in the same update");
    f.vector(position, {70, 20}, "handoff uses latest secondary position, ignoring duplicate event");
    f.event(TouchPhase::cancel, 20, 2, 3);
    f.flag(primary, false, "last single-touch cancel releases pressed");
    f.vector(position, {70, 20}, "last game position is retained until reset");
    f.flag(button, false, "primary transitions do not synthesize a virtual button");
}

void generation() {
    Fixture f;
    auto item = control(TouchKind::button, "reused", button, 1);
    f.present({item}, {viewport()});
    f.event(TouchPhase::down, 10, 1, 1, {50, 50});
    f.flag(button, true, "GEN-01 original generation captured");
    expect(f.input.sources().size() == 1, "generation publishes one captured source");
    f.present({}, {viewport()}, 2);
    f.flag(button, false, "destroying generation releases previous source");
    expect(f.input.sources().empty(), "generation removes the previous source");
    const auto releases = f.order;
    item.generation = 2;
    item.action = other_touch;
    f.present({item}, {viewport()}, 3);
    f.event(TouchPhase::up, 10, 1, 2, {50, 50});
    f.flag(other_touch, false, "late up cannot activate the reused control");
    expect(f.order == releases, "late up does not emit any input source");
    f.event(TouchPhase::down, 10, 2, 1, {50, 50});
    f.flag(other_touch, true, "fresh serial can capture a reused node and pointer id");
    f.event(TouchPhase::up, 10, 1, 3);
    f.flag(other_touch, true, "late old serial cannot release new owner");
    f.event(TouchPhase::up, 10, 2, 2);
    f.flag(other_touch, false, "new contact releases normally");
}

void multi() {
    Fixture f;
    f.present({control(TouchKind::stick, "stick", stick, 1),
               control(TouchKind::button, "button", button, 2, space({100, 0}, {200, 100}))});
    f.event(TouchPhase::down, 10, 1, 1, {50, 50});
    f.event(TouchPhase::move, 10, 1, 2, {100, 50});
    f.vector(stick, {1, 0}, "MULTI-01 stick reaches full right without recapture");
    f.flag(button, false, "stick crossing button does not press it");
    f.event(TouchPhase::down, 20, 2, 1, {150, 50});
    f.vector(stick, {1, 0}, "button with second finger does not change stick");
    f.flag(button, true, "second control is independently active");
    f.event(TouchPhase::up, 20, 2, 2);
    f.vector(stick, {1, 0}, "button release leaves stick held");
    f.flag(button, false, "button release clears only its own control");
    f.touch.cancel(f.input);
    f.vector(stick, {}, "surface cancel releases remaining stick");
    f.flag(button, false, "surface cancel leaves button clear");
}

void cancel_keeps_unrelated_inputs() {
    Fixture f;
    f.present({}, {viewport(0), viewport(1, {200, 0})});
    f.input.feed({.player = 1, .device = "keyboard", .source_id = "physical-keyboard",
                  .control = "key/ArrowRight", .value = 1, .sequence = 1, .action = {}});
    // 即使外部物理来源的合法名字恰好与内部一致，取消仍只释放捕获来源。
    f.input.feed({.player = 0, .device = "touch", .source_id = "gg.touch.primary.0.press",
                  .control = "virtual/button/pressed", .value = 1, .sequence = 1, .action = other_touch});
    f.event(TouchPhase::down, 10, 1, 1, {40, 40});
    f.event(TouchPhase::down, 20, 2, 1, {240, 40});
    f.flag(primary, true, "primary is active for player 0");
    f.flag(primary, true, "primary is active for player 1", 1);
    f.event(TouchPhase::cancel, 10, 1, 2);
    f.flag(primary, false, "single cancel releases only player 0");
    f.flag(primary, true, "single cancel keeps other player's contact", 1);
    f.touch.cancel(f.input);
    f.touch.cancel(f.input);
    f.flag(primary, false, "whole surface cancel releases player 1", 1);
    f.vector(position, {}, "whole surface cancel resets retained primary coordinates");
    f.flag(keyboard, true, "cancellation preserves physical keyboard input", 1);
    f.flag(other_touch, true, "cancellation preserves independently fed touch source");
    f.present({}, {viewport(0), viewport(1, {200, 0})}, 2, 2);
    f.event(TouchPhase::down, 20, 3, 1, {240, 40}, 1);
    f.flag(primary, false, "old surface cannot open a contact on the new surface", 1);
    f.event(TouchPhase::down, 20, 1, 1, {240, 40}, 2);
    f.flag(primary, true, "new surface restarts the serial space", 1);
    f.touch.cancel(1,f.input);
    f.flag(primary, true, "late surface cancel cannot clear replacement", 1);
}

struct Test { std::string_view id; void (*run)(); };
constexpr Test tests[] = {
    {"HIT-01", hit}, {"DPAD-01", dpad_vectors}, {"STICK-01", stick_vectors},
    {"CAPTURE-01", capture}, {"PRIMARY-01", primary_vectors}, {"GEN-01", generation},
    {"MULTI-01", multi}, {"CANCEL-01", cancel_keeps_unrelated_inputs},
    {"WORLD-01", world_touch_test},
};
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    for (const auto& test : tests) {
        if (test.id != argv[1]) continue;
        try {
            test.run();
            return 0;
        } catch (const std::exception& error) {
            std::cerr << test.id << ": " << error.what() << '\n';
            return 1;
        }
    }
    return 2;
}
