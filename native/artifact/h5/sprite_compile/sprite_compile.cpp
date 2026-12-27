// 从已保留快照降低 GameGen 可视开发子集，各块和 cook 绑定按实际字节重新摘要。
#include "artifact/h5/sprite_compile/sprite_compile.hpp"
#include "artifact/animation/sprite_sources.hpp"
#include "engine/catalog.hpp"
#include "engine/graph.hpp"
#include "engine/runner.hpp"
#include "engine/sprite_binding.hpp"
#include "contracts.hpp"

#include <bit>
#include <cmath>
#include <format>
#include <numbers>

namespace gg::artifact::sprite_png {
namespace {
constexpr auto max_block_bytes = 256ULL * 1024 * 1024;
// APK 主视口首片的运行档；与 native/game 的档位文件和材料策略保持同一字面量。
constexpr auto apk_profile = "gg-wasm32-apk-main-touch-dev-1";
Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

// 同一编译器服务三条来源：H5 整图 PNG 路线、原生动画作者档与 APK 主视口首片。
enum class Mode { H5, Author, Apk };
struct Builder {
    SnapshotReadPort& source;
    const Binding& binding;
    const Cook& cook;
    const std::function<void()>& checkpoint;
    const std::string compiler_id, runtime_profile;
    const Mode mode;
    Output out;
    std::map<std::string, std::set<std::string>> roles;
    std::map<std::string, Json> graphs, textures;
    std::size_t block_bytes = 0;

    const Document& document(const std::string& id, const std::string& kind, int version, const char* role) {
        checkpoint();
        auto item = source.state().documents.find(id);
        require(item != source.state().documents.end(), "SNAPSHOT_REFERENCE_MISSING");
        const auto& doc = item->second;
        require(doc.kind == kind && doc.schema == version, "UNSUPPORTED_SCHEMA");
        if (roles[id].empty()) (void)source.document_bytes(id);
        roles[id].insert(role);
        return doc;
    }

    void insert(const std::string& key, std::string raw, const char* type, const char* purpose) {
        require(hash(raw) == key, "HASH_MISMATCH");
        auto& declarations = out.bundle.manifest["blocks"];
        if (auto existing = out.bundle.blocks.find(key); existing != out.bundle.blocks.end()) {
            require(existing->second == raw, "HASH_MISMATCH");
            for (const auto& row : declarations)
                if (row.at("hash") == key) require(row.at("purpose") == purpose && row.at("mediaType") == type,
                                                   "BLOCK_ROLE_MISMATCH");
            return;
        }
        require(raw.size() <= max_block_bytes - block_bytes, "BUILD_MEMORY_LIMIT");
        block_bytes += raw.size();
        declarations.push_back({{"hash", key}, {"bytes", std::to_string(raw.size())},
            {"mediaType", type}, {"purpose", purpose}});
        out.bundle.blocks.emplace(key, std::move(raw));
    }

    const Json& texture(const std::string& asset_id, const Document& settings, std::string_view settings_bytes);
    void sprite(Json& runtime, const std::string& entity, const std::string& component,
                const Document& settings, std::string_view settings_bytes);
    Json input_for(const Json& entity, std::string& controller, std::map<std::string, std::string>& actions);
    void behavior(Json& runtime, const std::string& controller, const std::map<std::string, std::string>& actions,
                  unsigned fixed_hz);
};

const Json& Builder::texture(const std::string& id, const Document& settings, std::string_view settings_bytes) {
    if (const auto found = textures.find(id); found != textures.end()) return found->second;
    const auto& assets = source.state().asset_versions;
    require(assets.contains(id), "SNAPSHOT_REFERENCE_MISSING");
    const auto& asset = assets.at(id);
    require(asset.media_type == "image/png" && asset.bytes > 0 && asset.bytes <= 64ULL * 1024 * 1024,
            "RENDER_ASSET_SOURCE_MISMATCH");
    auto metadata = source.asset_metadata_bytes(id);
    std::string png;
    while (png.size() < asset.bytes) {
        checkpoint();
        auto chunk = source.read_blob(asset.content_hash, png.size(), 1048576);
        require(!chunk.empty() && chunk.size() <= asset.bytes - png.size(), "SNAPSHOT_CORRUPT");
        png += chunk;
    }
    require(hash(png) == asset.content_hash, "HASH_MISMATCH");
    const Json request = {{"source", {{"assetId", id}, {"assetVersionId", asset.version},
        {"sourceHash", asset.content_hash}, {"sourceBytes", std::to_string(asset.bytes)},
        {"metadataHash", asset.metadata_hash}, {"metadataBytes", std::to_string(metadata.size())},
        {"mediaType", asset.media_type}}}, {"settings", {{"documentId", settings.id},
        {"documentVersionId", settings.version}, {"schemaVersion", 2}, {"hash", settings.content_hash},
        {"bytes", std::to_string(settings_bytes.size())}}}, {"cookerBuild", binding.cooker_build},
        {"profileHash", binding.profile_hash}};
    auto cooked = cook(request, png, metadata, settings_bytes);
    checkpoint();
    const auto descriptor = parse(cooked.descriptor);
    const auto& import = asset.metadata.at("importSettings");
    auto values = import.at("values");
    const auto ppm = values.at("pixelsPerMeter").get<double>();
    const auto f64 = [](double value) { return std::format("{:016x}", std::bit_cast<std::uint64_t>(value)); };
    values.erase("pixelsPerMeter");
    values["pixelsPerMeterF64BE"] = f64(ppm);
    // 从已校验的快照行重建完整加工键，不接受子进程自己生成且互相匹配的两份证明。
    const Json preimage = {{"recipeVersion", "gg-image-rgba8-1"}, {"cookerBuild", binding.cooker_build},
        {"sourceVersion", asset.version}, {"sourceHash", asset.content_hash}, {"metadataHash", asset.metadata_hash},
        {"dependencyHashes", Json::array({{{"id", settings.id}, {"hash", settings.content_hash}}})},
        {"profileHash", binding.profile_hash}, {"options", {{"variant", "png-rgba8-whole-noresize-1"},
            {"unitsPerMeterF64BE", f64(settings.body.at("unitsPerMeter").get<double>())},
            {"importSettings", {{"settingsKind", import.at("settingsKind")}, {"settingsVersion", import.at("settingsVersion")},
                {"values", std::move(values)}}}}}};
    require(descriptor.dump() == cooked.descriptor && preimage.dump() == cooked.preimage &&
        hash(cooked.preimage) == text(descriptor.at("cookKey")) && descriptor.at("pixelsPerMeter") == ppm,
        "COOK_BINDING_MISMATCH");
    require(descriptor.at("sourceAssetId") == id && descriptor.at("sourceAssetVersionId") == asset.version &&
        descriptor.at("sourceBlobHash") == asset.content_hash && descriptor.at("sourceMetadataHash") == asset.metadata_hash,
        "COOK_SOURCE_MISMATCH");
    const auto& block = descriptor.at("levels").at(0).at("block");
    require(decimal(block.at("bytes")) == cooked.rgba.size(), "COOK_BLOCK_MISMATCH");
    insert(asset.content_hash, std::move(png), "image/png", "asset");
    insert(text(block.at("hash")), std::move(cooked.rgba), "application/octet-stream", "texture_pixels");
    auto& manifest = out.bundle.manifest;
    const auto texture_key = hash(cooked.descriptor);
    manifest["assets"].push_back({{"assetId", id}, {"assetVersionId", asset.version},
        {"sourceBlobHash", asset.content_hash}, {"sourceMetadataHash", asset.metadata_hash},
        {"cookProfileId", "gg-image-rgba8-1"}, {"blockHash", asset.content_hash},
        {"mediaType", asset.media_type}, {"bytes", std::to_string(asset.bytes)}});
    auto row = Json{{"textureKey", texture_key}, {"descriptor", descriptor}};
    manifest["render"]["textures"].push_back(row);
    out.source_closure["assets"].push_back({{"source", request.at("source")}, {"textureKey", texture_key},
        {"cookKey", descriptor.at("cookKey")}, {"textureBlock", block}});
    return textures.emplace(id, std::move(row)).first->second;
}

void Builder::sprite(Json& component, const std::string& entity, const std::string& component_id,
                     const Document& settings, std::string_view settings_bytes) {
    require(component.at("schemaVersion") == 1, "UNSUPPORTED_SCHEMA");
    auto& data = component["data"];
    const auto& row = texture(text(data.at("asset").at("id")), settings, settings_bytes);
    const auto& descriptor = row.at("descriptor");
    const auto& size = descriptor.at("sourceSize");
    const auto units = settings.body.at("unitsPerMeter").get<double>();
    const auto density = descriptor.at("pixelsPerMeter").get<double>();
    auto natural = [&](const char* axis) { return size.at(axis).get<double>() * units / density; };
    auto bind = Json{{"entityId", entity}, {"componentId", component_id}, {"textureKey", row.at("textureKey")},
        {"naturalSizeUnits", xy(natural("width"), natural("height"))}, {"sizeUnits", nullptr},
        {"footpoint", xy(0.5, 1)}, {"uvCorners", Json::array({xy(0,0), xy(1,0), xy(1,1), xy(0,1)})},
        {"borderUnits", {{"left", 0}, {"top", 0}, {"right", 0}, {"bottom", 0}}}, {"renderMode", "simple"}};
    for (const auto* field : {"anchor", "tint", "layer", "order", "flipX", "flipY"}) bind[field] = data.at(field);
    out.bundle.manifest["render"]["bindings"].push_back(std::move(bind));
    component["schemaVersion"] = 2;
    data["frame"] = nullptr;
    data["anchorMode"] = "component";
    data["renderMode"] = "simple";
    data["size"] = nullptr;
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
            for (const auto& b : action.at("bindings")) {
                if (mode == Mode::Apk) {
                    // APK 首片只向玩家 0 的主视口产生主触点；可选键盘绑定保留，但不能替代触屏动作。
                    if (b.at("device") == "touch") {
                        const auto control = text(b.at("control"));
                        const bool primary = control == "primary/pressed" || control == "primary/position/x" ||
                            control == "primary/position/y";
                        require(primary, control.starts_with("virtual/") ? "APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED"
                            : "APK_TOUCH_PRIMARY_REQUIRED");
                        (void)runtime::describe_control("touch", control);
                    } else {
                        require(b.at("device") == "keyboard", "APK_TOUCH_PRIMARY_REQUIRED");
                        (void)runtime::describe_control("keyboard", text(b.at("control")));
                    }
                    continue;
                }
                require(b.at("device") == "keyboard", "H5_INPUT_DEVICE_UNSUPPORTED");
                (void)runtime::describe_control("keyboard", text(b.at("control")));
            }
            const auto family = runtime::action_family(action);
            require(family == runtime::InputFamily::axis || family == runtime::InputFamily::button ||
                    (mode == Mode::Apk && family == runtime::InputFamily::position),
                mode == Mode::Apk ? "APK_TOUCH_PRIMARY_REQUIRED" : "H5_INPUT_DEVICE_UNSUPPORTED");
            // 降级后的动作族必须与运行时校验器同名；APK 主触点位置是 position 族。
            action["family"] = family == runtime::InputFamily::axis ? "axis"
                : family == runtime::InputFamily::position ? "position" : "button";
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
        {runtime_profile, compiler_id, fixed_hz, actions});
    insert(program.ir_hash, program.ir.dump(), "application/vnd.gamegen.ir+json", "graph_ir");
    auto row = Json{{"documentId", graph.id}, {"sourceVersion", graph.version}, {"graphIRHash", program.ir_hash},
        {"irExecutionHash", program.execution_hash}, {"irVersion", 1}, {"irRevision", 2}, {"sourceSchemaVersion", 1}};
    const auto [it, first] = graphs.emplace(graph.id, row);
    require(first || it->second == row, "INPUT_CONTEXT_MISMATCH");
    component["data"] = {{"graphId", graph.id}, {"graphIRHash", program.ir_hash}, {"defaultEntry", data.at("entry")},
        {"inputControllerId", controller.empty() ? Json(nullptr) : Json(controller)},
        {"initialVariables", data.at("initialVariables")}};
}
}

static Output compile_scene(SnapshotReadPort& source, const std::string& settings_id, const std::string& selection,
                            const std::string& compiler_id, Mode mode, const Binding& binding,
                            const Cook& cook, const std::function<void()>& checkpoint) {
    const bool author = mode == Mode::Author;
    const bool apk = mode == Mode::Apk;
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    const auto registry = registry_from_hash(text(source.reference().at("schemaCatalogHash")));
    require(registry && (author ? animation_export_registry(*registry) : *registry == ModelRegistry::public_offline),
            "SNAPSHOT_CATALOG_UNSUPPORTED");
    require(content_hash(binding.profile_hash) && content_hash(binding.cooker_build), "COOK_BINDING_MISMATCH");
    validate_state(source.state(), settings_id, *registry);
    const std::string selected_profile = author ? sprite_animation::profile_id : apk ? apk_profile : profile;
    Builder b{source, binding, cook, checkpoint, compiler_id, selected_profile, mode, {}, {}, {}, {}};
    const auto& settings = b.document(settings_id, "project.settings", 2, "settings");
    const auto settings_bytes = source.document_bytes(settings_id);
    require(settings.body.at("entryGraphs").empty(), "CAPABILITY_NOT_IMPLEMENTED");
    auto scene_id = selection;
    if (!author) {
        const auto& config = b.document(selection, "project.export", 2, "export_config");
        // 导出配置决定入口场景；目标与档位必须和所选路线一致。
        require(config.body.at("target") == (apk ? "apk" : "h5") &&
            config.body.at("profileId") == (apk ? "apk-webview-v1" : "h5-v1"), "EXPORT_CONFIG_MISMATCH");
        scene_id = text(config.body.at("entryScene").at("id"));
    }
    const auto& scene = b.document(scene_id, "scene", 2, "entry_scene");
    const auto hz = settings.body.at("fixedStepHz").get<unsigned>();
    auto& m = b.out.bundle.manifest;
    m = {{"bundleFormat", "gg-runtime-bundle-1.2"}, {"capabilitySet", "scene2-media-physics-1"},
        {"unitsVersion", "gg-plane-down-radian-runtime-1"}, {"compilerBuild", compiler_id},
        {"catalogHash", contracts::graph_nodes_hash()}, {"schemaCatalogHash", source.reference().at("schemaCatalogHash")},
        {"runtimeProfileId", selected_profile}, {"runtimeProfileHash", binding.profile_hash}, {"fixedStepHz", hz},
        {"unitsPerMeter", settings.body.at("unitsPerMeter")}, {"entrySceneId", scene.id}, {"inputPolicy", "gg-action-state-1"},
        {"requiredCapabilities", {"graph1.base.v1", "host.io.1.1", "render.webgl1.quad80.v1"}},
        {"graphs", Json::array()}, {"blocks", Json::array()}, {"assets", Json::array()}, {"inputMaps", Json::object()},
        {"scene", {{"documentId", scene.id}, {"planes", scene.body.at("planes")}, {"entities", Json::object()}, {"activeCamera", nullptr}}},
        {"render", {{"profileId", "gg-webgl1-quad80-1"}, {"clearColor", "#000000ff"},
            {"textures", Json::array()}, {"bindings", Json::array()}}},
        {"audio", {{"profileId", "gg-audio-io-1"}, {"buffers", Json::array()}, {"sources", Json::array()},
            {"buses", Json::array()}, {"masterBusId", "master"}, {"listenerEntityId", nullptr}}},
        {"physics", {{"profileId", "gg-box2d-3.1.1-scalar-1"}, {"gravityAuthorUnitsPerSecondSquared", xy(0,0)},
            {"substeps", 4}, {"maxLinearSpeedMetersPerSecond", 200}, {"heightPolicy", "interval_intersection_closed"},
            {"categoryPairs", Json::array()}, {"materials", Json::array()}, {"contactEnterDistanceMeters", 0.005},
            {"contactExitDistanceMeters", 0.01}, {"maxBodies", 10000}, {"maxShapes", 40000}, {"maxPairs", 8192}}}};
    b.out.source_closure = {{"format", author ? "gg-sprite-anim-author-fixed-source/1"
        : apk ? "gg-apk-fixed-source/1" : "gg-h5-fixed-source/1"},
        {"snapshot", source.reference()}, {"settingsId", settings_id}, {"entrySceneId", scene.id},
        {"assets", Json::array()}, {"documents", Json::array()}};
    if (author) m["requiredCapabilities"] = Json::array({"render.webgl1.quad80.v1"});
    else b.out.source_closure["exportConfigDocumentId"] = selection;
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
            // 播放器是作者来源，运行端只消费经过固定来源校验的 /2 计划。
            if (type == "input.controller" || component.at("enabled") == false ||
                (author && type == "animation.player")) continue;
            auto runtime = component;
            if (type == "camera2d") {
                if (runtime.at("data").at("main") == true) {
                    require(m["scene"]["activeCamera"].is_null(), "CAMERA_MAIN_AMBIGUOUS");
                    m["scene"]["activeCamera"] = {{"entityId", entity}, {"componentId", id}};
                }
            } else if (type == "sprite2d") b.sprite(runtime, entity, id, settings, settings_bytes);
            else if (type == "graph.behavior") b.behavior(runtime, controller, actions, hz);
            else throw Error(apk ? "APK_COMPONENT_UNSUPPORTED" : "H5_COMPONENT_UNSUPPORTED");
            components[id] = std::move(runtime);
        }
        m["scene"]["entities"][entity] = {{"parentId", original.at("parentId")}, {"scheduleOrdinal", ordinal++},
            {"transform", transform}, {"spatial", original.at("spatial")}, {"components", components}};
    }
    require(!m["scene"]["activeCamera"].is_null(), "CAMERA_MAIN_MISSING");
    for (const auto& [id, row] : b.graphs) m["graphs"].push_back(row);
    if (author && !b.graphs.empty()) m["requiredCapabilities"].insert(m["requiredCapabilities"].begin(), "graph1.base.v1");
    for (const auto& [id, roles] : b.roles) {
        const auto& doc = source.state().documents.at(id);
        b.out.source_closure["documents"].push_back({{"documentId", id}, {"kind", doc.kind},
            {"schemaVersion", doc.schema}, {"versionId", doc.version}, {"contentHash", doc.content_hash}, {"roles", roles}});
    }
    require(m.dump().size() <= 8388608, "LIMIT_EXCEEDED");
    checkpoint();
    if (author) {
        static const auto schema = parse(bundle_12_json, 1048576);
        schema_check(m, schema);
        (void)runtime::bind_sprite_scene(m);
    } else {
        runtime::WorldRunner linked(random_uuid(), m, b.out.bundle.blocks, selected_profile, binding.profile_hash);
        (void)linked.sprite_frame(1, 0, 1);
    }
    return std::move(b.out);
}

Output compile_snapshot(SnapshotReadPort& source, const std::string& settings, const std::string& config,
                        const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint) {
    return compile_scene(source, settings, config, compiler_build, Mode::H5, binding, cook, checkpoint);
}

Output compile_author_scene(SnapshotReadPort& source, const std::string& settings, const std::string& scene,
                            const std::string& installed_compiler, const Binding& binding,
                            const Cook& cook, const std::function<void()>& checkpoint) {
    return compile_scene(source, settings, scene, installed_compiler, Mode::Author, binding, cook, checkpoint);
}

Output compile_apk_snapshot(SnapshotReadPort& source, const std::string& settings, const std::string& config,
                            const Binding& binding, const Cook& cook, const std::function<void()>& checkpoint) {
    return compile_scene(source, settings, config, compiler_build, Mode::Apk, binding, cook, checkpoint);
}
}
