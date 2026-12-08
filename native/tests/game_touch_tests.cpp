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

void bridge() {
    sprite_world_test::Fixture fixture;
    // 行为图的 move 动作改由主触点的玩法平面坐标驱动；键盘绑定不参与本向量。
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["bindings"] = Json::array({
        {{"device", "touch"}, {"control", "primary/position/x"}, {"scale", 1}},
        {{"device", "touch"}, {"control", "primary/position/y"}, {"scale", 1}}});
    fixture.manifest["inputMaps"][id(12)]["actions"][id(13)]["family"] = "position";
    const auto runtime = load_runtime(fixture);
    check(answer(host().requests.size() - 1, describe_data()) == 0, "describe reply queued");
    reply();         // configure
    reply();         // texture.load
    reply(false);    // 首帧请求在途，宿主尚未绘制
    const auto pending_frame = text(host().requests.back().at("params").at("frameId"));
    check(host().requests.back().at("method") == "render.frame.submit", "first frame request in flight");
    check(gg_game_touch_bridge() == 1, "touch bridge capability");
    check(touch(gg_game_touch_frame, frame_packet(runtime, pending_frame)) == -5, "undrawn frame rejected");
    check(touch(gg_game_touch_frame, frame_packet(id(7777), pending_frame)) == -2, "unknown runtime rejected");
    // 首帧呈现前实例仍在 LOADING：帧入口报“未绘制”，触点入口报“实例不可用”，都不产生世界输入。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 5, 1, 1, 60, 70)})) == -2,
          "pointer before the first frame does not reach a world input");
    reply();         // 首帧回执 submitted 入队
    reply();         // 下一次 pump 消费该回执，实例进入 READY
    check(submit(read_request(runtime)).at("data").at("state") == "READY", "ready after first frame");
    check(submit(request("runtime.start", {{"runtimeId", runtime}})).at("ok") == true, "start");

    auto invalid = frame_packet(runtime);
    invalid["schema"] = "gg-game-touch-frame/2";
    check(touch(gg_game_touch_frame, invalid) == -1, "unknown schema rejected");
    invalid = frame_packet(runtime); invalid["extra"] = 1;
    check(touch(gg_game_touch_frame, invalid) == -1, "unknown key rejected");
    invalid = frame_packet(runtime); invalid["surfaceGeneration"] = "0";
    check(touch(gg_game_touch_frame, invalid) == -1, "zero surface rejected");
    invalid = frame_packet(runtime); invalid["surfaceToLocal"] = {{"a", 0}, {"b", 0}, {"c", 0}, {"d", 0}, {"tx", 0}, {"ty", 0}};
    check(touch(gg_game_touch_frame, invalid) == -1, "singular surface transform rejected");
    check(touch(gg_game_touch_frame, frame_packet(runtime, "18446744073709551616")) == -1, "u64 overflow rejected");
    check(touch(gg_game_touch_pointers, batch(runtime, {})) == -1, "empty batch rejected");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "0")) == -1, "zero surface cancel rejected");

    check(touch(gg_game_touch_frame, frame_packet(runtime)) == 0, "drawn frame presented");
    step(runtime);
    expect(runtime, {0, 0}, "no contact does not translate");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 5, 1, 1, 60, 70)})) == 0, "pointer down");
    expect(runtime, {0, 0}, "input applies on the next fixed step only");
    step(runtime);
    expect(runtime, world(60, 70), "viewport contact reaches the game plane");
    check(near(world(60, 70), {-25, 15}), "plane is the fixture camera inverse projection");
    step(runtime);
    expect(runtime, world(60, 70) + world(60, 70), "held contact keeps translating");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("move", 5, 1, 2, 160, 170)})) == 0, "pointer move");
    step(runtime);
    expect(runtime, world(60, 70) + world(60, 70) + world(160, 170), "moved contact uses its latest point");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("up", 5, 1, 3, 300, 300)})) == 0, "pointer up");
    step(runtime);
    const auto held = world(60, 70) + world(60, 70) + world(160, 170) + world(160, 170);
    expect(runtime, held, "released contact keeps the last plane position");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "2")) == 0, "stale surface cancel is a no-op");
    step(runtime);
    expect(runtime, held + world(160, 170), "stale cancel does not reset the contact");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "surface cancel");
    step(runtime);
    const auto reset = held + world(160, 170);
    expect(runtime, reset, "surface cancel resets the retained position");

    // 一个接触批整批校验：任一行无效则整批不应用，前面的有效行也不生效。
    const Json bad = {{"surfaceGeneration", "1"}, {"pointerId", "6"}, {"downSerial", "2"}, {"sequence", "2"},
                      {"phase", "move"}, {"x", nullptr}, {"y", 70}};
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 6, 2, 1, 60, 70), bad})) == -1,
          "batch with an invalid row rejected");
    step(runtime);
    expect(runtime, reset, "rejected batch leaves input untouched");
    // down 与 move 同批提交，固定步只取样批处理后的最终状态。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 6, 2, 1, 60, 70), event("move", 6, 2, 2, 110, 120)})) == 0,
          "down and move in one batch");
    step(runtime);
    expect(runtime, reset + world(110, 120), "batch applies its final contact state once");
    // 过期表面的事件按合同丢弃，同批里的当前表面事件照常生效。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("move", 6, 2, 3, 300, 300, "9"), event("move", 6, 2, 4, 160, 170)})) == 0,
          "stale surface event dropped with its batch accepted");
    step(runtime);
    expect(runtime, reset + world(110, 120) + world(160, 170), "current surface event in the same batch applies");
    // 第二根手指落在主视口不抢占主触点；主触点离开后由它接替。
    check(touch(gg_game_touch_pointers, batch(runtime, {event("down", 7, 3, 1, 20, 20)})) == 0, "second pointer down");
    step(runtime);
    const auto before_takeover = reset + world(110, 120) + world(160, 170) + world(160, 170);
    expect(runtime, before_takeover, "second pointer does not take over the primary contact");
    check(touch(gg_game_touch_pointers, batch(runtime, {event("up", 6, 2, 5, 160, 170)})) == 0, "primary pointer up");
    step(runtime);
    expect(runtime, before_takeover + world(20, 20), "remaining pointer takes over the primary contact");
    check(touch(gg_game_touch_cancel, cancel_packet(runtime, "1")) == 0, "final cancel");
    const auto final = before_takeover + world(20, 20);
    step(runtime);
    expect(runtime, final, "cancel releases every contact");
    check(!(gg_game_pump_flags() & 4), "module stays healthy after rejected touch packets");
}
} // namespace touch_test

extern "C" void gg_host_bridge(const void* utf8, std::uint32_t bytes) {
    touch_test::host().requests.push_back(gg::parse(std::string(static_cast<const char*>(utf8), bytes)));
    touch_test::host().answered.push_back(0);
}

int main() {
    try {
        touch_test::bridge();
        std::cout << "game.touch.bridge passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
