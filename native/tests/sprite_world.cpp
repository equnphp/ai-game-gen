// 通过正常资源请求和 Graph1 行为验证公开 E 的整图 PNG 精灵路线。
#include "sprite_world_fixture.hpp"

#include <array>
#include <bit>
#include <cmath>
#include <cstdio>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <utility>

using namespace sprite_world_test;
namespace {
void quad(const SpriteFrame& frame, float left, const char* tick) {
    const auto& g = frame.payload.at("geometry");
    check(g.at("quadCount") == 1 && g.at("decodedBytes") == 80 && frame.payload.at("tick") == tick, "frame count or tick");
    const auto bytes = decode_base64(text(g.at("base64")), 80);
    check(g.at("sha256") == hash(bytes) && frame.sources == std::vector{std::pair{id(4), id(5)}}, "frame/source proof");
    auto fp = [&](std::size_t offset) {
        std::uint32_t data = 0;
        for (unsigned i = 0; i < 4; ++i)
            data |= static_cast<std::uint32_t>(static_cast<unsigned char>(bytes.at(offset+i))) << (8*i);
        return std::bit_cast<float>(data);
    };
    for (unsigned i = 0; i < 4; ++i) {
        check(std::abs(fp(8 + 16*i) - (i == 1 || i == 2 ? left + 8 : left)) < 1e-6 &&
              std::abs(fp(12 + 16*i) - (i >= 2 ? 94 : 86)) < 1e-6, "render position from committed Graph1 state");
    }
}

void write_capture(const std::filesystem::path& directory, const Json& texture, std::string_view rgba,
                   const SpriteFrame& initial, const SpriteFrame& keydown, const SpriteFrame& keyup) {
    // 仅在三个实际帧和资源均已校验后新建输出，禁止覆盖已有测试证据。
    check(std::filesystem::create_directory(directory), "capture target must be new");
    auto write = [&](const char* leaf, std::string_view bytes) {
        std::ofstream file(directory / leaf, std::ios::binary | std::ios::out);
        file.exceptions(std::ios::badbit | std::ios::failbit);
        file.write(bytes.data(), static_cast<std::streamsize>(bytes.size()));
        file.close();
    };
    write("texture.json", texture.dump());
    write("rgba.bin", rgba);
    write("frame-initial.json", initial.payload.dump());
    write("frame-keydown.json", keydown.payload.dump());
    write("frame-keyup.json", keyup.payload.dump());
}

void normal(const std::filesystem::path& capture = {}) {
    const Fixture fixture;
    const auto loaded = load(fixture);
    WorldRunner world(id(1), loaded.bundle, loaded.graphs, profile, fixture.profile_hash);
    const auto initial = world.sprite_frame(1, 1, 7);
    quad(initial, 156, "0");
    world.start();
    world.physical_input({.player = 0, .device = "keyboard", .source_id = "keyboard-1",
                          .control = "key/KeyD", .value = 1, .sequence = 1});
    quad(world.sprite_frame(1, 2, 7), 156, "0");
    const auto step = world.fixed_step();
    if (!step.completed || !step.diagnostics.empty())
        throw std::runtime_error("Graph1 keyboard movement tick: " + step.diagnostics.dump());
    check(world.published_scene().entity(id(4)).world.tx == 1, "committed movement came from VM");
    quad(world.sprite_frame(0, 3, 7), 156, "1");
    quad(world.sprite_frame(0.5, 4, 7), 157, "1");
    const auto keydown = world.sprite_frame(1, 5, 7);
    quad(keydown, 158, "1");
    world.physical_input({.player = 0, .device = "keyboard", .source_id = "keyboard-1",
                          .control = "key/KeyD", .value = 0, .sequence = 2});
    check(world.fixed_step().completed, "keyboard release tick");
    const auto keyup = world.sprite_frame(1, 6, 7);
    quad(keyup, 158, "2");
    if (!capture.empty())
        write_capture(capture, loaded.bundle.at("render").at("textures").at(0), fixture.blocks.at(fixture.pixels),
                      initial, keydown, keyup);
}

void failure() {
    const Fixture fixture;
    reject([&] { (void)load(fixture, profile, fixture.pixels); }, "HASH_MISMATCH");
    reject([&] { (void)load(fixture, profile, fixture.png); }, "HASH_MISMATCH");
    reject([&] { (void)load(fixture, profile, fixture.ir); }, "HASH_MISMATCH");
    constexpr auto old = "gg-wasm32-scalar-js-eh-2a";
    reject([&] { (void)load(fixture, old); }, "BUNDLE_PROFILE_MISMATCH");
    auto wrong_profile_hash = fixture;
    wrong_profile_hash.manifest["runtimeProfileHash"] = hash("unexpected profile identity");
    reject([&] { (void)load(wrong_profile_hash); }, "BUNDLE_PROFILE_MISMATCH");
    const auto loaded = load(fixture);
    reject([&] { WorldRunner world(id(1), loaded.bundle, loaded.graphs, old, fixture.profile_hash); }, "BUNDLE_PROFILE_MISMATCH");
    auto tampered = loaded.bundle;
    tampered["render"]["bindings"][0]["naturalSizeUnits"]["x"] = 5;
    reject([&] { WorldRunner world(id(1), tampered, loaded.graphs, profile, fixture.profile_hash); },
           "RENDER_SPRITE_GEOMETRY_MISMATCH");
}
}

int main(int argc, char** argv) {
    try {
        check(argc >= 2, "choose a named fixture");
        const std::string test = argv[1];
        if (test == "world" && argc == 2) normal();
        else if (test == "reject" && argc == 2) failure();
        else if (test == "capture" && argc == 3) normal(std::filesystem::path(argv[2]));
        else throw std::runtime_error("unknown test");
        std::cout << test << " PASS" << std::endl;
        return 0;
    } catch (const std::exception& e) {
        std::cerr << e.what() << std::endl;
        return 1;
    }
}
