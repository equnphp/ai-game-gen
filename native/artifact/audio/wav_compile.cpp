// 场景降低（摄像机、输入、行为图）与 sprite_png 路由保持同一口径；音源按快照资产绑定并烹饪。
#include "artifact/audio/wav_compile.hpp"
#include "core/document/document.hpp"
#include "engine/audio_pcm.hpp"
#include "engine/resource.hpp"
#include "engine/catalog.hpp"
#include "engine/graph.hpp"
#include "engine/runner.hpp"

#include <numbers>

namespace gg::artifact::audio_wav {
namespace {
constexpr auto max_block_bytes = 256ULL * 1024 * 1024;
constexpr auto audio_limit = 64ULL * 1024 * 1024;

struct Builder {
    SnapshotReadPort& source;
    const Binding& binding;
    const Cook& cook;
    const std::function<void()>& checkpoint;
    Output out;
    std::map<std::string, std::set<std::string>> roles;
    std::map<std::string, Json> graphs;
    // 已烹饪的资产到缓冲键的对应；同一资产被多个音源引用时只烹饪一次。
    std::map<std::string, std::string> bound;
    // 全部行为图经逐块校验推导出的能力并集。
    std::set<std::string> capabilities;
    std::uint64_t block_bytes = 0;

    const Document& document(const std::string& id, const char* kind, int version, const char* role) {
        checkpoint();
        auto item = source.state().documents.find(id);
        require(item != source.state().documents.end(), "SNAPSHOT_REFERENCE_MISSING");
        const auto& doc = item->second;
        require(doc.kind == kind && doc.schema == version, "UNSUPPORTED_SCHEMA");
        if (roles[id].empty()) (void)source.document_bytes(id);
        roles[id].insert(role);
        return doc;
    }

    // 每块按实际字节重新摘要；重复出现的块必须同字节同用途。
    void insert(const std::string& key, std::string raw, const char* type, const char* purpose) {
        require(hash(raw) == key, "HASH_MISMATCH");
        auto& declarations = out.bundle.manifest["blocks"];
        if (auto existing = out.bundle.blocks.find(key); existing != out.bundle.blocks.end()) {
            require(existing->second == raw, "HASH_MISMATCH");
            for (const auto& row : declarations)
                if (row.at("hash") == key) require(row.at("purpose") == purpose && row.at("mediaType") == type, "BLOCK_ROLE_MISMATCH");
            return;
        }
        require(raw.size() <= max_block_bytes - block_bytes, "BUILD_MEMORY_LIMIT");
        block_bytes += raw.size();
        declarations.push_back({{"hash", key}, {"bytes", std::to_string(raw.size())}, {"mediaType", type}, {"purpose", purpose}});
        out.bundle.blocks.emplace(key, std::move(raw));
    }

    // 音源绑定：读资产版本、元数据原字节与整段 WAV，烹饪后核对预像、键与块，再登记。
    void audio(Json& component, const std::string& entity, const std::string& component_id);
    Json input_for(const Json& entity, std::string& controller, std::map<std::string, std::string>& actions);
    void behavior(Json& component, const std::string& controller, const std::map<std::string, std::string>& actions,
                  unsigned fixed_hz);
};

void Builder::audio(Json& component, const std::string& entity, const std::string& component_id) {
    require(component.at("schemaVersion") == 1, "UNSUPPORTED_SCHEMA");
    auto& data = component["data"];
    // 首变体只接受非空间声、引用本工程资产的整段音源。
    require(data.at("spatial") == false && data.at("clip").at("kind") == "asset" && data.at("clip").at("type") == "audio"
        && data.at("clip").at("scopeDocumentId").is_null(), "AUDIO_CLIP_UNSUPPORTED");
    const auto id = text(data.at("clip").at("id"));
    const auto& assets = source.state().asset_versions;
    require(assets.contains(id), "SNAPSHOT_REFERENCE_MISSING");
    const auto& asset = assets.at(id);
    require(asset.media_type == "audio/wav" && asset.bytes > 0 && asset.bytes <= audio_limit, "AUDIO_ASSET_SOURCE_MISMATCH");
    if (!bound.contains(id)) {
        checkpoint();
        // 元数据原字节由端口按资产版本核对摘要；缓存与 cookKey 使用同一个 metadataHash。
        auto metadata = source.asset_metadata_bytes(id);
        std::string wav;
        while (wav.size() < asset.bytes) {
            checkpoint();
            // 非终点空块或超读都不能交给 cooker。
            auto chunk = source.read_blob(asset.content_hash, wav.size(), 1048576);
            require(!chunk.empty() && chunk.size() <= asset.bytes - wav.size(), "SNAPSHOT_CORRUPT");
            wav += chunk;
        }
        require(wav.size() == asset.bytes && hash(wav) == asset.content_hash, "HASH_MISMATCH");
        const runtime::WavCookSource origin{id, asset.version, asset.content_hash, asset.metadata_hash, metadata, asset.bytes};
        auto cooked = cook(binding.cooker_build, binding.profile_hash, origin, wav);
        checkpoint();
        const auto descriptor = cooked.descriptor;
        const auto preimage = parse(cooked.preimage);
        // 从原闭包重建预像，逐一核对资产、配方、档位与返回的键。
        require(preimage.dump() == cooked.preimage
            && descriptor.at("descriptorVersion") == "gg-audio-pcm-1" && hash(cooked.preimage) == cooked.cook_key
            && descriptor.at("cookKey") == cooked.cook_key && cooked.buffer_key == hash(descriptor.dump())
            && preimage.at("recipeVersion") == "gg-audio-pcm-1" && preimage.at("cookerBuild") == binding.cooker_build
            && preimage.at("profileHash") == binding.profile_hash && preimage.at("sourceVersion") == asset.version
            && preimage.at("sourceHash") == asset.content_hash && preimage.at("metadataHash") == asset.metadata_hash
            && preimage.at("dependencyHashes") == Json::array()
            && preimage.at("options").at("variant") == "whole-wav-f32le-resident-1"
            && preimage.at("options").at("sourceAssetId") == id
            && preimage.at("options").at("importSettings")
                == runtime::project_import_settings(parse(metadata).at("importSettings")),
            "COOK_BINDING_MISMATCH");
        require(descriptor.at("sourceAssetId") == id && descriptor.at("sourceAssetVersionId") == asset.version
            && descriptor.at("sourceBlobHash") == asset.content_hash && descriptor.at("sourceMetadataHash") == asset.metadata_hash
            && descriptor.at("clipDocumentId").is_null() && descriptor.at("intro").is_null() && descriptor.at("loop").is_null()
            && descriptor.at("stream") == false, "COOK_SOURCE_MISMATCH");
        const auto bytes_per_frame = std::uint64_t{cooked.pcm.channels} * 4;
        require(runtime::runtime_u64(descriptor.at("once").at("frames")) == cooked.pcm.frames, "COOK_BLOCK_MISMATCH");
        std::uint64_t offset = 0;
        for (const auto& chunk : descriptor.at("once").at("chunks")) {
            const auto bytes = runtime::runtime_u64(chunk.at("block").at("bytes"));
            require(bytes_per_frame > 0 && bytes <= cooked.pcm.pcm.size() - offset
                && runtime::runtime_u64(chunk.at("firstFrame")) == offset / bytes_per_frame
                && bytes % bytes_per_frame == 0 && chunk.at("frameCount").is_number_unsigned()
                && chunk.at("frameCount").get<std::uint64_t>() == bytes / bytes_per_frame, "COOK_BLOCK_MISMATCH");
            insert(text(chunk.at("block").at("hash")),
                cooked.pcm.pcm.substr(static_cast<std::size_t>(offset), static_cast<std::size_t>(bytes)),
                "application/octet-stream", "audio_pcm");
            offset += bytes;
        }
        require(offset == cooked.pcm.pcm.size(), "COOK_BLOCK_MISMATCH");
        // 原始 WAV 是 purpose=asset；派生 PCM 是 purpose=audio_pcm。
        insert(asset.content_hash, std::move(wav), "audio/wav", "asset");
        // 读回核对：由已登记块重建预像与键，并核对来源身份、块次序、长度与摘要。
        const auto* registered = &out.bundle.blocks;
        runtime::verify_whole_cook(descriptor, origin, binding.cooker_build, binding.profile_hash,
            [&](const std::string& key) {
                const auto found = registered->find(key);
                require(found != registered->end(), "AUDIO_RESOURCE_MISSING");
                return found->second;
            });
        auto& manifest = out.bundle.manifest;
        manifest["assets"].push_back({{"assetId", id}, {"assetVersionId", asset.version},
            {"sourceBlobHash", asset.content_hash}, {"sourceMetadataHash", asset.metadata_hash},
            {"cookProfileId", "gg-audio-pcm-1"}, {"blockHash", asset.content_hash},
            {"mediaType", asset.media_type}, {"bytes", std::to_string(asset.bytes)}});
        manifest["audio"]["buffers"].push_back({{"bufferKey", cooked.buffer_key}, {"descriptor", descriptor}});
        out.source_closure["assets"].push_back({{"source", {{"assetId", id}, {"assetVersionId", asset.version},
            {"sourceHash", asset.content_hash}, {"sourceBytes", std::to_string(asset.bytes)},
            {"metadataHash", asset.metadata_hash}, {"mediaType", asset.media_type}}},
            {"bufferKey", cooked.buffer_key}, {"cookKey", cooked.cook_key},
            {"pcmSha256", hash(cooked.pcm.pcm)}, {"pcmBytes", std::to_string(cooked.pcm.pcm.size())}});
        bound.emplace(id, cooked.buffer_key);
    }
    out.bundle.manifest["audio"]["sources"].push_back({{"entityId", entity}, {"componentId", component_id},
        {"bufferKey", bound.at(id)}, {"busId", data.at("bus")}, {"volume", data.at("volume")}, {"loop", data.at("loop")},
        {"playOnStart", data.at("playOnStart")}, {"spatial", data.at("spatial")}, {"nativeTransport", nullptr}});
}

Json Builder::input_for(const Json& entity, std::string& controller, std::map<std::string, std::string>& actions) {
    auto result = Json::object();
    for (const auto& [id, component] : entity.at("components").items()) {
        if (component.at("type") != "input.controller") continue;
        require(controller.empty(), "BUNDLE_DUPLICATE_COMPONENT");
        controller = id;
        const auto& input = document(text(component.at("data").at("map").at("id")), "input.map", 1, "input_map");
        auto lowered = input.body.at("actions");
        for (auto& [action_id, action] : lowered.items()) {
            for (const auto& binding : action.at("bindings"))
                require(binding.at("device") == "keyboard", "H5_INPUT_DEVICE_UNSUPPORTED");
            const auto family = runtime::action_family(action);
            require(family == runtime::InputFamily::axis || family == runtime::InputFamily::button, "H5_INPUT_DEVICE_UNSUPPORTED");
            action["family"] = family == runtime::InputFamily::axis ? "axis" : "button";
            actions.emplace(action_id, text(action.at("valueType")));
        }
        out.bundle.manifest["inputMaps"][input.id] = {{"actions", lowered}};
        result[id] = component;
    }
    return result;
}

void Builder::behavior(Json& component, const std::string& controller,
                       const std::map<std::string, std::string>& actions, unsigned fixed_hz) {
    const auto& data = component.at("data");
    const auto& graph = document(text(data.at("graph").at("id")), "graph", 1, "behavior_graph");
    auto program = compiler::compile_graph({graph.id, graph.version, graph.schema, graph.body},
        {binding.profile_id, compiler_build, fixed_hz, actions});
    insert(program.ir_hash, program.ir.dump(), "application/vnd.gamegen.ir+json", "graph_ir");
    auto row = Json{{"documentId", graph.id}, {"sourceVersion", graph.version}, {"graphIRHash", program.ir_hash},
        {"irExecutionHash", program.execution_hash}, {"irVersion", 1}, {"irRevision", 2}, {"sourceSchemaVersion", 1}};
    const auto [it, first] = graphs.emplace(graph.id, row);
    require(first || it->second == row, "INPUT_CONTEXT_MISMATCH");
    // 包层能力取逐块校验的实际结果：含 AUDIO_PLAY 的图在这里派生 audio.source.play.v1。
    const auto verified = runtime::verify_ir(program.ir, binding.profile_id);
    capabilities.insert(verified.required_capabilities().begin(), verified.required_capabilities().end());
    component["data"] = {{"graphId", graph.id}, {"graphIRHash", program.ir_hash}, {"defaultEntry", data.at("entry")},
        {"inputControllerId", controller.empty() ? Json(nullptr) : Json(controller)},
        {"initialVariables", data.at("initialVariables")}};
}
}

Output compile_snapshot(SnapshotReadPort& source, const std::string& settings_id, const std::string& scene_id,
                        const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint) {
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    // H5 只接受作者注册表 E，H1 是 Graph1 节点目录。原生开发档另接受受控历史 A。
    const auto& registry = source.reference().at("schemaCatalogHash");
    const bool native = binding.profile_id == native_profile, h5 = binding.profile_id == h5_profile;
    require(native || h5, "BUNDLE_PROFILE_MISMATCH");
    require(registry == registry_hash(ModelRegistry::public_offline)
            || (native && registry == "sha256:4f092310d60ece922e68d4d52c62160d74088fa0dbd9e78803bbfc921f386e79"),
        "SNAPSHOT_CATALOG_UNSUPPORTED");
    require(content_hash(binding.profile_hash) && content_hash(binding.cooker_build), "COOK_BINDING_MISMATCH");
    Builder b{source, binding, cook, checkpoint, {}, {}, {}, {}};
    const auto& settings = b.document(settings_id, "project.settings", 2, "settings");
    require(settings.body.at("entryGraphs").empty(), "CAPABILITY_NOT_IMPLEMENTED");
    const auto& scene = b.document(scene_id, "scene", 2, "entry_scene");
    const auto hz = settings.body.at("fixedStepHz").get<unsigned>();
    auto& m = b.out.bundle.manifest;
    m = {{"bundleFormat", "gg-runtime-bundle-1.2"}, {"capabilitySet", "scene2-media-physics-1"},
        {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", compiler_build},
        {"catalogHash", contracts::graph_nodes_hash()}, {"schemaCatalogHash", registry},
        {"runtimeProfileId", binding.profile_id}, {"runtimeProfileHash", binding.profile_hash}, {"fixedStepHz", hz},
        {"unitsPerMeter", settings.body.at("unitsPerMeter")}, {"entrySceneId", scene.id}, {"inputPolicy", "gg-action-state-1"},
        {"requiredCapabilities", Json::array({"audio.io.v1"})},
        {"graphs", Json::array()}, {"blocks", Json::array()}, {"assets", Json::array()}, {"inputMaps", Json::object()},
        {"scene", {{"documentId", scene.id}, {"planes", scene.body.at("planes")}, {"entities", Json::object()},
                   {"activeCamera", nullptr}}},
        {"render", {{"profileId", "gg-webgl1-quad80-1"}, {"clearColor", "#000000ff"},
            {"textures", Json::array()}, {"bindings", Json::array()}}},
        {"audio", {{"profileId", "gg-audio-io-1"}, {"buffers", Json::array()}, {"sources", Json::array()},
            {"buses", Json::array()}, {"masterBusId", "master"}, {"listenerEntityId", nullptr}}},
        {"physics", {{"profileId", "gg-box2d-3.1.1-scalar-1"}, {"gravityAuthorUnitsPerSecondSquared", {{"x", 0}, {"y", 0}}},
            {"substeps", 4}, {"maxLinearSpeedMetersPerSecond", 200}, {"heightPolicy", "interval_intersection_closed"},
            {"categoryPairs", Json::array()}, {"materials", Json::array()}, {"contactEnterDistanceMeters", 0.005},
            {"contactExitDistanceMeters", 0.01}, {"maxBodies", 10000}, {"maxShapes", 40000}, {"maxPairs", 8192}}}};
    b.out.source_closure = {{"format", "gg-audio-fixed-source/1"}, {"snapshot", source.reference()},
        {"settingsId", settings_id}, {"entrySceneId", scene.id},
        {"route", "whole-wav-f32le-resident-1"}, {"assets", Json::array()}, {"documents", Json::array()}};
    unsigned ordinal = 0;
    for (const auto& [entity, original] : scene.body.at("entities").items()) {
        checkpoint();
        auto transform = original.at("transform");
        transform["rotationRadians"] = transform.at("rotation").get<double>() * (std::numbers::pi / 180.0);
        transform.erase("rotation");
        std::string controller;
        std::map<std::string, std::string> actions;
        auto components = b.input_for(original, controller, actions);
        for (const auto& [id, component] : original.at("components").items()) {
            const auto type = text(component.at("type"));
            if (type == "input.controller" || component.at("enabled") == false) continue;
            auto runtime_component = component;
            if (type == "camera2d") {
                if (runtime_component.at("data").at("main") == true) {
                    require(m["scene"]["activeCamera"].is_null(), "CAMERA_MAIN_AMBIGUOUS");
                    m["scene"]["activeCamera"] = {{"entityId", entity}, {"componentId", id}};
                }
            } else if (type == "audio.source") b.audio(runtime_component, entity, id);
            else if (type == "graph.behavior") b.behavior(runtime_component, controller, actions, hz);
            else throw Error("AUDIO_COMPONENT_UNSUPPORTED");
            components[id] = std::move(runtime_component);
        }
        m["scene"]["entities"][entity] = {{"parentId", original.at("parentId")}, {"scheduleOrdinal", ordinal++},
            {"transform", transform}, {"spatial", original.at("spatial")}, {"components", components}};
    }
    require(!m["scene"]["activeCamera"].is_null(), "CAMERA_MAIN_MISSING");
    for (const auto& [id, row] : b.graphs) m["graphs"].push_back(row);
    // 全部行为图编译并逐块校验后，再写入包层能力集合。
    m["requiredCapabilities"] = required_capabilities(b.capabilities, binding.profile_id == h5_profile);
    for (const auto& [id, roles] : b.roles) {
        const auto& doc = source.state().documents.at(id);
        b.out.source_closure["documents"].push_back({{"documentId", id}, {"kind", doc.kind},
            {"schemaVersion", doc.schema}, {"versionId", doc.version}, {"contentHash", doc.content_hash}, {"roles", roles}});
    }
    require(m.dump().size() <= 8388608, "LIMIT_EXCEEDED");
    // 音频段按运行时同一口径绑定一次，确认资产、缓冲、音源与块互相一致。
    const auto* registered = &b.out.bundle.blocks;
    (void)runtime::bind_audio_pcm(m,
        [&](const std::string& key, std::uint64_t offset, std::size_t maximum) {
            const auto found = registered->find(key);
            require(found != registered->end(), "AUDIO_RESOURCE_MISSING");
            require(offset <= found->second.size(), "AUDIO_RESOURCE_LENGTH_MISMATCH");
            const auto count = static_cast<std::size_t>(std::min<std::uint64_t>(maximum, found->second.size() - offset));
            return found->second.substr(static_cast<std::size_t>(offset), count);
        }, audio_limit);
    checkpoint();
    runtime::WorldRunner linked(random_uuid(), m, b.out.bundle.blocks, binding.profile_id, binding.profile_hash);
    return std::move(b.out);
}

namespace {
// 预检只看快照里已冻结的行与图结构，不读 blob、不烹饪；每个组件单独捕获错误以形成有界诊断。
void survey_diagnostic(Json& list, const std::string& code, const std::string& document, const std::string& path) {
    require(list.size() < 4096, "LIMIT_EXCEEDED");
    list.push_back({{"code", code}, {"severity", "error"}, {"documentId", document}, {"path", path.empty() ? Json(nullptr) : Json(path)},
        {"sourceIds", Json::array()}, {"messageKey", "artifact." + code}, {"args", Json::object()}});
}
std::map<std::string, std::string> survey_actions(SnapshotReadPort& source, const Json& entity, Survey& out) {
    std::map<std::string, std::string> actions;
    for (const auto& [id, component] : entity.at("components").items())
        if (component.at("type") == "input.controller") {
            const auto map_id = text(component.at("data").at("map").at("id"));
            const auto found = source.state().documents.find(map_id);
            if (found == source.state().documents.end()) continue;
            out.roles[map_id].insert("input_map");
            for (auto item = found->second.body.at("actions").begin(); item != found->second.body.at("actions").end(); ++item)
                actions.emplace(item.key(), text(item.value().at("valueType")));
        }
    return actions;
}
}

Survey survey_snapshot(SnapshotReadPort& source, const std::string& settings_id, const std::string& scene_id,
                        const Binding& binding, const std::function<void()>& checkpoint) {
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    require(binding.profile_id == native_profile || binding.profile_id == h5_profile, "BUNDLE_PROFILE_MISMATCH");
    require(content_hash(binding.profile_hash) && content_hash(binding.cooker_build), "COOK_BINDING_MISMATCH");
    const auto& state = source.state();
    const auto registry = registry_from_hash(text(source.reference().at("schemaCatalogHash")));
    Survey out;
    const auto& settings = state.documents.at(settings_id);
    const auto& scene = state.documents.at(scene_id);
    require(settings.kind == "project.settings" && settings.schema == 2 && scene.kind == "scene" && scene.schema == 2,
        "UNSUPPORTED_SCHEMA");
    out.roles[settings_id].insert("settings");
    out.roles[scene_id].insert("entry_scene");
    // 整体状态先按最终候选验证；失败只记一条诊断，让其余问题一并可见。
    if (registry) {
        try { validate_state(state, settings_id, *registry); }
        catch (const Error& error) { survey_diagnostic(out.diagnostics, error.code, scene_id, ""); }
    } else survey_diagnostic(out.diagnostics, "SNAPSHOT_CATALOG_UNSUPPORTED", scene_id, "");
    if (!settings.body.at("entryGraphs").empty()) survey_diagnostic(out.diagnostics, "CAPABILITY_NOT_IMPLEMENTED", settings_id, "/entryGraphs");
    std::size_t main = 0, sources = 0;
    std::map<std::string, Json> asset_rows;
    for (const auto& [entity_id, entity] : scene.body.at("entities").items()) {
        checkpoint();
        const auto actions = survey_actions(source, entity, out);
        const auto base = "/entities/" + entity_id + "/components/";
        for (const auto& [id, component] : entity.at("components").items()) {
            const auto type = text(component.at("type"));
            const auto& data = component.at("data");
            const bool enabled = component.at("enabled").get<bool>();
            if (type == "camera2d") { if (enabled && data.at("main").get<bool>()) ++main; continue; }
            if (type == "input.controller") continue;
            // 禁用且没有运行时激活 API 的组件不进入运行闭包，也不构成诊断。
            if (!enabled) continue;
            try {
                if (type == "audio.source") {
                    require(component.at("schemaVersion") == 1, "UNSUPPORTED_SCHEMA");
                    require(data.at("spatial") == false && data.at("clip").at("kind") == "asset"
                        && data.at("clip").at("type") == "audio" && data.at("clip").at("scopeDocumentId").is_null(), "AUDIO_CLIP_UNSUPPORTED");
                    const auto asset_id = text(data.at("clip").at("id"));
                    require(state.asset_versions.contains(asset_id), "SNAPSHOT_REFERENCE_MISSING");
                    const auto& asset = state.asset_versions.at(asset_id);
                    require(asset.media_type == "audio/wav" && asset.bytes > 0 && asset.bytes <= audio_limit, "AUDIO_ASSET_SOURCE_MISMATCH");
                    asset_rows.try_emplace(asset_id, Json{{"assetId", asset_id}, {"assetVersionId", asset.version},
                        {"sourceHash", asset.content_hash}, {"sourceBytes", std::to_string(asset.bytes)},
                        {"metadataHash", asset.metadata_hash}, {"mediaType", asset.media_type}});
                    ++sources;
                } else if (type == "graph.behavior") {
                    const auto graph_id = text(data.at("graph").at("id"));
                    require(state.documents.contains(graph_id), "SNAPSHOT_REFERENCE_MISSING");
                    const auto& graph = state.documents.at(graph_id);
                    require(graph.kind == "graph" && graph.schema == 1, "UNSUPPORTED_SCHEMA");
                    (void)compiler::analyze_graph({graph.id, graph.version, graph.schema, graph.body}, true);
                    out.roles[graph_id].insert("behavior_graph");
                    for (const auto& node : graph.body.at("nodes")) {
                        const auto node_type = text(node.at("type"));
                        if (node_type == "input.read" || node_type == "event.input") {
                            const auto action = text(node.at("parameters").at("action").at("value"));
                            require(actions.contains(action) && actions.at(action) == "vec2", "INPUT_CONTEXT_MISSING");
                        }
                    }
                } else survey_diagnostic(out.diagnostics, "H5_COMPONENT_UNSUPPORTED", scene_id, base + id);
            } catch (const Error& error) { survey_diagnostic(out.diagnostics, error.code, scene_id, base + id); }
        }
    }
    // 输入绑定只接受键盘；与编译期 input_for 的拒绝口径一致。
    for (const auto& [map_id, roles] : out.roles) {
        if (!roles.contains("input_map")) continue;
        const auto& bindings_doc = state.documents.at(map_id);
        for (const auto& [action_id, action] : bindings_doc.body.at("actions").items()) {
            const auto& bindings = action.at("bindings");
            for (std::size_t i = 0; i < bindings.size(); ++i)
                if (bindings.at(i).at("device") != "keyboard")
                    survey_diagnostic(out.diagnostics, "H5_INPUT_DEVICE_UNSUPPORTED", map_id, "/actions/" + action_id + "/bindings/" + std::to_string(i));
        }
    }
    if (main != 1) survey_diagnostic(out.diagnostics, main == 0 ? "CAMERA_MAIN_MISSING" : "CAMERA_MAIN_AMBIGUOUS", scene_id, "/entities");
    // 静态档不能退化成静音包：没有任何启用的整段音源就是路线级错误。
    if (sources == 0) survey_diagnostic(out.diagnostics, "AUDIO_SOURCE_MISSING", scene_id, "/entities");
    for (const auto& [id, roles] : out.roles) {
        checkpoint();
        const auto& doc = state.documents.at(id);
        // 固定原字节逐项读回；摘要不符会在这里以快照损坏拒绝。
        (void)source.document_bytes(id);
        Json role_array = Json::array();
        for (const auto& role : roles) role_array.push_back(role);
        out.documents.push_back({{"documentId", id}, {"kind", doc.kind}, {"schemaVersion", doc.schema},
            {"versionId", doc.version}, {"contentHash", doc.content_hash}, {"roles", role_array}});
    }
    for (const auto& [id, row] : asset_rows) out.assets.push_back(row);
    return out;
}
}
