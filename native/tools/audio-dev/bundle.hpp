// 开发驱动的最小音频包：一个音源实体加主摄像机，可选挂行为图并声明包层能力。
// 只供开发驱动与音频档测试共用，不是正式编译路由。
#pragma once
#include "engine/audio_wav.hpp"
#include "engine/catalog.hpp"
#include <string>
#include <string_view>
#include <vector>

namespace gg::audio_dev {
inline constexpr auto profile = "gg-native-audio-pcm-dev-1";
inline constexpr auto registry = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
constexpr auto entity_id = "81100000-0000-4000-8000-0000000000b1";
constexpr auto camera_id = "81100000-0000-4000-8000-0000000000b2";
constexpr auto source_id = "81100000-0000-4000-8000-0000000000b3";
constexpr auto scene_id = "81100000-0000-4000-8000-0000000000b4";
constexpr auto plane_id = "81100000-0000-4000-8000-0000000000b5";

/// 挂在音源实体上的一条已编译行为图。
struct Graph {
    std::string document, version, ir_hash, execution_hash, entry, component_id;
    Json ir;
};

inline Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

inline Json build_bundle(const runtime::WavCook& cook, const runtime::WavCookSource& source, std::string_view wav, bool loop,
                         const std::string& build, const std::string& profile_hash, const std::vector<Graph>& graphs,
                         Json required_capabilities) {
    Json blocks = Json::array();
    blocks.push_back({{"hash", source.blob_hash}, {"bytes", std::to_string(wav.size())},
        {"mediaType", "audio/wav"}, {"purpose", "asset"}});
    for (const auto& chunk : cook.descriptor.at("once").at("chunks"))
        blocks.push_back({{"hash", chunk.at("block").at("hash")}, {"bytes", chunk.at("block").at("bytes")},
            {"mediaType", "application/octet-stream"}, {"purpose", "audio_pcm"}});
    Json stored = {{source.blob_hash, std::string(wav)}};
    // PCM 块按描述符的帧区间切出，和运行时绑定时的读回口径一致。
    const auto bytes_per_frame = std::uint64_t{cook.pcm.channels} * 4;
    for (const auto& chunk : cook.descriptor.at("once").at("chunks")) {
        const auto first = std::stoull(chunk.at("firstFrame").get<std::string>()) * bytes_per_frame;
        const auto count = std::stoull(chunk.at("block").at("bytes").get<std::string>());
        stored[chunk.at("block").at("hash").get<std::string>()] =
            cook.pcm.pcm.substr(static_cast<std::size_t>(first), static_cast<std::size_t>(count));
    }
    Json graph_rows = Json::array();
    Json components = Json::object();
    components[camera_id] = {{"id", camera_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "camera2d"},
        {"data", {{"followEntity", nullptr}, {"main", true}, {"projection", "orthographic"},
                  {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}}}};
    components[source_id] = {{"id", source_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "audio.source"},
        {"data", {{"clip", {{"kind", "asset"}, {"id", source.asset_id}, {"type", "audio"}, {"scopeDocumentId", nullptr}}},
                  {"bus", "master"}, {"volume", 0.8}, {"loop", loop}, {"playOnStart", true}, {"spatial", false}}}};
    for (const auto& graph : graphs) {
        blocks.push_back({{"hash", graph.ir_hash}, {"bytes", std::to_string(graph.ir.dump().size())},
            {"mediaType", "application/vnd.gamegen.ir+json"}, {"purpose", "graph_ir"}});
        stored[graph.ir_hash] = graph.ir.dump();
        graph_rows.push_back({{"documentId", graph.document}, {"sourceVersion", graph.version}, {"graphIRHash", graph.ir_hash},
            {"irExecutionHash", graph.execution_hash}, {"irVersion", 1}, {"irRevision", 2}, {"sourceSchemaVersion", 1}});
        components[graph.component_id] = {{"id", graph.component_id}, {"schemaVersion", 1}, {"enabled", true},
            {"type", "graph.behavior"}, {"data", {{"graphId", graph.document}, {"graphIRHash", graph.ir_hash},
                {"defaultEntry", graph.entry}, {"inputControllerId", nullptr}, {"initialVariables", Json::object()}}}};
    }
    Json entities = Json::object();
    entities[entity_id] = {{"parentId", nullptr}, {"scheduleOrdinal", 0},
        {"transform", {{"x", 0}, {"y", 0}, {"rotationRadians", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"planeId", plane_id}, {"heightOffset", 0}, {"vertical", {{"min", 0}, {"max", 0}}},
                    {"visualOffset", xy(0, 0)}}},
        {"components", components}};
    Json pairs = Json::array();
    for (unsigned a = 0; a < 32; ++a) for (unsigned b = a; b < 32; ++b) pairs.push_back(std::to_string(a) + ":" + std::to_string(b));
    Json buffers = Json::array({{{"bufferKey", cook.buffer_key}, {"descriptor", cook.descriptor}}});
    Json sources = Json::array({{{"entityId", entity_id}, {"componentId", source_id}, {"bufferKey", cook.buffer_key},
        {"busId", "master"}, {"volume", 0.8}, {"loop", loop}, {"playOnStart", true}, {"spatial", false},
        {"nativeTransport", nullptr}}});
    Json assets = Json::array({{{"assetId", source.asset_id}, {"assetVersionId", source.version_id},
        {"sourceBlobHash", source.blob_hash}, {"sourceMetadataHash", source.metadata_hash},
        {"cookProfileId", "gg-audio-pcm-1"}, {"blockHash", source.blob_hash}, {"mediaType", "audio/wav"},
        {"bytes", std::to_string(wav.size())}}});
    Json manifest = {
        {"bundleFormat", "gg-runtime-bundle-1.2"}, {"capabilitySet", "scene2-media-physics-1"},
        {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", build},
        {"catalogHash", contracts::graph_nodes_hash()}, {"schemaCatalogHash", registry}, {"runtimeProfileId", profile},
        {"runtimeProfileHash", profile_hash}, {"fixedStepHz", 60}, {"unitsPerMeter", 100}, {"entrySceneId", scene_id},
        {"inputPolicy", "gg-action-state-1"}, {"requiredCapabilities", std::move(required_capabilities)},
        {"graphs", graph_rows}, {"blocks", blocks}, {"assets", assets}, {"inputMaps", Json::object()},
        {"scene", {{"documentId", scene_id}, {"planes", {{plane_id, {{"name", "Ground"}, {"baseHeight", 0}}}}},
                  {"entities", entities}, {"activeCamera", {{"entityId", entity_id}, {"componentId", camera_id}}}}},
        {"render", {{"profileId", "gg-webgl1-quad80-1"}, {"clearColor", "#000000ff"},
                    {"textures", Json::array()}, {"bindings", Json::array()}}},
        {"audio", {{"profileId", "gg-audio-io-1"}, {"buffers", buffers}, {"sources", sources}, {"buses", Json::array()},
                   {"masterBusId", "master"}, {"listenerEntityId", nullptr}}},
        {"physics", {{"profileId", "gg-box2d-3.1.1-scalar-1"},
                     {"gravityAuthorUnitsPerSecondSquared", xy(0, 9.80665 * 100)}, {"substeps", 4},
                     {"maxLinearSpeedMetersPerSecond", 200}, {"heightPolicy", "interval_intersection_closed"},
                     {"categoryPairs", pairs}, {"materials", Json::array()}, {"contactEnterDistanceMeters", 0.005},
                     {"contactExitDistanceMeters", 0.01}, {"maxBodies", 10000}, {"maxShapes", 40000}, {"maxPairs", 8192}}},
    };
    return {{"manifest", manifest}, {"blocks", stored}};
}
}
