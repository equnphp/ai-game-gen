// SpriteHost 是 HostIO 1.1 的原生单写端；本文件只按公共接口（构造/pump/accepts/complete/
// ready/release）驱动，不复制生产源码。消息形状以实现与真实 JS 模板为准，不作猜测：
//   请求 {"protocolVersion":"1.1","epoch","runtimeId","requestId","method","params"}，方法依次为
//   host.describe -> render.target.configure -> render.texture.load(逐纹理) -> render.frame.submit，
//   release() 另发 host.runtime.release；信封五项身份必须与在途请求一致才受理。
//   configure 请求取主相机 viewport、targetId=main、letterboxColor=#000000ff、resolutionScale=1；
//   texture.load 请求只带 artifactId 与 textureKey；frame.submit 请求即 RenderFrame payload，
//   contextGeneration 取自 describe 上报，帧号自实现内部计数器起逐帧严格递增。
//   应答 data 复用成品 presenter 收据：describe.data.renderer{backend,fragmentHighp,maxTextureSize,
//   maxBackbufferPixels,textureBudgetBytes,contextGeneration}；configure.data{contextGeneration,
//   backbufferSize,viewportPixels,cssSize}；texture.load.data{textureKey,allocationBytes,
//   contextGeneration,state}；frame.submit.data{frameId,status,contextGeneration,quadCount,
//   batchCount,geometryHash}；失败应答按模板 {ok:false,error:{code,messageKey,retryable}}。
//   只有成功呈现过的目标才可进入 READY；释放后迟到应答一律拒绝。
#define main sprite_world_fixture_main
// 复用 sprite_world.cpp 的 Bundle 1.2 Fixture、load()（返回 Loaded{bundle,graphs}）与 id()/check()
// 助手；仅把其 main 宏改名后整体包含，避免大段复制 fixture 代码。
#include "sprite_world.cpp"
#undef main

#include "engine/runner.hpp"
#include "engine/sprite_host.hpp"

#include <iostream>
#include <set>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

namespace {
using namespace gg;
using namespace gg::runtime;

constexpr auto host_epoch = "00000000-0000-4000-8000-000000000500";
constexpr auto world_runtime = "00000000-0000-4000-8000-000000000001";
constexpr auto artifact_id = "00000000-0000-4000-8000-000000000300";
// 与 sprite_world 正常向量一致的渲染上下代；describe 上报它后各阶段应答必须回带同值。
constexpr auto context_generation = "7";

// 捕获出站请求的宿主替身；SpriteHost 只通过它与世界单写交互。
struct HostStub {
    std::vector<Json> sent;
    unsigned serial = 700;
    SpriteHost host;
    HostStub(const Json& bundle, std::string artifact)
        : host(host_epoch, world_runtime, std::move(artifact), bundle, [this] { return id(serial++); },
               [this](const Json& request) { sent.push_back(request); }) {}

    std::size_t pump(const WorldRunner& world, double alpha) {
        const std::size_t before = sent.size();
        host.pump(world, alpha);
        return sent.size() - before;
    }
};

// 按请求原样回填信封身份的合格应答；含 method（accepts 逐字核对）。
Json envelope(const Json& request, Json data) {
    if(request.at("method")=="host.describe"){
        data["hostIoVersion"]="1.1";data["hostBuild"]="sprite-protocol-test";
        data["audio"]={{"backends",Json::array()},{"timingClass","unavailable"},{"unlocked",false},{"supportsPan",false},{"supportsStream",false}};
        data["limits"]={{"maxPacketBytes",2097152},{"maxQuads",8192},{"maxVoices",64}};
    }
    return {{"protocolVersion", "1.1"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"method", request.at("method")}, {"ok", true},
            {"data", std::move(data)}};
}

// describe.data.renderer 的合法能力（render.webgl1.quad80.v1 开发配置的完整要求）。
Json renderer_caps(const char* backend = "webgl1", bool fragment_highp = true, unsigned max_texture_size = 4096,
                   unsigned max_backbuffer_pixels = 4194304, const char* texture_budget = "134217728",
                   const char* generation = context_generation) {
    return {{"backend", backend}, {"fragmentHighp", fragment_highp}, {"maxTextureSize", max_texture_size},
            {"maxBackbufferPixels", max_backbuffer_pixels}, {"textureBudgetBytes", texture_budget},
            {"contextGeneration", generation}};
}

// configure.data：画布尺寸取主相机视口（browser 模板将 canvas 设为相机 viewport），
// 视口像素铺满、无信箱偏移，cssSize 与像素一致。
Json configure_reply(const Json& request) {
    return envelope(request, {{"contextGeneration", context_generation},{"effectiveDpr",1},
                                 {"backbufferSize", {{"width", 320}, {"height", 180}}},
                                 {"viewportPixels", {{"x", 0}, {"y", 0}, {"width", 320}, {"height", 180}}},
                                 {"cssSize", {{"x", 320}, {"y", 180}}}});
}

Json canned_reply(const Json& request) {
    const auto& method = request.at("method");
    if (method == "host.describe") return envelope(request, Json{{"renderer", renderer_caps()}});
    if (method == "render.target.configure") return configure_reply(request);
    if (method == "render.texture.load") {
        // 收据与 quad80-png 模板一致：allocationBytes 为像素块字节数的十进制字符串。
        return envelope(request, {{"textureKey", request.at("params").at("textureKey")},
                                     {"allocationBytes", "16"},
                                     {"contextGeneration", context_generation},
                                     {"state", "ready"}});
    }
    if (method == "render.frame.submit") {
        const auto& frame = request.at("params");
        const auto& geometry = frame.at("geometry");
        return envelope(request, {{"frameId", frame.at("frameId")}, {"status", "submitted"},
                                     {"contextGeneration", frame.at("contextGeneration")},
                                     {"quadCount", geometry.at("quadCount")},
                                     {"batchCount", geometry.at("quadCount")},
                                     {"geometryHash", geometry.at("sha256")}});
    }
    throw std::runtime_error("unexpected request: " + text(method));
}

// ok=false 的应答按真实模板 serve() 的错误形状回传错误码。
Json error_reply(const Json& request) {
    return {{"protocolVersion", "1.1"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"method", request.at("method")}, {"ok", false},
            {"error", {{"code", "NOT_FOUND"}, {"messageKey", "resource.NOT_FOUND"}, {"retryable", false}}}};
}

// 泵到无新请求为止并逐条应答；每次只处理最后一条（实现同时仅允许一个在途请求）。
void exchange(HostStub& stub, const WorldRunner& world, double alpha) {
    for (unsigned round = 0; round < 8; ++round) {
        const std::size_t before = stub.sent.size();
        stub.host.pump(world, alpha);
        if (stub.sent.size() == before) break;
        const auto response = canned_reply(stub.sent.back());
        check(stub.host.accepts(response), "identity-matched reply must be accepted");
        stub.host.complete(response);
    }
}

// 握手成功路径：四个方法依次单向推进，只有提交帧成功后 READY。
void handshake() {
    const Fixture fixture;
    const auto loaded = load(fixture);
    WorldRunner world(world_runtime, loaded.bundle, loaded.graphs, profile, fixture.profile_hash);
    HostStub stub(loaded.bundle, artifact_id);

    // 首个调度片只开 host.describe；信封身份必须取自构造参数。
    check(stub.pump(world, 1) == 1u, "first pump opens with a single host.describe");
    const auto& describe = stub.sent.at(0);
    check(describe.at("protocolVersion") == "1.1" && describe.at("epoch") == host_epoch &&
              describe.at("runtimeId") == world_runtime && uuid(text(describe.at("requestId"))),
          "describe carries the constructor identity");
    check(describe.at("method") == "host.describe" && describe.at("params") == Json::object(),
          "handshake opens with empty describe params");
    const auto describe_reply = envelope(describe, Json{{"renderer", renderer_caps()}});
    check(stub.host.accepts(describe_reply), "matched renderer reply accepted");
    stub.host.complete(describe_reply);
    check(!stub.host.ready(), "no target has been presented yet");

    // configure 按主相机视口与固定参数取形。
    check(stub.pump(world, 1) == 1u, "configure follows the accepted renderer");
    const auto& configure = stub.sent.at(1);
    check(configure.at("method") == "render.target.configure" &&
              configure.at("params") == Json{{"targetId", "main"},
                                                {"logicalSize", {{"width", 320}, {"height", 180}}},
                                                {"letterboxColor", "#000000ff"},
                                                {"resolutionScale", 1}},
          "configure targets main with the camera viewport");
    stub.host.complete(configure_reply(configure));

    // texture.load 逐纹理引用成品 artifactId 与 bundle 纹理键。
    check(stub.pump(world, 1) == 1u, "texture.load follows configure");
    const auto& texture = stub.sent.at(2);
    check(texture.at("method") == "render.texture.load" &&
              texture.at("params") == Json{{"artifactId", artifact_id},
                                              {"textureKey", loaded.bundle.at("render").at("textures").at(0).at("textureKey")}},
          "texture.load references the artifact and bundle texture key");
    stub.host.complete(canned_reply(texture));

    // 最后一纹理完成后同一调度片转入 draw；payload 即 RenderFrame，帧号不预设起点。
    check(stub.pump(world, 1) == 1u, "frame.submit follows the last texture");
    const auto& submit = stub.sent.at(3);
    check(submit.at("method") == "render.frame.submit", "handshake closes with frame.submit");
    const auto frame_id = runtime_u64(submit.at("params").at("frameId"));
    check(submit.at("params") == world.sprite_frame(1, frame_id, 7).payload,
          "frame.submit carries the exact Quad80 payload");
    stub.host.complete(canned_reply(submit));
    check(stub.host.ready(), "ready only after a submitted frame");
    check(stub.sent.size() == 4u, "handshake sends exactly four requests");
    std::set<std::string> request_ids;
    for (const auto& request : stub.sent)
        check(request_ids.insert(text(request.at("requestId"))).second, "request ids stay unique");

    // 同一 (tick, alpha) 采样不得重复提交；世界推进后才再出下一帧。
    check(stub.pump(world, 1) == 0u, "an identical sample is not resubmitted");
    world.start();
    const auto step = world.fixed_step();
    check(step.completed && step.diagnostics.empty(), "Graph1 tick advances the committed world");
    check(stub.pump(world, 0.5) == 1u, "a fresh sample submits the next frame");
    const auto& second = stub.sent.back();
    check(second.at("method") == "render.frame.submit", "steady state submits frames");
    const auto second_id = runtime_u64(second.at("params").at("frameId"));
    check(second_id > frame_id, "frame ids advance strictly");
    check(second.at("params") == world.sprite_frame(0.5, second_id, 7).payload,
          "next payload matches the committed tick and interpolation");
    stub.host.complete(canned_reply(second));
    check(stub.host.ready(), "readiness persists across frames");
}

// 专测应答身份匹配：信封五项任一错误都不受理，也不消耗在途请求。
void identity() {
    const Fixture fixture;
    const auto loaded = load(fixture);
    WorldRunner world(world_runtime, loaded.bundle, loaded.graphs, profile, fixture.profile_hash);
    HostStub stub(loaded.bundle, artifact_id);
    stub.host.pump(world, 1);
    const auto correct = envelope(stub.sent.at(0), Json{{"renderer", renderer_caps()}});
    check(stub.host.accepts(correct), "matched reply accepted while pending");

    const std::vector<std::pair<const char*, Json>> mutations{
        {"protocolVersion", "1.0"}, {"epoch", id(499)}, {"runtimeId", id(2)},
        {"requestId", id(999)}, {"method", "render.target.configure"}};
    for (const auto& [field, value] : mutations) {
        auto wrong = correct;
        wrong[field] = value;
        if (stub.host.accepts(wrong))
            throw std::runtime_error(std::string("wrong ") + field + " must not be accepted");
        reject([&] { stub.host.complete(wrong); }, "HOST_REPLY_STALE");
        if (!stub.host.accepts(correct))
            throw std::runtime_error(std::string("rejected ") + field + " must not consume the pending request");
    }
    // 非对象与缺身份字段的应答同样不受理。
    check(!stub.host.accepts(Json::array()), "non-object replies are never accepted");
    check(!stub.host.accepts(Json{{"ok", true}}), "replies without identity are never accepted");
    stub.host.complete(correct);
    if (stub.host.accepts(correct))
        throw std::runtime_error("completed request id must stop accepting replies");

    // 身份破坏不改变握手：剩余阶段照常推进到呈现成功。
    exchange(stub, world, 1);
    check(stub.host.ready(), "handshake still completes after identity mismatches");

    // ok=false 的应答把模板 error.code 作为 Error 抛出。
    HostStub failing(loaded.bundle, artifact_id);
    failing.host.pump(world, 1);
    reject([&] { failing.host.complete(error_reply(failing.sent.at(0))); }, "NOT_FOUND");
}

// renderer 能力逐项不符即拒绝，错误码以实现为准；任何一项不符都不得就绪。
void renderer_rejects() {
    const Fixture fixture;
    const auto loaded = load(fixture);
    const std::vector<std::pair<Json, const char*>> invalid = {
        {renderer_caps("unavailable"), "RENDER_PROFILE_UNSUPPORTED"},
        {renderer_caps("webgl1", false), "RENDER_PROFILE_UNSUPPORTED"},
        {renderer_caps("webgl1", true, 1), "RENDER_PROFILE_UNSUPPORTED"},
        {renderer_caps("webgl1", true, 4096, 4194304, "15"), "RENDER_TEXTURE_LIMIT"}};
    for (const auto& [caps, code] : invalid) {
        WorldRunner world(world_runtime, loaded.bundle, loaded.graphs, profile, fixture.profile_hash);
        HostStub stub(loaded.bundle, artifact_id);
        stub.host.pump(world, 1);
        const auto reply = envelope(stub.sent.at(0), Json{{"renderer", caps}});
        check(stub.host.accepts(reply), "identity binds before the capability verdict");
        reject([&] { stub.host.complete(reply); }, code);
        check(!stub.host.ready(), "invalid renderer capability never becomes ready");
    }
}

// 释放只发一条 host.runtime.release；迟到应答按 HOST_REPLY_STALE 拒绝，释放幂等。
void release_rejects_late_replies() {
    const Fixture fixture;
    const auto loaded = load(fixture);
    WorldRunner world(world_runtime, loaded.bundle, loaded.graphs, profile, fixture.profile_hash);

    // 半途释放：describe 仍在途时释放。
    {
        HostStub stub(loaded.bundle, artifact_id);
        stub.host.pump(world, 1);
        const auto late = canned_reply(stub.sent.at(0));
        stub.host.release();
        check(stub.sent.size() == 2u && stub.sent.back().at("method") == "host.runtime.release" &&
                  stub.sent.back().at("params") == Json::object(),
              "release sends exactly one host.runtime.release");
        check(!stub.host.ready(), "released host is not ready");
        check(!stub.host.accepts(late), "late handshake reply is rejected after release");
        reject([&] { stub.host.complete(late); }, "HOST_REPLY_STALE");
        const auto before = stub.sent.size();
        stub.host.release();
        stub.host.pump(world, 1);
        check(stub.sent.size() == before, "release stays idempotent and silent");
    }

    // 呈现成功后释放：在途帧收据同样按迟到拒绝，就绪状态被清除。
    {
        HostStub stub(loaded.bundle, artifact_id);
        exchange(stub, world, 1);
        check(stub.host.ready(), "handshake presented the first target");
        world.start();
        check(world.fixed_step().completed, "tick advances for the second frame");
        check(stub.pump(world, 0.5) == 1u, "second frame is in flight");
        const auto late = canned_reply(stub.sent.back());
        stub.host.release();
        check(!stub.host.ready(), "release clears readiness");
        check(!stub.host.accepts(late), "late frame receipt is rejected after release");
        reject([&] { stub.host.complete(late); }, "HOST_REPLY_STALE");
    }
}
}

int main(int argc, char** argv) {
    // 显式引用被改名的 fixture main，避免未用告警并保持其编译验证。
    (void)&sprite_world_fixture_main;
    try {
        check(argc == 2, "pass one named sprite host vector");
        const std::string test = argv[1];
        if (test == "HANDSHAKE") handshake();
        else if (test == "IDENTITY") identity();
        else if (test == "RENDERER") renderer_rejects();
        else if (test == "RELEASE") release_rejects_late_replies();
        else throw std::runtime_error("unknown sprite host vector");
        std::cout << test << " PASS" << std::endl;
        return 0;
    } catch (const std::exception& e) {
        std::cerr << e.what() << std::endl;
        return 1;
    }
}
