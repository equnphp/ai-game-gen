// GG_GAME_WEBAUDIO_PCM 开发档（H5 整段 PCM 出声）的回归片段：同一源码按三个入口编译。
// PNG/WASM 两个 ABI 入口各自嵌入 game-build.hpp 的构建身份（由片段生成），通过真实
// gg_game_* 入口驱动 RuntimePort；宿主替身按 h5 模板同款方式复制消息并把回执经
// gg_game_complete 排队、由 gg_game_pump 消费，绝不绕开 ABI 队列。PORT 入口直接观察
// 端口的音频会话状态。目录层能力矩阵按合同核 manifest 加逐块校验的 IR 派生能力，不构造世界。
#include "sprite_world_fixture.hpp"

#include "engine/catalog.hpp"
#include "engine/ir.hpp"

#include <deque>
#include <functional>
#include <iostream>
#include <map>
#include <set>
#include <stdexcept>
#include <string>
#include <utility>
#include <vector>

#if !defined(GG_GAME_WEBAUDIO_TEST_PNG) && !defined(GG_GAME_WEBAUDIO_TEST_WASM) && !defined(GG_GAME_WEBAUDIO_TEST_PORT)
#error "game webaudio tests require one profile macro: PNG / WASM / PORT"
#endif

// ABI 入口的标准头在进入 namespace 之前引入。
#if defined(GG_GAME_WEBAUDIO_TEST_PNG) || defined(GG_GAME_WEBAUDIO_TEST_WASM)
#include "game/game_runtime_v1_1.h"
#include <cstring>
#include <functional>
#endif

namespace webaudio_test {
using namespace gg;
using namespace gg::runtime;
using sprite_world_test::check;
void check(bool ok, const std::string& reason) { sprite_world_test::check(ok, reason.c_str()); }

constexpr auto profile = "gg-wasm32-graph1-webaudio-pcm-dev-1";
constexpr auto registry = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
constexpr auto compiler = "webaudio-pcm-test-fixture";

std::string fid(unsigned value) { return sprite_world_test::id(value); }
Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

// WebAudio 档的最小 Bundle1.2：主摄像机场景。
// mode=plain 无图无缓冲（可整链装载）；sources=仅 playOnStart 的无图构件（含真实 PCM）；
// graph=普通 Graph1；play=含 AUDIO_PLAY 的图。目录层矩阵使用全部形状。
struct Fixture {
    Json manifest;
    std::map<std::string, std::string> blocks;
    std::string profile_hash = hash("webaudio-pcm-test-profile-identity");

    std::string add(std::string bytes, const char* purpose, const char* media) {
        const auto key = hash(bytes);
        manifest["blocks"].push_back({{"hash", key}, {"bytes", std::to_string(bytes.size())},
                                      {"mediaType", media}, {"purpose", purpose}});
        check(blocks.emplace(key, std::move(bytes)).second, "duplicate fixture block");
        return key;
    }

    explicit Fixture(const char* mode = "plain") {
        const std::string_view shape = mode;
        manifest = {{"bundleFormat", "gg-runtime-bundle-1.2"}, {"capabilitySet", "scene2-media-physics-1"},
            {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", compiler},
            {"catalogHash", contracts::graph_nodes_hash()}, {"schemaCatalogHash", registry},
            {"runtimeProfileId", profile}, {"runtimeProfileHash", profile_hash}, {"fixedStepHz", 60},
            {"entrySceneId", fid(4100)}, {"inputMaps", Json::object()}, {"graphs", Json::array()},
            {"assets", Json::array()}, {"blocks", Json::array()},
            {"requiredCapabilities", Json{"audio.io.v1", "host.io.1.1"}},
            {"inputPolicy", "gg-action-state-1"}, {"unitsPerMeter", 100},
            {"scene", {{"documentId", fid(4100)}, {"planes", {{fid(4101), {{"name", "Ground"}, {"baseHeight", 0}}}}},
                       {"entities", Json::object()},
                       {"activeCamera", {{"entityId", fid(4102)}, {"componentId", fid(4103)}}}}},
            {"render", {{"profileId", "gg-webgl1-quad80-1"}, {"clearColor", "#000000ff"},
                        {"textures", Json::array()}, {"bindings", Json::array()}}},
            {"audio", {{"profileId", "gg-audio-io-1"}, {"masterBusId", "master"}, {"listenerEntityId", nullptr},
                       {"buses", Json::array()}, {"buffers", Json::array()}, {"sources", Json::array()}}},
            {"physics", {{"profileId", "gg-box2d-3.1.1-scalar-1"},
                         {"gravityAuthorUnitsPerSecondSquared", xy(0, 980.665)}, {"substeps", 4},
                         {"maxLinearSpeedMetersPerSecond", 200}, {"heightPolicy", "interval_intersection_closed"},
                         {"categoryPairs", Json::array()}, {"materials", Json::array()},
                         {"contactEnterDistanceMeters", 0.005}, {"contactExitDistanceMeters", 0.01},
                         {"maxBodies", 10000}, {"maxShapes", 40000}, {"maxPairs", 8192}}}};
        // 主摄像机实体：所有形状共用。
        manifest["scene"]["entities"][fid(4102)] = {{"parentId", nullptr}, {"scheduleOrdinal", 0},
            {"transform", {{"x", 0}, {"y", 0}, {"rotationRadians", 0}, {"scaleX", 1}, {"scaleY", 1}}},
            {"spatial", {{"planeId", fid(4101)}, {"heightOffset", 0},
                         {"vertical", {{"min", 0}, {"max", 0}}}, {"visualOffset", xy(0, 0)}}},
            {"components", {{fid(4103), {{"id", fid(4103)}, {"type", "camera2d"}, {"schemaVersion", 1},
                {"enabled", true}, {"data", {{"followEntity", nullptr}, {"main", true},
                {"projection", "orthographic"}, {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}}}}}}}};
        if (shape == "sources") add_source();
        if (shape == "graph" || shape == "play") add_graph(shape == "play");
    }

    // 仅 playOnStart 的无图构件：一个真实 WAV 资产加 2 帧 f32 PCM 块。
    void add_source() {
        const auto blob = add(std::string(
            "RIFF\x2c\x00\x00\x00WAVEfmt \x10\x00\x00\x00\x03\x00\x01\x00"
            "\x80\xbb\x00\x00\x00\xee\x02\x00\x04\x00\x20\x00"
            "data\x08\x00\x00\x00\x00\x00\x00\x3f\x00\x00\x00\xbf", 52), "asset", "audio/wav");
        const auto chunk = add(std::string("\x00\x00\x00\x3f\x00\x00\x00\xbf", 8), "audio_pcm",
                               "application/octet-stream");
        const auto metadata = "sha256:d19bcd5edc490a247caf31fab0584f022377041664b373b131969b72e20fd35e";
        manifest["assets"].push_back({{"assetId", fid(4120)}, {"assetVersionId", fid(4121)},
            {"sourceBlobHash", blob}, {"sourceMetadataHash", metadata}, {"cookProfileId", "gg-audio-pcm-1"},
            {"blockHash", blob}, {"mediaType", "audio/wav"}, {"bytes", std::to_string(blocks.at(blob).size())}});
        const Json descriptor = {{"descriptorVersion", "gg-audio-pcm-1"}, {"cookKey", hash("fixed cook key")},
            {"clipDocumentId", fid(4122)}, {"sourceAssetId", fid(4120)}, {"sourceAssetVersionId", fid(4121)},
            {"sourceBlobHash", blob}, {"sourceMetadataHash", metadata}, {"format", "f32le_interleaved"},
            {"sampleRateHz", 48000}, {"channels", 1},
            {"once", {{"frames", "2"}, {"chunks", Json::array({{{"firstFrame", "0"}, {"frameCount", 2},
                {"block", {{"hash", chunk}, {"bytes", "8"}}}}})}}},
            {"intro", nullptr}, {"loop", nullptr},
            {"loopPolicy", {{"regionStartFrame", "0"}, {"regionEndFrame", "2"},
                {"crossfadeFrames", "0"}, {"fullClipLoop", true}}},
            {"stream", false}, {"envelope", {{"fadeInFrames", "0"}, {"fadeOutFrames", "0"}}}};
        const auto key = hash(descriptor.dump());
        manifest["audio"]["buffers"].push_back({{"bufferKey", key}, {"descriptor", descriptor}});
        manifest["audio"]["sources"].push_back({{"entityId", fid(4102)}, {"componentId", fid(4104)},
            {"bufferKey", key}, {"nativeTransport", nullptr}, {"busId", "master"}, {"volume", 0.8},
            {"loop", false}, {"playOnStart", true}, {"spatial", false}});
        manifest["scene"]["entities"][fid(4102)]["components"][fid(4104)] = {{"id", fid(4104)},
            {"type", "audio.source"}, {"schemaVersion", 1}, {"enabled", true},
            {"data", {{"clip", {{"kind", "document"}, {"type", "audio.clip"}, {"id", fid(4122)},
                      {"scopeDocumentId", nullptr}}},
                {"bus", "master"}, {"volume", 0.8}, {"loop", false}, {"playOnStart", true}, {"spatial", false}}}};
    }

    // Graph1 行为图；with_play 时带 AUDIO_PLAY 指令，包层声明同步加 audio.source.play.v1。
    void add_graph(bool with_play) {
        Json code = Json::array({{{"op", "SELF"}, {"dst", 0}}});
        Json required = Json::array({"audio.io.v1", "graph1.base.v1", "host.io.1.1"});
        if (with_play) {
            code.push_back({{"op", "AUDIO_PLAY"}, {"entity", 0}, {"componentId", fid(4104)}});
            required.push_back("audio.source.play.v1");
        }
        code.push_back({{"op", "RETURN"}});
        Json body = {{"irVersion", 1}, {"irRevision", 2}, {"documentId", fid(4110)},
            {"unitsVersion", "gg-plane-down-degree-authoring-1"}, {"compilerBuild", compiler},
            {"runtimeProfile", profile}, {"catalogHash", contracts::graph_nodes_hash()},
            {"constants", Json::array()}, {"variables", Json::array()}, {"registerTypes", {"entity", "vec2"}},
            {"entries", Json::array({{{"event", "onTick"}, {"pc", 0}, {"action", nullptr},
                                     {"intervalTicks", nullptr}, {"signal", nullptr}}})},
            {"code", std::move(code)}};
        const auto execution_hash = hash(body.dump());
        body["sourceVersion"] = fid(4111);
        auto& source = body["sourceMap"] = Json::array();
        for (std::size_t pc = 0; pc < body.at("code").size(); ++pc)
            source.push_back({{"pc", pc}, {"documentId", fid(4110)}, {"nodeId", fid(4112)},
                              {"sourcePath", "/nodes/" + fid(4112)}});
        const auto ir = add(body.dump(), "graph_ir", "application/vnd.gamegen.ir+json");
        manifest["graphs"].push_back({{"documentId", fid(4110)}, {"sourceVersion", fid(4111)},
            {"graphIRHash", ir}, {"irExecutionHash", execution_hash}, {"irVersion", 1},
            {"irRevision", 2}, {"sourceSchemaVersion", 1}});
        manifest["requiredCapabilities"] = std::move(required);
    }
};

// Schema 合法但被新档拒绝的纹理行：render 必须保持空值形状。
Json valid_texture(unsigned base) {
    const Json descriptor = {{"descriptorVersion", "gg-texture-rgba8-1"},
        {"cookKey", "sha256:5967bda9abfb90345b2fcf01c8f3bf7b801a75c78a4cdf6c41a01808f6d1c475"},
        {"sourceAssetId", fid(base)}, {"sourceAssetVersionId", fid(base + 1)},
        {"sourceBlobHash", registry},
        {"sourceMetadataHash", "sha256:d19bcd5edc490a247caf31fab0584f022377041664b373b131969b72e20fd35e"},
        {"sourceSize", {{"width", 2}, {"height", 2}}}, {"pixelsPerMeter", 12.5}, {"colorSpace", "srgb"},
        {"alphaMode", "straight"}, {"filter", "nearest"}, {"wrap", "clamp"}, {"mipmaps", false},
        {"levels", Json::array({{{"level", 0}, {"size", {{"width", 2}, {"height", 2}}},
            {"block", {{"hash", registry}, {"bytes", "16"}}}}})}};
    return {{"textureKey", "sha256:5967bda9abfb90345b2fcf01c8f3bf7b801a75c78a4cdf6c41a01808f6d1c475"},
            {"descriptor", descriptor}};
}

// 回执/事件构造助手：ABI 与端口入口共用同一消息形状。
Json resource_reply(const Json& request, const std::string& bytes) {
    return {{"protocolVersion", "1.0"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"ok", true},
            {"data", {{"offset", "0"}, {"eof", true}, {"decodedBytes", bytes.size()},
                      {"base64", sprite_world_test::base64(bytes)}}}};
}

Json describe_data(const char* build) {
    // 当前冻结 Host IO Schema 既有 host.describe 分支，回执沿用该分支的合法形状。
    return {{"renderer", {{"backend", "webgl1"}, {"fragmentHighp", true}, {"maxTextureSize", 4096},
                          {"maxBackbufferPixels", 4194304}, {"textureBudgetBytes", "134217728"},
                          {"contextGeneration", "7"}}},
            {"hostIoVersion", "1.1"}, {"hostBuild", build},
            {"audio", {{"backends", Json::array()}, {"timingClass", "unavailable"}, {"unlocked", false},
                       {"supportsPan", false}, {"supportsStream", false}}},
            {"limits", {{"maxPacketBytes", 2097152}, {"maxQuads", 8192}, {"maxVoices", 64}}}};
}

Json audio_describe_data(const char* build) {
    auto data = describe_data(build);
    data["renderer"] = {{"backend", "unavailable"}, {"fragmentHighp", false}, {"maxTextureSize", 0},
                        {"maxBackbufferPixels", 0}, {"textureBudgetBytes", "0"}, {"contextGeneration", "0"}};
    data["audio"]["backends"] = {"webaudio_f32"};
    data["audio"]["timingClass"] = "sample_scheduled";
    return data;
}

Json envelope(const Json& request, Json data) {
    return {{"protocolVersion", "1.1"}, {"epoch", request.at("epoch")}, {"runtimeId", request.at("runtimeId")},
            {"requestId", request.at("requestId")}, {"method", request.at("method")}, {"ok", true},
            {"data", std::move(data)}};
}

Json unlocked_event(unsigned seq, const std::string& epoch, const std::string& runtime,
                    const char* backend, const char* evidence) {
    return {{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
            {"eventSeq", std::to_string(seq)}, {"event", "audio.unlocked"},
            {"observedAtMonotonicMs", 0},
            {"data", {{"backend", backend}, {"evidence", evidence}}}};
}

// 目录层能力矩阵：四种接受形状 + 故意错误声明/坏音频形状 + registry 绑定。
void catalog_capabilities() {
    const auto profile_hash = hash("webaudio-pcm-test-profile-identity");
    // 合同口径：声明精确等于已验证 IR 派生能力并集 ∪ {audio.io.v1, host.io.1.1}。
    // 与世界装载同口径地对每个图块 verify_ir，把派生并集交给目录层精确核验；
    // 无图包的并集为空，只要求基础两能力。
    auto verdict = [&](const Json& manifest, const std::map<std::string, std::string>& blocks) {
        try {
            std::set<std::string> derived;
            for (const auto& graph : manifest.at("graphs")) {
                const auto program = runtime::verify_ir(parse(blocks.at(text(graph.at("graphIRHash"))), 1048576), profile);
                derived.insert(program.required_capabilities().begin(), program.required_capabilities().end());
            }
            (void)contracts::check_bundle_profile(manifest, profile, profile_hash, &derived);
            return std::string();
        } catch (const Error& error) { return error.code; }
    };
    // 夹具的能力声明随结果一起带回，失败信息里打印观察到的能力集合便于对照合同。
    struct Verdict { std::string code; Json declared; };
    auto mutate = [&](const char* mode, const std::function<void(Json&)>& edit) {
        Fixture fixture(mode);
        if (edit) edit(fixture.manifest);
        return Verdict{verdict(fixture.manifest, fixture.blocks), fixture.manifest.at("requiredCapabilities")};
    };
    auto accepted = [&](const Verdict& result, const char* what) {
        check(result.code.empty(), what + std::string(" (observed ") + result.code + ")");
    };
    auto rejected = [&](const Verdict& result, const char* expected, const char* what) {
        check(result.code == expected, what + std::string(" (observed ") + result.code +
              ", declared capabilities " + result.declared.dump() + ")");
    };
    accepted(mutate("plain", {}), "no-graph bundle accepted");
    accepted(mutate("sources", {}), "playOnStart-only no-graph bundle accepted");
    accepted(mutate("graph", {}), "plain graph bundle accepted");
    accepted(mutate("play", {}), "audio play bundle accepted");
    rejected(mutate("plain", [](Json& m) {
        m["requiredCapabilities"] = Json{"audio.io.v1", "graph1.base.v1", "host.io.1.1"}; }),
        "BUNDLE_CAPABILITY_MISMATCH", "graph1 capability without graphs");
    rejected(mutate("plain", [](Json& m) { m["requiredCapabilities"] = Json{"audio.io.v1"}; }),
        "BUNDLE_CAPABILITY_MISMATCH", "missing host.io.1.1");
    rejected(mutate("play", [](Json& m) {
        m["requiredCapabilities"] = Json{"audio.io.v1", "graph1.base.v1", "host.io.1.1"}; }),
        "BUNDLE_CAPABILITY_MISMATCH", "audio play without declared capability");
    rejected(mutate("graph", [](Json& m) { m["requiredCapabilities"].push_back("render.webgl1.quad80.v1"); }),
        "BUNDLE_CAPABILITY_MISMATCH", "render capability rejected");
    rejected(mutate("sources", [](Json& m) { m["audio"]["buffers"][0]["descriptor"]["stream"] = true; }),
        "BUNDLE_CAPABILITY_MISMATCH", "streaming descriptor rejected");
    rejected(mutate("plain", [](Json& m) { m["render"]["textures"].push_back(valid_texture(4200)); }),
        "BUNDLE_CAPABILITY_MISMATCH", "non-empty render rejected");
    rejected(mutate("plain", [](Json& m) { m["audio"]["masterBusId"] = "sub"; }),
        "BUNDLE_CAPABILITY_MISMATCH", "single master enforced");
    rejected(mutate("plain", [](Json& m) {
        m["audio"]["buses"].push_back({{"id", "sub"}, {"parentId", nullptr}, {"gain", 1},
            {"mute", false}, {"voiceLimit", 8}, {"stealPolicy", "reject"}}); }),
        "BUNDLE_CAPABILITY_MISMATCH", "custom buses rejected");
    rejected(mutate("plain", [](Json& m) {
        m["schemaCatalogHash"] = "sha256:4f092310d60ece922e68d4d52c62160d74088fa0dbd9e78803bbfc921f386e79"; }),
        "BUNDLE_PROFILE_MISMATCH", "private registry rejected");
    rejected(mutate("plain", [](Json& m) { m["runtimeProfileId"] = "gg-wasm32-graph1-sprite-png-dev-1"; }),
        "BUNDLE_PROFILE_MISMATCH", "profile id binding");
}

#if defined(GG_GAME_WEBAUDIO_TEST_PNG) || defined(GG_GAME_WEBAUDIO_TEST_WASM)

// 宿主替身：gg_host_bridge 只复制消息；回执经 gg_game_complete 排队，pump 消费。
struct Host {
    std::vector<Json> requests;
    unsigned frame = 0, serial = 900;
};
Host& host() { static Host value; return value; }
} // namespace webaudio_test

extern "C" void gg_host_bridge(const void* utf8, std::uint32_t bytes) {
    webaudio_test::host().requests.push_back(gg::parse(std::string(static_cast<const char*>(utf8), bytes)));
}

namespace webaudio_test {

// ABI 包装：与 h5 模板同款的有界复制与回灌。
int32_t abi_bytes(const std::string& wire, int32_t (*operation)(const void*, std::uint32_t)) {
    auto* pointer = gg_game_alloc(static_cast<std::uint32_t>(wire.size()));
    check(pointer != nullptr, "abi alloc");
    std::memcpy(pointer, wire.data(), wire.size());
    const auto status = operation(pointer, static_cast<std::uint32_t>(wire.size()));
    gg_game_free(pointer);
    return status;
}
int32_t complete(const Json& packet) { return abi_bytes(packet.dump(), gg_game_complete); }
int32_t complete_wire(const std::string& wire) { return abi_bytes(wire, gg_game_complete); }

Json submit(const Json& request) {
    check(abi_bytes(request.dump(), gg_game_submit) == 0, "abi submit accepted");
    const auto size = gg_game_result_size();
    check(size > 0, "abi result size");
    auto* pointer = gg_game_alloc(size);
    check(pointer != nullptr, "abi result alloc");
    const auto copied = gg_game_result_copy(pointer, size);
    Json reply;
    if (copied == static_cast<int32_t>(size))
        reply = parse(std::string(static_cast<const char*>(pointer), size));
    gg_game_free(pointer);
    gg_game_result_release();
    check(copied == static_cast<int32_t>(size), "abi result copy");
    check(reply.at("requestId") == request.at("requestId"), "abi reply identity");
    return reply;
}

Json request(const char* method, Json params) {
    return {{"protocolVersion", "1.1"}, {"requestId", fid(++host().serial)},
            {"method", method}, {"params", std::move(params)}};
}

int32_t pump() { return gg_game_pump(++host().frame, 0, host().frame * 16.0, 5); }

// 反复 pump 并把出站请求逐条回灌；serve 把请求映射为回执/事件。
void run(const std::function<Json(const Json&)>& serve, const char* what) {
    for (unsigned round = 0; round < 64; ++round) {
        const auto before = host().requests.size();
        const auto status = pump();
        check(status >= 0 && !(gg_game_pump_flags() & 4), std::string(what) + ": pump");
        for (auto index = before; index < host().requests.size(); ++index)
            check(complete(serve(host().requests.at(index))) == 0, std::string(what) + ": completion");
        if (!(gg_game_pump_flags() & 1) && host().requests.size() == before) return;
    }
    throw std::runtime_error(std::string(what) + ": traffic did not settle");
}

template<class Fixture>
Json artifact_for(const Fixture& fixture) {
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    std::uint64_t total = raw.size();
    for (const auto& [key, bytes] : fixture.blocks) total += bytes.size();
    return {{"artifactId", fid(4300)}, {"kind", "runtime_bundle"}, {"manifestHash", manifest_key},
            {"contentHash", manifest_key}, {"bytes", std::to_string(total)}};
}

// 经 ABI 装载：资源 reply 全部走 1.0 原通道；装载完成后的首个会话请求留给调用方。
// PNG 档在呈现首帧前保持 LOADING（expect_ready=false），新档无图形目标直接 READY。
template<class Fixture>
std::string load_runtime(const Fixture& fixture, const char* selected, const char* what) {
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    const auto created = submit(request("runtime.create", {{"bundle", artifact_for(fixture)},
        {"seed", "1"}, {"profileId", selected}}));
    check(created.at("ok") == true, std::string(what) + ": create accepted");
    const auto runtime = text(created.at("data").at("runtimeId"));
    std::set<std::string> fetched;
    for (unsigned round = 0; round < 64; ++round) {
        const auto before = host().requests.size();
        const auto status = pump();
        check(status >= 0 && !(gg_game_pump_flags() & 4), std::string(what) + ": pump");
        bool session = false;
        for (auto index = before; index < host().requests.size(); ++index) {
            const auto& incoming = host().requests.at(index);
            if (incoming.at("method") != "resource.read") { session = true; break; }
            const auto key = text(incoming.at("params").at("hash"));
            check(fetched.insert(key).second, std::string(what) + ": resource fetched once");
            check(complete(resource_reply(incoming, key == manifest_key ? raw : fixture.blocks.at(key))) == 0,
                  std::string(what) + ": resource completion");
        }
        if (session) break;
    }
    const auto read = submit(request("runtime.read", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
        {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}}));
    check(read.at("data").at("state") == "LOADING", std::string(what) + ": waits for host");
    check(!host().requests.empty() && host().requests.back().at("method") == "host.describe" &&
              host().requests.back().at("params") == Json::object(),
          std::string(what) + ": session opens with empty host.describe");
    return runtime;
}

#if defined(GG_GAME_WEBAUDIO_TEST_PNG)

// PNG 档基线：1.0 资源通道与 SpriteHost 握手全部照旧，完成包经同一 ABI 队列。
std::string png_ready(bool start) {
    const sprite_world_test::Fixture fixture;
    const auto runtime = load_runtime(fixture, sprite_world_test::profile, "png load");
    // 装载完成后的首个在途请求是 host.describe；先回执它，再走 configure/texture/frame。
    const auto& describe = host().requests.back();
    check(complete(envelope(describe, describe_data("game-webaudio-png-test"))) == 0,
          "png describe reply queued");
    run([&](const Json& incoming) -> Json {
        const auto& method = incoming.at("method");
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
            data = {{"frameId", frame.at("frameId")}, {"status", "submitted"},
                    {"contextGeneration", frame.at("contextGeneration")}, {"quadCount", geometry.at("quadCount")},
                    {"batchCount", geometry.at("quadCount")}, {"geometryHash", geometry.at("sha256")}};
        } else throw std::runtime_error("unexpected sprite request: " + text(method));
        return envelope(incoming, std::move(data));
    }, "png handshake");
    // 首帧呈现成功后进入 READY，start 才被受理。
    const auto read = submit(request("runtime.read", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
        {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}}));
    check(read.at("data").at("state") == "READY", "png runtime ready after handshake");
    if (start) check(submit(request("runtime.start", {{"runtimeId", runtime}})).at("ok") == true,
        "png start after ready");
    return runtime;
}

// 1.0 资源 reply 走原通道且 SpriteHost 通道未被破坏。
void png_channel() {
    const auto runtime = png_ready(true);
    check(runtime.size() == 36, "png runtime id present");
    check(pump() >= 0 && !(gg_game_pump_flags() & 4), "png pump after start stays healthy");
}

// 音频方法与事件在 PNG 档仍被 SpriteHost 校验器拒绝。
void png_rejects_audio() {
    const auto runtime = png_ready(true);
    check(pump() >= 0, "png frame pump before audio probes");
    check(!host().requests.empty(), "png has in-flight host traffic");
    const auto epoch = text(host().requests.back().at("epoch"));
    // 在途图形请求的 requestId 被复用为音频回执：先被档位校验器拒绝，不进入队列。
    const auto& inflight = host().requests.back();
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", inflight.at("requestId")}, {"method", "audio.voice.start"}, {"ok", true},
        {"data", Json::object()}}) == -1, "png rejects audio.voice.start reply");
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", inflight.at("requestId")}, {"method", "audio.buffer.load"}, {"ok", true},
        {"data", Json::object()}}) == -1, "png rejects audio.buffer.load reply");
    check(complete(unlocked_event(1, epoch, runtime, "webaudio_f32", "audio_context_running")) == -1,
          "png rejects audio.unlocked event");
    check(complete(unlocked_event(2, epoch, runtime, "webaudio_f32", "audio_context_running")) == -1,
          "png rejects subsequent audio events");
    // 合法 RPC 与图形通道不受影响：拒绝只针对音频方法/事件。
    check(submit(request("runtime.read", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
        {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}})).at("ok") == true,
        "png still serves rpc after audio rejections");
}

#else // GG_GAME_WEBAUDIO_TEST_WASM

// 新档基线：装载经 1.0 原通道，装载完成后音频会话首步 host.describe 并回执。
std::string webaudio_ready() {
    const Fixture fixture;
    const auto runtime = load_runtime(fixture, profile, "webaudio load");
    check(complete(envelope(host().requests.back(), audio_describe_data("game-webaudio-wasm-test"))) == 0,
          "describe reply queued");
    run([](const Json&) -> Json { throw std::runtime_error("no further traffic expected"); },
        "webaudio describe");
    // 缓冲为空：装载阶段无后续请求。
    const auto probes = host().requests.size();
    run([](const Json&) -> Json { throw std::runtime_error("no further traffic expected"); }, "webaudio idle");
    check(host().requests.size() == probes, "empty plan stays idle");
    return runtime;
}

// dispatcher 正向流（资源 1.0 原通道 + describe + unlocked）与全部拒绝路径。
void abi_dispatcher() {
    const auto runtime = webaudio_ready();
    const auto epoch = text(host().requests.front().at("epoch"));
    // 未知 requestId 的 audio.buffer.load 回执被拒（不在途且不属音源方法集）。
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", fid(4440)}, {"method", "audio.buffer.load"}, {"ok", true},
        {"data", Json::object()}}) == -1, "unknown buffer request rejected");
    // 未知 requestId 的会话方法同样被拒（描述已消费，无在途会话请求）。
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", fid(4441)}, {"method", "host.runtime.release"}, {"ok", true},
        {"data", Json::object()}}) == -1, "unknown session request rejected");
    // 坏信封：ok=true 缺 data、未知事件、协议版本不符。
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", fid(4442)}, {"method", "audio.voice.start"}, {"ok", true}}) == -1,
        "ok reply without data rejected");
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"eventSeq", "1"}, {"event", "audio.context_lost"}, {"data", Json::object()}}) == -1,
        "unknown event rejected");
    check(complete({{"protocolVersion", "1.0"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"eventSeq", "1"}, {"event", "audio.unlocked"}, {"data", Json::object()}}) == -1,
        "wrong protocol version rejected");
    // audio.unlocked 进入 dispatcher 并推进登记序号；重放同序号被拒（状态已改变的证据）。
    check(complete(unlocked_event(1, epoch, runtime, "webaudio_f32", "audio_context_running")) == 0,
          "unlocked accepted");
    check(complete(unlocked_event(1, epoch, runtime, "webaudio_f32", "audio_context_running")) == -1,
          "unlocked replay rejected");
    run([](const Json&) -> Json { throw std::runtime_error("no traffic while consuming"); }, "consume unlocked");
    // 未知音源回执乐观受理后由 AudioVoices 待决表静默丢弃：pump 不失败。
    check(complete({{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", fid(4443)}, {"method", "audio.voice.start"}, {"ok", true},
        {"data", {{"voiceId", fid(4444)}, {"state", "scheduled"}, {"backend", "webaudio_f32"},
                  {"evidence", "web_audio_scheduled"}}}}) == 0, "unknown voice reply queued");
    run([](const Json&) -> Json { throw std::runtime_error("no traffic while consuming"); }, "consume voice reply");
    // 无效证据在 ABI 队列前拒绝，合法的后续事件仍能进入活动代次。
    check(complete(unlocked_event(2, epoch, runtime, "webaudio_f32", "gesture_required")) == -1,
          "bad evidence rejected before enqueue");
    check(complete(unlocked_event(2, epoch, runtime, "webaudio_f32", "audio_context_running")) == 0,
          "valid receipt still accepted after failure");
}

// 限额：2 MiB 单包、8 MiB 队列字节、256 包与每次 pump 64 包/4 MiB 全部沿 ABI1.1 既有规则。
void abi_limits() {
    const auto runtime = webaudio_ready();
    const auto epoch = text(host().requests.front().at("epoch"));
    // 单包上限：超额包在入队前被拒。
    const Json oversized = {{"protocolVersion", "1.1"}, {"epoch", epoch}, {"runtimeId", runtime},
        {"requestId", fid(4450)}, {"method", "audio.buffer.load"}, {"ok", true},
        {"data", {{"pad", std::string(2097153, 'x')}}}};
    check(complete(oversized) == -1, "oversize packet rejected");
    // 8 MiB 队列字节上限：32 个 256 KiB 事件正好填满，第 33 个被拒。
    auto make_event = [&](unsigned seq, std::size_t target) {
        Json item = unlocked_event(seq, epoch, runtime, "webaudio_f32", "audio_context_running");
        item["event"] = "audio.voice_observed";
        item["data"] = {{"voiceId", fid(4445)}, {"sourceOrdinal", "0"}, {"state", "failed"},
            {"reasonCode", ""}, {"evidence", "error"}, {"positionFrame", nullptr},
            {"positionSource", "unavailable"}, {"part", nullptr}};
        auto wire = item.dump();
        if (wire.size() < target) item["data"]["reasonCode"] = std::string(target - wire.size(), 'x');
        wire = item.dump();
        check(wire.size() == target, "padded event has the exact wire size");
        return wire;
    };
    for (unsigned seq = 1; seq <= 32; ++seq)
        check(complete_wire(make_event(seq, 262144)) == 0, "byte budget packet queued");
    check(complete_wire(make_event(33, 262144)) == -5, "8 MiB queue bytes enforced");
    // 每次 pump 至多 64 包/4 MiB：16 包/pump × 2 次 pump 清空。
    check(pump() >= 0, "byte drain 1");
    check((gg_game_pump_flags() & 1) != 0, "4 MiB per pump keeps packets queued");
    check(pump() >= 0, "byte drain 2");
    check(!(gg_game_pump_flags() & 1), "byte queue fully consumed");
    // 256 包上限：小事件 34..289 共 256 个；第 290 个被拒。
    for (unsigned seq = 34; seq <= 289; ++seq)
        check(complete(unlocked_event(seq, epoch, runtime, "webaudio_f32", "audio_context_running")) == 0,
              "small event queued");
    check(complete(unlocked_event(290, epoch, runtime, "webaudio_f32", "audio_context_running")) == -5,
          "256 packet cap enforced");
    // 恰好四次 pump × 64 包清空。
    for (unsigned round = 0; round < 4; ++round) check(pump() >= 0, "packet drain round");
    check(!(gg_game_pump_flags() & 1), "queue drained in exactly four pumps");
}

#endif
} // namespace webaudio_test
#endif // ABI 包装与宿主替身只在 PNG/WASM 两个 ABI 入口编译

#if defined(GG_GAME_WEBAUDIO_TEST_PNG) || defined(GG_GAME_WEBAUDIO_TEST_WASM)
int main(int argc, char** argv) {
    try {
        sprite_world_test::check(argc == 2, "pass one named game webaudio vector");
        const std::string test = argv[1];
#if defined(GG_GAME_WEBAUDIO_TEST_PNG)
        if (test == "png_channel") webaudio_test::png_channel();
        else if (test == "png_rejects_audio") webaudio_test::png_rejects_audio();
        else throw std::runtime_error("unknown png vector");
#else
        if (test == "abi_dispatcher") webaudio_test::abi_dispatcher();
        else if (test == "abi_limits") webaudio_test::abi_limits();
        else throw std::runtime_error("unknown wasm vector");
#endif
        std::cout << test << " PASS" << std::endl;
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << std::endl;
        return 1;
    }
}

#else // GG_GAME_WEBAUDIO_TEST_PORT

// ABI 段落在 PORT 入口被跳过，外层 namespace webaudio_test 在这里先闭合，再为端口级用例重新打开。
} // namespace webaudio_test

#include "engine/port.hpp"

namespace webaudio_test {
using runtime::RuntimePort;
std::string new_id() {
    static unsigned serial = 500;
    return fid(++serial);
}

// 端口级：dispatcher 会话的可观察状态（audio_snapshot）与释放清理。
void port_session() {
    const Fixture fixture;
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    const Json artifact = {{"artifactId", fid(4500)}, {"kind", "runtime_bundle"},
        {"manifestHash", manifest_key}, {"contentHash", manifest_key}, {"bytes", std::to_string(raw.size())}};
    const auto epoch = new_id();
    std::vector<Json> outbox;
    RuntimePort port({epoch, profile, fixture.profile_hash, "webaudio-port-test", "wasm", true,
                      [] { return new_id(); }, [&](const Json& message) { outbox.push_back(message); }});
    const auto created = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
        {"method", "runtime.create"},
        {"params", {{"bundle", artifact}, {"seed", "1"}, {"profileId", profile}}}}.dump()));
    check(created.at("ok") == true, "port runtime.create accepted");
    const auto runtime = text(created.at("data").at("runtimeId"));
    // 推进装载，manifest-only 包也必须等待声卡能力回执才能进入 READY。
    Json describe = nullptr;
    for (unsigned round = 0; round < 32 && describe.is_null(); ++round) {
        (void)port.advance(16.0, 5);
        auto pending = std::exchange(outbox, {});
        for (const auto& message : pending) {
            if (message.at("method") == "host.describe") { describe = message; continue; }
            check(message.at("method") == "resource.read", "loader requests only");
            const auto reply = resource_reply(message, raw);
            check(port.accepts_completion(reply), "resource receipt bound to request");
            port.resource_complete(reply);
        }
    }
    check(!describe.is_null(), "session issued host.describe after load");
    const auto read = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
        {"method", "runtime.read"}, {"params", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
        {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}}}}.dump()));
    check(read.at("data").at("state") == "LOADING", "port waits for describe");
    // describe 回执走与 ABI 相同的 completes 通道。
    const Json describe_reply = envelope(describe, audio_describe_data("webaudio-port-test"));
    check(port.accepts_completion(describe_reply), "describe reply accepted");
    port.resource_complete(describe_reply);
    // audio.unlocked 事件改变 AudioVoices 状态：快照 unlocked 翻转，重放被拒。
    check(port.audio_snapshot(runtime).at("unlocked") == false, "locked before unlock");
    const Json unlocked = unlocked_event(1, epoch, runtime, "webaudio_f32", "audio_context_running");
    check(port.accepts_completion(unlocked), "unlocked event accepted");
    port.resource_complete(unlocked);
    const auto snapshot = port.audio_snapshot(runtime);
    check(snapshot.at("unlocked") == true && snapshot.at("voices") == Json::array(),
          "unlocked after event with empty voices");
    check(port.accepts_completion(unlocked) == false, "replayed event rejected");
    check(port.audio_generation(runtime) == 1, "generation stays stable across session");
    // 释放会话：dispose 发出 host.runtime.release。
    outbox.clear();
    const auto disposed = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
        {"method", "runtime.dispose"}, {"params", {{"runtimeId", runtime}}}}.dump()));
    check(disposed.at("ok") == true, "dispose accepted");
    check(!outbox.empty() && outbox.back().at("method") == "host.runtime.release" &&
              outbox.back().at("params") == Json::object(),
          "release notification sent");
}
// 两个入口共用真实 PCM。图用例关闭 playOnStart，音源只能从已绑定的 Graph1 指令触发。
void port_play(bool graph_play = false) {
    Fixture fixture("sources");
    if (graph_play) {
        fixture.add_graph(true);
        fixture.manifest["audio"]["sources"][0]["playOnStart"] = false;
        auto& components = fixture.manifest["scene"]["entities"][fid(4102)]["components"];
        components[fid(4104)]["data"]["playOnStart"] = false;
        components[fid(4105)] = {{"id", fid(4105)}, {"type", "graph.behavior"}, {"schemaVersion", 1},
            {"enabled", true}, {"data", {{"graphId", fid(4110)},
                {"graphIRHash", fixture.manifest["graphs"][0]["graphIRHash"]}, {"defaultEntry", "onTick"},
                {"inputControllerId", nullptr}, {"initialVariables", Json::object()}}}};
    }
    const auto raw = fixture.manifest.dump();
    const auto manifest_key = hash(raw);
    std::uint64_t total = raw.size();
    for (const auto& [key, bytes] : fixture.blocks) total += bytes.size();
    const Json artifact = {{"artifactId", fid(4600)}, {"kind", "runtime_bundle"},
        {"manifestHash", manifest_key}, {"contentHash", manifest_key}, {"bytes", std::to_string(total)}};
    const auto epoch = new_id();
    std::vector<Json> outbox;
    RuntimePort port({epoch, profile, fixture.profile_hash, "webaudio-port-play", "wasm", true,
                      [] { return new_id(); }, [&](const Json& message) { outbox.push_back(message); }});
    const auto created = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
        {"method", "runtime.create"},
        {"params", {{"bundle", artifact}, {"seed", "1"}, {"profileId", profile}}}}.dump()));
    check(created.at("ok") == true, "play runtime.create accepted");
    const auto runtime = text(created.at("data").at("runtimeId"));
    unsigned loads = 0, starts = 0;
    // 先推进装载与音频握手（资源、describe、缓冲装载），READY 后再开始运行。
    for (unsigned round = 0; round < 48; ++round) {
        (void)port.advance(16.0, 5);
        for (const auto& message : std::exchange(outbox, {})) {
            const auto method = text(message.at("method"));
            Json reply;
            if (method == "resource.read") {
                const auto key = text(message.at("params").at("hash"));
                reply = resource_reply(message, key == manifest_key ? raw : fixture.blocks.at(key));
            } else if (method == "host.describe") reply = envelope(message, audio_describe_data("webaudio-port-play"));
            else if (method == "audio.buffer.load") {
                const auto key = text(message.at("params").at("bufferKey"));
                check(message.at("params") == Json{{"artifactId", artifact.at("artifactId")}, {"bufferKey", key}},
                      "load request matches frozen Host IO");
                ++loads;
                reply = envelope(message, {{"bufferKey", key}, {"state", "ready"}, {"backend", "webaudio_f32"},
                    {"timingClass", "sample_scheduled"}});
            } else throw std::runtime_error("unexpected request while loading: " + method);
            check(port.accepts_completion(reply), "load reply accepted: " + method);
            port.resource_complete(reply);
        }
        const auto read = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
            {"method", "runtime.read"}, {"params", {{"runtimeId", runtime}, {"afterEntityId", nullptr},
            {"readSnapshotTick", nullptr}, {"limit", 100}, {"readFrameId", nullptr}}}}.dump()));
        if (read.at("data").at("state") == "READY") break;
        if (round == 47) throw std::runtime_error("play runtime never READY: " + read.dump());
    }
    const auto started = parse(port.submit(Json{{"protocolVersion", "1.1"}, {"requestId", new_id()},
        {"method", "runtime.start"}, {"params", {{"runtimeId", runtime}}}}.dump()));
    check(started.at("ok") == true, "play runtime.start accepted: " + started.dump());
    for (unsigned round = 0; round < 48 && starts == 0; ++round) {
        (void)port.advance(16.0, 5);
        for (const auto& message : std::exchange(outbox, {})) {
            const auto method = text(message.at("method"));
            Json reply;
            if (method == "resource.read") {
                const auto key = text(message.at("params").at("hash"));
                reply = resource_reply(message, key == manifest_key ? raw : fixture.blocks.at(key));
            } else if (method == "host.describe") reply = envelope(message, audio_describe_data("webaudio-port-play"));
            else if (method == "audio.buffer.load") {
                const auto key = text(message.at("params").at("bufferKey"));
                ++loads;
                reply = envelope(message, {{"bufferKey", key}, {"state", "ready"}, {"backend", "webaudio_f32"},
                    {"timingClass", "sample_scheduled"}});
            } else if (method == "audio.voice.start") {
                ++starts;
                reply = envelope(message, {{"voiceId", text(message.at("params").at("voiceId"))},
                    {"state", "scheduled"}, {"evidence", "web_audio_scheduled"}, {"backend", "webaudio_f32"},
                    {"when", 0.0}, {"contextTime", 0.0}});
            } else if (method == "audio.voice.pause" || method == "audio.voice.resume" || method == "audio.voice.stop") {
                reply = envelope(message, Json::object());
            } else if (method == "audio.buffer.load") {
                reply = envelope(message, {{"bufferKey", text(message.at("params").at("bufferKey"))},
                    {"state", "already_ready"}, {"backend", "webaudio_f32"}, {"timingClass", "sample_scheduled"}});
            } else throw std::runtime_error("unexpected host request: " + method);
            check(port.accepts_completion(reply), "play reply accepted: " + method);
            port.resource_complete(reply);
        }
    }
    check(loads >= 1, "at least one audio.buffer.load for the single declared buffer");
    check(starts == 1, graph_play ? "Graph1 AUDIO_PLAY issues one host request" :
        "successful ticks issue exactly one audio.voice.start for playOnStart");
    const auto snapshot = port.audio_snapshot(runtime);
    check(snapshot.at("voices").size() == 1, "one active voice after scheduled start");
}
} // namespace webaudio_test

// 与 CTest 登记一致：按名选向量运行，失败只归属对应的测试项。
int main(int argc, char** argv) {
    try {
        sprite_world_test::check(argc == 2, "pass one named game webaudio vector");
        const std::string test = argv[1];
        if (test == "catalog_capabilities") webaudio_test::catalog_capabilities();
        else if (test == "port_session") webaudio_test::port_session();
        else if (test == "port_play") webaudio_test::port_play();
        else if (test == "port_graph_play") webaudio_test::port_play(true);
        else throw std::runtime_error("unknown port vector");
        std::cout << test << " PASS" << std::endl;
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << std::endl;
        return 1;
    }
}
#endif
