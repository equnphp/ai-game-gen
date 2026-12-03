// 通过正常资源请求和 Graph1 行为验证公开 E 的整图 PNG 精灵路线。
#include "engine/catalog.hpp"
#include "engine/resource.hpp"
#include "engine/sprite_frame.hpp"

#include <array>
#include <bit>
#include <cmath>
#include <cstdio>
#include <iostream>
#include <filesystem>
#include <fstream>
#include <utility>

namespace {
using namespace gg;
using namespace gg::runtime;
constexpr auto profile = "gg-wasm32-graph1-sprite-png-dev-1";
constexpr auto registry = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
constexpr auto compiler = "sprite-world-graph1-test-fixture";

void check(bool ok, const char* reason) {
    if (!ok) throw std::runtime_error(reason);
}

std::string id(unsigned n) {
    std::array<char, 37> out{};
    std::snprintf(out.data(), out.size(), "00000000-0000-4000-8000-%012x", n);
    return out.data();
}

std::string from_hex(std::string_view hex) {
    std::string bytes;
    for (std::size_t at = 0; at < hex.size(); at += 2)
        bytes.push_back(static_cast<char>(std::stoi(std::string(hex.substr(at, 2)), nullptr, 16)));
    return bytes;
}

Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

Json component(unsigned n, const char* type, int schema, Json body) {
    return {{"id", id(n)}, {"type", type}, {"schemaVersion", schema}, {"enabled", true}, {"data", std::move(body)}};
}

Json entity(int ordinal, Json components) {
    return {{"parentId", nullptr}, {"scheduleOrdinal", ordinal},
        {"transform", {{"x", 0}, {"y", 0}, {"rotationRadians", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"planeId", id(7)}, {"heightOffset", 0}, {"vertical", {{"min", 0}, {"max", 0}}},
                     {"visualOffset", xy(0, 0)}}}, {"components", std::move(components)}};
}

struct Fixture {
    Json manifest;
    std::map<std::string, std::string> blocks;
    std::string profile_hash = hash("sprite-world-test-profile-identity");
    std::string png, pixels, ir;

    std::string add(std::string bytes, const char* purpose, const char* media) {
        const auto key = hash(bytes);
        manifest["blocks"].push_back({{"hash", key}, {"bytes", std::to_string(bytes.size())},
                                      {"mediaType", media}, {"purpose", purpose}});
        check(blocks.emplace(key, std::move(bytes)).second, "duplicate fixture block");
        return key;
    }

    void graph();
    void render();
    Fixture();
};

void Fixture::graph() {
    Json body = {{"irVersion", 1}, {"irRevision", 2}, {"documentId", id(8)},
        {"unitsVersion", "gg-plane-down-degree-authoring-1"}, {"compilerBuild", compiler},
        {"runtimeProfile", profile}, {"catalogHash", contracts::graph_nodes_hash()},
        {"constants", Json::array()}, {"variables", Json::array()}, {"registerTypes", {"entity", "vec2"}},
        {"entries", Json::array({{{"event", "onTick"}, {"pc", 0}, {"action", nullptr},
                                 {"intervalTicks", nullptr}, {"signal", nullptr}}})},
        {"code", Json::array({{{"op", "SELF"}, {"dst", 0}},
                             {{"op", "INPUT_VEC2"}, {"dst", 1}, {"action", id(13)}},
                             {{"op", "TRANSLATE"}, {"entity", 0}, {"delta", 1}}, {{"op", "RETURN"}}})}};
    const auto execution_hash = hash(body.dump());
    body["sourceVersion"] = id(9);
    auto& source = body["sourceMap"] = Json::array();
    for (std::size_t pc = 0; pc < body.at("code").size(); ++pc)
        source.push_back({{"pc", pc}, {"documentId", id(8)}, {"nodeId", id(20)},
                          {"sourcePath", "/nodes/" + id(20)}});
    ir = add(body.dump(), "graph_ir", "application/vnd.gamegen.ir+json");
    manifest["graphs"] = Json::array({{{"documentId", id(8)}, {"sourceVersion", id(9)}, {"graphIRHash", ir},
        {"irExecutionHash", execution_hash}, {"irVersion", 1}, {"irRevision", 2}, {"sourceSchemaVersion", 1}}});
    manifest["inputMaps"] = {{id(12), {{"actions", {{id(13), {{"name", "move"}, {"valueType", "vec2"}, {"family", "axis"},
        {"bindings", Json::array({{{"device", "keyboard"}, {"control", "key/KeyD/x"}, {"scale", 1}}})}}}}}}}};
}

void Fixture::render() {
    // 冻结 2x2 PNG 向量含透明红、半透明绿和不透明像素。
    png = add(from_hex("89504e470d0a1a0a0000000d494844520000000200000002080600000072b60d240000001449444154789c63f8cfc0c0c0f09fa1014482010036e00879b1c4f9dd0000000049454e44ae426082"),
              "asset", "image/png");
    pixels = add(from_hex("ff00000000ff00800000ffffffffffff"), "texture_pixels", "application/octet-stream");
    const std::string metadata = "sha256:d19bcd5edc490a247caf31fab0584f022377041664b373b131969b72e20fd35e";
    manifest["assets"] = Json::array({{{"assetId", id(14)}, {"assetVersionId", id(15)},
        {"sourceBlobHash", png}, {"sourceMetadataHash", metadata}, {"cookProfileId", "gg-image-rgba8-1"},
        {"blockHash", png}, {"mediaType", "image/png"}, {"bytes", std::to_string(blocks.at(png).size())}}});
    const Json descriptor = {{"descriptorVersion", "gg-texture-rgba8-1"}, {"cookKey", "sha256:5967bda9abfb90345b2fcf01c8f3bf7b801a75c78a4cdf6c41a01808f6d1c475"},
        {"sourceAssetId", id(14)}, {"sourceAssetVersionId", id(15)}, {"sourceBlobHash", png},
        {"sourceMetadataHash", metadata}, {"sourceSize", {{"width", 2}, {"height", 2}}},
        {"pixelsPerMeter", 12.5}, {"colorSpace", "srgb"}, {"alphaMode", "straight"}, {"filter", "nearest"},
        {"wrap", "clamp"}, {"mipmaps", false}, {"levels", Json::array({{{"level", 0},
            {"size", {{"width", 2}, {"height", 2}}}, {"block", {{"hash", pixels}, {"bytes", "16"}}}}})}};
    const auto key = hash(descriptor.dump());
    const Json sprite = {{"asset", {{"kind", "asset"}, {"type", "image"}, {"id", id(14)}, {"scopeDocumentId", nullptr}}},
        {"frame", nullptr}, {"anchor", xy(0.5, 0.5)}, {"anchorMode", "component"}, {"renderMode", "simple"},
        {"size", nullptr}, {"tint", "#ffffffff"}, {"layer", 0}, {"order", 0}, {"flipX", false}, {"flipY", false}};
    manifest["render"] = {{"profileId", "gg-webgl1-quad80-1"}, {"clearColor", "#000000ff"},
        {"textures", Json::array({{{"textureKey", key}, {"descriptor", descriptor}}})},
        {"bindings", Json::array({{{"entityId", id(4)}, {"componentId", id(5)}, {"textureKey", key},
            {"naturalSizeUnits", xy(4, 4)}, {"sizeUnits", nullptr}, {"anchor", xy(0.5, 0.5)},
            {"footpoint", xy(0.5, 1)}, {"uvCorners", Json::array({xy(0,0), xy(1,0), xy(1,1), xy(0,1)})},
            {"borderUnits", {{"left", 0}, {"top", 0}, {"right", 0}, {"bottom", 0}}},
            {"renderMode", "simple"}, {"tint", "#ffffffff"}, {"layer", 0}, {"order", 0},
            {"flipX", false}, {"flipY", false}}})}};
    const auto camera = component(6, "camera2d", 1, {{"main", true}, {"projection", "orthographic"},
        {"zoom", 2}, {"viewport", {{"width", 320}, {"height", 180}}}, {"followEntity", nullptr}});
    const auto controller = component(10, "input.controller", 1, {{"player", 0}, {"enabledWhenPaused", false},
        {"map", {{"kind", "document"}, {"type", "input.map"}, {"id", id(12)}, {"scopeDocumentId", nullptr}}}});
    const auto behavior = component(11, "graph.behavior", 1, {{"graphId", id(8)}, {"graphIRHash", ir},
        {"defaultEntry", "onTick"}, {"initialVariables", Json::object()}, {"inputControllerId", id(10)}});
    manifest["scene"] = {{"documentId", id(2)}, {"planes", {{id(7), {{"name", "Ground"}, {"baseHeight", 0}}}}},
        {"activeCamera", {{"entityId", id(3)}, {"componentId", id(6)}}},
        {"entities", {{id(3), entity(0, {{id(6), camera}})},
            {id(4), entity(1, {{id(5), component(5, "sprite2d", 2, sprite)}, {id(10), controller}, {id(11), behavior}})}}}};
}

Fixture::Fixture() : manifest{{"bundleFormat", "gg-runtime-bundle-1.2"}, {"capabilitySet", "scene2-media-physics-1"},
    {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", compiler},
    {"catalogHash", contracts::graph_nodes_hash()}, {"schemaCatalogHash", registry},
    {"runtimeProfileId", profile}, {"fixedStepHz", 60}, {"entrySceneId", id(2)}, {"blocks", Json::array()},
    {"requiredCapabilities", {"graph1.base.v1", "host.io.1.1", "render.webgl1.quad80.v1"}},
    {"inputPolicy", "gg-action-state-1"}, {"unitsPerMeter", 25}} {
    manifest["runtimeProfileHash"] = profile_hash;
    manifest["audio"] = {{"profileId", "gg-audio-io-1"}, {"masterBusId", "master"}, {"listenerEntityId", nullptr},
        {"buffers", Json::array()}, {"sources", Json::array()}, {"buses", Json::array()}};
    manifest["physics"] = {{"profileId", "gg-box2d-3.1.1-scalar-1"}, {"gravityAuthorUnitsPerSecondSquared", xy(0,0)},
        {"substeps", 4}, {"maxLinearSpeedMetersPerSecond", 200}, {"heightPolicy", "interval_intersection_closed"},
        {"categoryPairs", Json::array()}, {"materials", Json::array()}, {"contactEnterDistanceMeters", 0.005},
        {"contactExitDistanceMeters", 0.01}, {"maxBodies", 10000}, {"maxShapes", 40000}, {"maxPairs", 8192}};
    graph();
    render();
}

std::string base64(std::string_view bytes) {
    constexpr std::string_view alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string result;
    for (std::size_t i = 0; i < bytes.size(); i += 3) {
        const auto a = static_cast<unsigned char>(bytes[i]);
        const auto b = i + 1 < bytes.size() ? static_cast<unsigned char>(bytes[i + 1]) : 0;
        const auto c = i + 2 < bytes.size() ? static_cast<unsigned char>(bytes[i + 2]) : 0;
        result += alphabet[a >> 2];
        result += alphabet[((a & 3) << 4) | (b >> 4)];
        result += i + 1 < bytes.size() ? alphabet[((b & 15) << 2) | (c >> 6)] : '=';
        result += i + 2 < bytes.size() ? alphabet[c & 63] : '=';
    }
    return result;
}

struct Loaded {
    Json bundle;
    std::map<std::string, std::string> graphs;
};

Loaded load(const Fixture& fixture, const char* selected = profile, std::string_view corrupt = {}) {
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    std::size_t total = raw.size();
    for (const auto& [key, bytes] : fixture.blocks) total += bytes.size();
    const Json artifact = {{"artifactId", id(300)}, {"kind", "runtime_bundle"}, {"manifestHash", manifest_key},
        {"contentHash", manifest_key}, {"bytes", std::to_string(total)}};
    std::vector<Json> pending;
    unsigned serial = 400;
    BundleLoader reader(artifact, id(301), id(302), selected, fixture.profile_hash, [&] { return id(serial++); },
                        [&](const Json& request) { pending.push_back(request); });
    std::set<std::string> fetched;
    for (unsigned pass = 0; pass < 12 && !reader.ready(); ++pass) {
        reader.pump();
        auto requests = std::exchange(pending, {});
        for (const auto& request : requests) {
            check(request.at("method") == "resource.read", "actual resource.read");
            const auto& params = request.at("params");
            const auto key = text(params.at("hash"));
            const bool is_manifest = key == manifest_key;
            check(params.at("resourceKind") == (is_manifest ? "manifest" : "block"), "resource kind");
            check(is_manifest || fetched.contains(manifest_key), "manifest before its blocks");
            check(params.at("artifactId") == id(300) && params.at("offset") == "0", "resource request identity");
            check(fetched.insert(key).second, "small fixture requested exactly once");
            auto bytes = is_manifest ? raw : fixture.blocks.at(key);
            if (key == corrupt) bytes.at(0) ^= 1;
            const Json reply = {{"protocolVersion", "1.0"}, {"epoch", request.at("epoch")},
                {"runtimeId", request.at("runtimeId")}, {"requestId", request.at("requestId")}, {"ok", true},
                {"data", {{"offset", "0"}, {"eof", true}, {"decodedBytes", bytes.size()}, {"base64", base64(bytes)}}}};
            check(reader.accepts(reply), "resource completion bound to request");
            reader.complete(reply);
        }
    }
    check(reader.ready() && !reader.failed(), "full resource closure verified");
    check(fetched == std::set{manifest_key, fixture.png, fixture.pixels, fixture.ir}, "PNG, pixels and IR actually read");
    check(reader.ir_blocks() == std::map<std::string, std::string>{{fixture.ir, fixture.blocks.at(fixture.ir)}},
          "only IR retained for VM");
    return {reader.bundle(), reader.ir_blocks()};
}

template<class Run>
void reject(Run run, const char* code) {
    try {
        run();
    } catch (const Error& e) {
        if (e.code == code) return;
        throw std::runtime_error("Expected " + std::string(code) + ", observed " + e.code);
    }
    throw std::runtime_error("invalid fixture unexpectedly accepted");
}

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
