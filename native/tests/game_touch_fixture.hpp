#pragma once
// 私有触控桥 gg-game-touch/1 回归：abi.cpp/identity.cpp 按真实生产源码编入，PNG 档走完资源装载与
// SpriteHost 握手，再经 gg_game_touch_* 引用已回执 submitted 的渲染帧驱动主视口触控。
// 宿主替身只复制消息；回执经 gg_game_complete 排队、由 gg_game_pump 消费，不绕开 ABI 队列。
#include "sprite_world_fixture.hpp"

#include "game/game_runtime_v1_1.h"

#include <cmath>
#include <cstring>
#include <functional>
#include <iostream>
#include <set>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace touch_test {
using namespace gg;
using namespace gg::runtime;
using sprite_world_test::check;
void check(bool ok, const std::string& reason) { sprite_world_test::check(ok, reason.c_str()); }

constexpr unsigned moving_entity = 4;
std::string id(unsigned value) { return sprite_world_test::id(value); }

// 已绘制帧的表面→逻辑变换：逻辑像素 = 2×表面 CSS 像素 + (-10,-20)。
constexpr engine::Affine2D surface_to_local{2, 0, 0, 2, -10, -20};

Json describe_data() {
    return {{"renderer", {{"backend", "webgl1"}, {"fragmentHighp", true}, {"maxTextureSize", 4096},
                          {"maxBackbufferPixels", 4194304}, {"textureBudgetBytes", "134217728"},
                          {"contextGeneration", "7"}}},
        {"hostIoVersion", "1.1"}, {"hostBuild", "game-touch-test"},
        {"audio", {{"backends", Json::array()}, {"timingClass", "unavailable"}, {"unlocked", false},
                   {"supportsPan", false}, {"supportsStream", false}}},
        {"limits", {{"maxPacketBytes", 2097152}, {"maxQuads", 8192}, {"maxVoices", 64}}}};
}

Json envelope(const Json& request, Json data) {
    return {{"protocolVersion", "1.1"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"method", request.at("method")}, {"ok", true},
            {"data", std::move(data)}};
}

Json resource_reply(const Json& request, const std::string& bytes) {
    return {{"protocolVersion", "1.0"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"ok", true},
            {"data", {{"offset", "0"}, {"eof", true}, {"decodedBytes", bytes.size()},
                      {"base64", sprite_world_test::base64(bytes)}}}};
}

struct Host {
    std::vector<Json> requests;
    std::vector<char> answered;   // 每条宿主请求是否已回执；留在途的渲染帧保持未答。
    unsigned frame = 0, serial = 900;
    std::string drawn;        // 最近回执 submitted 的 frameId。
    engine::Affine2D plane;   // 该帧 payload 给出的 height0 平面逆投影。
};
Host& host() { static Host value; return value; }

int32_t abi_bytes(const std::string& wire, int32_t (*operation)(const void*, std::uint32_t)) {
    auto* pointer = gg_game_alloc(static_cast<std::uint32_t>(wire.size()));
    check(pointer != nullptr, "abi alloc");
    std::memcpy(pointer, wire.data(), wire.size());
    const auto status = operation(pointer, static_cast<std::uint32_t>(wire.size()));
    gg_game_free(pointer);
    return status;
}
int32_t complete(const Json& packet) { return abi_bytes(packet.dump(), gg_game_complete); }

Json submit(const Json& request) {
    check(abi_bytes(request.dump(), gg_game_submit) == 0, "abi submit accepted");
    const auto size = gg_game_result_size();
    check(size > 0, "abi result size");
    auto* pointer = gg_game_alloc(size);
    check(pointer != nullptr, "abi result alloc");
    const auto copied = gg_game_result_copy(pointer, size);
    Json reply;
    if (copied == static_cast<int32_t>(size)) reply = parse(std::string(static_cast<const char*>(pointer), size));
    gg_game_free(pointer);
    gg_game_result_release();
    check(copied == static_cast<int32_t>(size), "abi result copy");
    check(reply.at("requestId") == request.at("requestId"), "abi reply identity");
    return reply;
}

Json request(const char* method, Json params) {
    return {{"protocolVersion", "1.1"}, {"requestId", id(++host().serial)},
            {"method", method}, {"params", std::move(params)}};
}

Json read_request(const std::string& runtime) {
    return request("runtime.read", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
        {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}});
}

int32_t pump() { return gg_game_pump(++host().frame, 0, host().frame * 16.0, 5); }

// 回执一条宿主请求并登记，避免同一请求被答复两次。
int32_t answer(std::size_t index, Json data) {
    check(index < host().requests.size() && !host().answered.at(index), "request answered once");
    host().answered.at(index) = 1;
    return complete(envelope(host().requests.at(index), std::move(data)));
}

// 推进一次并回执尚未答复的宿主请求（含此前留在途的渲染帧）；frames=false 时渲染帧继续留在途。
void reply(bool frames = true) {
    const auto status = pump();
    check(status >= 0 && !(gg_game_pump_flags() & 4), "pump healthy");
    for (auto index = std::size_t{0}; index < host().requests.size(); ++index) {
        if (host().answered.at(index)) continue;
        const auto& incoming = host().requests.at(index);
        const auto& method = incoming.at("method");
        if (method == "render.frame.submit" && !frames) continue;
        Json data;
        if (method == "render.target.configure")
            data = {{"contextGeneration", "7"}, {"effectiveDpr", 1},
                    {"backbufferSize", {{"width", 320}, {"height", 180}}},
                    {"viewportPixels", {{"x", 0}, {"y", 0}, {"width", 320}, {"height", 180}}},
                    {"cssSize", {{"x", 320}, {"y", 180}}}};
        else if (method == "render.texture.load")
            data = {{"textureKey", incoming.at("params").at("textureKey")}, {"allocationBytes", "16"},
                    {"contextGeneration", "7"}, {"state", "ready"}};
        else if (method == "render.frame.submit") {
            const auto& frame = incoming.at("params");
            const auto& geometry = frame.at("geometry");
            const auto& plane = frame.at("inputPlaneFromViewport");
            host().drawn = text(frame.at("frameId"));
            host().plane = {plane.at("a").get<double>(), plane.at("b").get<double>(), plane.at("c").get<double>(),
                            plane.at("d").get<double>(), plane.at("tx").get<double>(), plane.at("ty").get<double>()};
            data = {{"frameId", frame.at("frameId")}, {"status", "submitted"},
                    {"contextGeneration", frame.at("contextGeneration")}, {"quadCount", geometry.at("quadCount")},
                    {"batchCount", geometry.at("quadCount")}, {"geometryHash", geometry.at("sha256")}};
        } else throw std::runtime_error("unexpected sprite request: " + text(method));
        check(answer(index, std::move(data)) == 0, "completion");
    }
}

Json artifact_for(const sprite_world_test::Fixture& fixture) {
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    std::uint64_t total = raw.size();
    for (const auto& [key, bytes] : fixture.blocks) total += bytes.size();
    return {{"artifactId", id(4300)}, {"kind", "runtime_bundle"}, {"manifestHash", manifest_key},
            {"contentHash", manifest_key}, {"bytes", std::to_string(total)}};
}

// 经 ABI 装载：资源 reply 走 1.0 原通道；装载完成后的首个会话请求留给调用方。
std::string load_runtime(const sprite_world_test::Fixture& fixture) {
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    const auto created = submit(request("runtime.create", {{"bundle", artifact_for(fixture)},
        {"seed", "1"}, {"profileId", sprite_world_test::profile}}));
    check(created.at("ok") == true, "create accepted");
    const auto runtime = text(created.at("data").at("runtimeId"));
    std::set<std::string> fetched;
    for (unsigned round = 0; round < 64; ++round) {
        const auto before = host().requests.size();
        const auto status = pump();
        check(status >= 0 && !(gg_game_pump_flags() & 4), "load pump");
        bool session = false;
        for (auto index = before; index < host().requests.size(); ++index) {
            const auto& incoming = host().requests.at(index);
            if (incoming.at("method") != "resource.read") { session = true; break; }
            const auto key = text(incoming.at("params").at("hash"));
            check(fetched.insert(key).second, "resource fetched once");
            host().answered.at(index) = 1;   // 1.0 资源回执不走会话信封，这里直接登记已答复。
            check(complete(resource_reply(incoming, key == manifest_key ? raw : fixture.blocks.at(key))) == 0,
                  "resource completion");
        }
        if (session) break;
    }
    check(!host().requests.empty() && host().requests.back().at("method") == "host.describe",
          "session opens with host.describe");
    return runtime;
}

std::uint64_t tick(const std::string& runtime) {
    const auto read = submit(read_request(runtime));
    check(read.at("ok") == true, "runtime.read ok");
    return runtime_u64(read.at("data").at("tick"));
}

// 推进到下一个已提交固定步；期间只回执宿主请求，不注入输入。
void step(const std::string& runtime) {
    const auto before = tick(runtime);
    for (unsigned round = 0; round < 16 && tick(runtime) == before; ++round) reply();
    check(tick(runtime) == before + 1, "exactly one fixed step committed");
}

engine::Vec2 position(const std::string& runtime) {
    const auto read = submit(read_request(runtime));
    check(read.at("ok") == true, "runtime.read ok");
    for (const auto& entity : read.at("data").at("entities"))
        if (text(entity.at("id")) == id(moving_entity))
            return {entity.at("worldPosition").at("x").get<double>(), entity.at("worldPosition").at("y").get<double>()};
    throw std::runtime_error("moving entity missing");
}

bool near(engine::Vec2 actual, engine::Vec2 expected) {
    return std::abs(actual.x - expected.x) <= 1e-6 && std::abs(actual.y - expected.y) <= 1e-6;
}

// 表面点经已绘制帧的平面逆投影得到的作者坐标。
engine::Vec2 world(double x, double y) { return host().plane.point(surface_to_local.point({x, y})); }

int32_t touch(int32_t (*operation)(const void*, std::uint32_t), const Json& packet) {
    return abi_bytes(packet.dump(), operation);
}

Json frame_packet(const std::string& runtime, const std::string& frame = {}) {
    return {{"schema", "gg-game-touch-frame/1"}, {"runtimeId", runtime},
            {"frameId", frame.empty() ? host().drawn : frame}, {"surfaceGeneration", "1"},
            {"surfaceToLocal", {{"a", 2}, {"b", 0}, {"c", 0}, {"d", 2}, {"tx", -10}, {"ty", -20}}}};
}

Json event(const char* phase, unsigned pointer, unsigned down, unsigned sequence, double x, double y,
           const char* surface = "1") {
    return Json{{"surfaceGeneration", surface}, {"pointerId", std::to_string(pointer)},
        {"downSerial", std::to_string(down)}, {"sequence", std::to_string(sequence)}, {"phase", phase}, {"x", x}, {"y", y}};
}

Json batch(const std::string& runtime, std::vector<Json> events) {
    return {{"schema", "gg-game-touch-pointers/1"}, {"runtimeId", runtime}, {"events", std::move(events)}};
}

Json cancel_packet(const std::string& runtime, const char* surface) {
    return {{"schema", "gg-game-touch-cancel/1"}, {"runtimeId", runtime}, {"surfaceGeneration", surface}};
}

void expect(const std::string& runtime, engine::Vec2 expected, const char* what) {
    const auto actual = position(runtime);
    check(near(actual, expected), std::string(what) + ": published (" + std::to_string(actual.x) + ", " +
        std::to_string(actual.y) + ") expected (" + std::to_string(expected.x) + ", " + std::to_string(expected.y) + ")");
}

} // namespace touch_test
