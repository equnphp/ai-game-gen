// APK 主视口首片的固定快照预检。阻断项以 error 级诊断随 Plan 返回（ok=true）；虚拟控件优先于主触点缺失，
// 同码按文档、路径与来源 ID 排序。预检尚未读取资产内容、烹饪、签名或取得输出效果。
#include "artifact/apk/prepare.hpp"
#include "core/document/document.hpp"
#include "engine/graph.hpp"
#include <algorithm>
#include <set>

namespace gg::artifact::apk_webview {
namespace {
struct AcceptState { Json descriptor; std::string pixels, preimage; bool called = false, valid = false; };
// accept 只接收一次结果；描述符必须是规范 JSON 原字节，供编译器逐字节比对。
int32_t accept_result(void* sink, Ggh5Bytes descriptor, Ggh5Bytes pixels, Ggh5Bytes preimage) {
    auto* state = static_cast<AcceptState*>(sink);
    if (!state) return -2;
    if (state->called) { state->valid = false; return -2; }
    state->called = true;
    try {
        require(descriptor.data && descriptor.size && descriptor.size <= 16777216 && preimage.data && preimage.size &&
            preimage.size <= 16777216 && pixels.data && pixels.size && pixels.size <= 268435456, "COOK_RESULT_INVALID");
        const std::string_view bytes(reinterpret_cast<const char*>(descriptor.data), descriptor.size);
        state->descriptor = parse(std::string(bytes));
        require(state->descriptor.dump() == bytes, "COOK_RESULT_INVALID");
        state->pixels.assign(reinterpret_cast<const char*>(pixels.data), pixels.size);
        state->preimage.assign(reinterpret_cast<const char*>(preimage.data), preimage.size);
        state->valid = true;
        return 0;
    } catch (...) { return -3; }
}
const Ggh5Bytes view(std::string_view bytes) {
    return {reinterpret_cast<const std::uint8_t*>(bytes.data()), static_cast<std::uint32_t>(bytes.size())};
}
const Document& select(const State& state, const std::string& id, const char* kind, int schema) {
    require(state.documents.contains(id), "SNAPSHOT_REFERENCE_MISSING");
    const auto& doc = state.documents.at(id);
    require(doc.kind == kind && doc.schema == schema, "UNSUPPORTED_SCHEMA");
    return doc;
}
bool primary_control(const std::string& control) {
    return control == "primary/pressed" || control == "primary/position/x" || control == "primary/position/y";
}
void add(Json& list, const std::string& code, const std::string& document, const std::string& path, Json sources) {
    require(list.size() < 4096, "LIMIT_EXCEEDED");
    list.push_back({{"code", code}, {"severity", "error"}, {"documentId", document},
        {"path", path.empty() ? Json(nullptr) : Json(path)}, {"sourceIds", std::move(sources)},
        {"messageKey", "artifact." + code}, {"args", Json::object()}});
}
// 触控阻断项先收集后排序：虚拟控件优先，同码按 documentId、path、sourceIds 的稳定顺序。
struct TouchDiagnostic { const char* code; std::string document, path; Json sources; };
std::string order_key(const TouchDiagnostic& row) {
    return row.document + "\n" + row.path + "\n" + row.sources.dump();
}
struct Controller { std::string id, path, map, entity; unsigned player = 0; };
std::map<std::string, std::string> actions_of(const State& state, const Json& entity) {
    std::map<std::string, std::string> actions;
    for (const auto& component : entity.at("components"))
        if (component.at("type") == "input.controller") {
            const auto found = state.documents.find(text(component.at("data").at("map").at("id")));
            if (found == state.documents.end()) continue;
            for (auto item = found->second.body.at("actions").begin(); item != found->second.body.at("actions").end(); ++item)
                actions.emplace(item.key(), text(item.value().at("valueType")));
        }
    return actions;
}
}BuildPlan prepare(SnapshotReadPort& source, const std::string& settings_id, const Json& options, const Binding& binding,
                  const std::function<void()>& checkpoint) {
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    // 外层六字段与首片规则闭合：签名引用必须非空，其余为固定值。
    const auto& credential = options.is_object() ? options.value("signingCredentialRef", Json(nullptr)) : Json(nullptr);
    require(options.is_object() && options.size() == 6 && options.value("targetProfileId", Json(nullptr)) == "apk-webview-v1" &&
        options.value("targetRulesetHash", Json(nullptr)) == binding.ruleset &&
        options.value("buildType", Json(nullptr)) == "debug" && options.contains("includeSourceMaps") &&
        options.at("includeSourceMaps") == false && options.contains("exportConfigDocumentId") &&
        uuid(text(options.at("exportConfigDocumentId"))) && options.contains("signingCredentialRef") &&
        ((credential.is_string() && !text(credential).empty()) || (credential.is_object() && !credential.empty())),
        "TARGET_PROFILE_UNSUPPORTED");
    const auto registry = registry_from_hash(text(source.reference().at("schemaCatalogHash")));
    require(registry && *registry == ModelRegistry::public_offline, "SNAPSHOT_CATALOG_UNSUPPORTED");
    const auto& state = source.state();
    const auto& settings = select(state, settings_id, "project.settings", 2);
    const auto& config = select(state, text(options.at("exportConfigDocumentId")), "project.export", 2);
    require(config.body.at("target") == "apk" && config.body.at("profileId") == "apk-webview-v1", "EXPORT_CONFIG_MISMATCH");
    const auto& scene = select(state, text(config.body.at("entryScene").at("id")), "scene", 2);
    BuildPlan plan;
    plan.id = random_uuid();
    plan.options = options;
    std::map<std::string, std::set<std::string>> roles;
    roles[settings_id].insert("settings");
    roles[config.id].insert("export_config");
    roles[scene.id].insert("entry_scene");
    // 整体状态先按最终候选验证；失败只记一条诊断，让其余问题一并可见。
    try { validate_state(state, settings_id, *registry); }
    catch (const Error& error) { add(plan.diagnostics, error.code, scene.id, "", Json::array()); }
    if (!settings.body.at("entryGraphs").empty())
        add(plan.diagnostics, "CAPABILITY_NOT_IMPLEMENTED", settings.id, "/entryGraphs", Json::array());

    // 第一遍：按编译器实际支持集合遍历入口场景。停用组件不进入运行闭包；输入控制器总是参与。
    std::vector<Controller> controllers;
    std::map<std::string, std::set<std::string>> reads;   // 实体 → 启用行为图实际读取的动作
    std::set<std::string> graphs;
    std::set<std::string> inactive;   // 停用且没有运行时激活入口的组件路径
    std::vector<TouchDiagnostic> touch;
    std::size_t main = 0;
    std::map<std::string, Json> asset_rows;
    for (const auto& [entity_id, entity] : scene.body.at("entities").items()) {
        checkpoint();
        const auto base = "/entities/" + entity_id + "/components/";
        const auto actions = actions_of(state, entity);
        for (const auto& [id, component] : entity.at("components").items()) {
            const auto type = text(component.at("type"));
            const auto& data = component.at("data");
            const auto path = base + id;
            if (type == "input.controller") {
                controllers.push_back({id, path, text(data.at("map").at("id")), entity_id, data.at("player").get<unsigned>()});
                continue;
            }
            if (!component.at("enabled").get<bool>()) { inactive.insert(path); continue; }
            if (type == "camera2d") { if (data.at("main").get<bool>()) ++main; continue; }
            if (type == "ui.virtual_control") {
                // 首片不交付 ui.virtual_control@2.layoutBinding 命中帧：会实例化的已启用控件直接阻断。
                Json sources = Json::array({id});
                if (data.contains("action")) sources.push_back(data.at("action"));
                touch.push_back({"APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED", scene.id, path, std::move(sources)});
                continue;
            }
            if (type == "sprite2d") {
                // 精灵只接受已登记的 PNG 资源：来源闭包登记实际资产版本，像素留到编译期加工。
                const auto asset_id = text(data.at("asset").at("id"));
                const auto asset = state.asset_versions.find(asset_id);
                if (asset == state.asset_versions.end() || asset->second.media_type != "image/png" ||
                    asset->second.bytes == 0 || asset->second.bytes > 64ULL * 1024 * 1024) {
                    add(plan.diagnostics, "RENDER_ASSET_SOURCE_MISMATCH", scene.id, path + "/data/asset", Json::array({id, asset_id}));
                    continue;
                }
                asset_rows.try_emplace(asset_id, Json{{"assetId", asset_id}, {"assetVersionId", asset->second.version},
                    {"sourceHash", asset->second.content_hash}, {"sourceBytes", std::to_string(asset->second.bytes)},
                    {"metadataHash", asset->second.metadata_hash}, {"mediaType", asset->second.media_type}});
                continue;
            }
            if (type != "graph.behavior") {
                add(plan.diagnostics, "APK_COMPONENT_UNSUPPORTED", scene.id, path, Json::array({id}));
                continue;
            }
            try {
                const auto& graph = select(state, text(data.at("graph").at("id")), "graph", 1);
                (void)compiler::analyze_graph({graph.id, graph.version, graph.schema, graph.body}, true);
                graphs.insert(graph.id);
                for (const auto& node : graph.body.at("nodes")) {
                    const auto node_type = text(node.at("type"));
                    if (node_type == "input.read" || node_type == "event.input")
                        reads[entity_id].insert(text(node.at("parameters").at("action").at("value")));
                }
                // 图里读到的动作必须能在这个实体的输入映射里解析。
                for (const auto& action : reads[entity_id])
                    require(actions.contains(action), "INPUT_CONTEXT_MISSING");
            } catch (const Error& error) {
                add(plan.diagnostics, error.code, scene.id, path, Json::array({id}));
                reads.erase(entity_id);
            }
        }
    }
    for (const auto& id : graphs) roles[id].insert("behavior_graph");

    // 第二遍：触控能力判定。只有行为实际读取的动作才是必需输入；可选键盘/手柄绑定保留。
    for (const auto& controller : controllers) {
        checkpoint();
        const auto found = state.documents.find(controller.map);
        if (found == state.documents.end() || found->second.kind != "input.map" || found->second.schema != 1) {
            add(plan.diagnostics, "SNAPSHOT_REFERENCE_MISSING", scene.id, controller.path, Json::array({controller.id}));
            continue;
        }
        roles[controller.map].insert("input_map");
        const auto& actions = found->second.body.at("actions");
        for (auto action = actions.begin(); action != actions.end(); ++action) {
            const auto& bindings = action.value().at("bindings");
            for (std::size_t i = 0; i < bindings.size(); ++i) {
                const auto& binding_row = bindings.at(i);
                if (binding_row.at("device") == "touch" && text(binding_row.at("control")).starts_with("virtual/"))
                    touch.push_back({"APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED", controller.map,
                        "/actions/" + action.key() + "/bindings/" + std::to_string(i), Json::array({action.key()})});
            }
        }
        for (const auto& action : reads.contains(controller.entity) ? reads.at(controller.entity) : std::set<std::string>{}) {
            if (!actions.contains(action)) continue;   // 解析失败已在第一遍记录
            bool covered = false;
            for (const auto& binding_row : actions.at(action).at("bindings"))
                covered = covered || (binding_row.at("device") == "touch" && primary_control(text(binding_row.at("control"))));
            // 行为依赖的动作没有等价的主触点来源：键盘/手柄不能在 APK 上替代它。
            if (!covered || controller.player != 0)
                touch.push_back({"APK_TOUCH_PRIMARY_REQUIRED", controller.map, "/actions/" + action, Json::array({action})});
        }
    }
    std::stable_sort(touch.begin(), touch.end(), [](const TouchDiagnostic& a, const TouchDiagnostic& b) {
        const bool va = std::string_view(a.code) == "APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED";
        const bool vb = std::string_view(b.code) == "APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED";
        if (va != vb) return va;
        return order_key(a) < order_key(b);
    });
    for (const auto& row : touch) add(plan.diagnostics, row.code, row.document, row.path, row.sources);
    if (main != 1)
        add(plan.diagnostics, main == 0 ? "CAMERA_MAIN_MISSING" : "CAMERA_MAIN_AMBIGUOUS", scene.id, "/entities", Json::array());    // 闭包内的运行引用必须都能解释；不能解释的引用按源读取规则拒绝。
    for (const auto& [id, document_roles] : roles) {
        checkpoint();
        for (const auto& ref : references(state.documents.at(id))) {
            if (id == scene.id) {
                const auto start = ref.path.find("/components/");
                // 停用组件不参与运行；其引用不构成阻断。
                if (start != std::string::npos && inactive.contains(ref.path.substr(0, ref.path.find('/', start + 12)))) continue;
            }
            // 默认场景只是设置元数据；本次游戏的入口由选定的导出配置决定。
            if (id == settings_id && ref.path == "/defaultSceneId") continue;
            // 文档引用落在闭包角色内；资源引用只接受上面已登记的图片资源；实体/子对象引用留在其作用域文档内。
            const bool supported = ref.kind == "document" ? roles.contains(ref.target)
                : ref.kind == "asset" ? asset_rows.contains(ref.target)
                : (ref.kind == "entity" || ref.kind == "subobject") && roles.contains(ref.scope_document);
            if (!supported) add(plan.diagnostics, "APK_REFERENCE_UNSUPPORTED", id, ref.path, Json::array());
        }
    }
    Json documents = Json::array();
    for (const auto& [id, document_roles] : roles) {
        checkpoint();
        const auto& doc = state.documents.at(id);
        // 固定原字节逐项读回；摘要不符会在这里以快照损坏拒绝。
        (void)source.document_bytes(id);
        documents.push_back({{"documentId", id}, {"kind", doc.kind}, {"schemaVersion", doc.schema},
            {"versionId", doc.version}, {"contentHash", doc.content_hash}, {"roles", document_roles}});
    }
    plan.h5_closure = {{"format", input_format}, {"routeId", route_id}, {"targetRulesetHash", binding.ruleset},
        {"snapshot", source.reference()}, {"settingsId", settings_id}, {"exportConfigDocumentId", config.id},
        {"entrySceneId", scene.id}, {"documents", documents},
        {"assets", [&] { Json rows = Json::array(); for (const auto& [id, row] : asset_rows) rows.push_back(row); return rows; }()},
        {"runtimeProfileId", profile}, {"runtimeProfileHash", binding.profile_hash},
        {"runtimeBuild", binding.runtime_build}, {"runtimePairHash", binding.runtime_pair_hash},
        {"compilerBuild", binding.compiler_build}, {"cookerBuild", binding.cooker_build}};
    plan.hash = hash(Json{{"planVersion", 1}, {"route", route_id}, {"planId", plan.id}, {"snapshot", source.reference()},
        {"options", options}, {"sourceClosureHash", hash(plan.h5_closure.dump())}, {"diagnostics", plan.diagnostics}}.dump());
    return plan;
}

Binding parse_binding(std::string_view utf8) {
    require(!utf8.empty() && utf8.size() <= 65536, "INVALID_MESSAGE");
    const auto value = parse(utf8);
    static const std::set<std::string> keys = {"routeId", "targetRulesetHash", "runtimeProfileId", "runtimeProfileHash",
        "runtimeBuild", "runtimePairHash", "compilerBuild", "cookerBuild"};
    require(value.is_object(), "BINDING_INVALID");
    for (auto item = value.begin(); item != value.end(); ++item)
        require(keys.contains(item.key()) && item.value().is_string(), "BINDING_INVALID");
    require(value.size() == keys.size(), "BINDING_INVALID");
    Binding binding;
    binding.route = text(value.at("routeId"));
    binding.ruleset = text(value.at("targetRulesetHash"));
    binding.profile_hash = text(value.at("runtimeProfileHash"));
    binding.runtime_build = text(value.at("runtimeBuild"));
    binding.runtime_pair_hash = text(value.at("runtimePairHash"));
    binding.compiler_build = text(value.at("compilerBuild"));
    binding.cooker_build = text(value.at("cookerBuild"));
    require(binding.route == route_id && binding.ruleset == target_ruleset_hash &&
        text(value.at("runtimeProfileId")) == profile, "BINDING_INVALID");
    require(binding.compiler_build == compiler_build, "COMPILER_BUILD_MISMATCH");
    require(content_hash(binding.profile_hash) && content_hash(binding.runtime_pair_hash) && content_hash(binding.cooker_build) &&
        binding.runtime_build.starts_with("gg-game-abi1.1-"), "BINDING_INVALID");
    return binding;
}

sprite_png::Output compile(SnapshotReadPort& source, const std::string& settings_id, const BuildPlan& plan,
                           const Binding& binding, const sprite_png::Cook& cook, const std::function<void()>& checkpoint) {
    require(plan.diagnostics.empty(), "PLAN_HAS_ERRORS");
    const auto& closure = plan.h5_closure;
    // 计划必须出自同一路线与同代绑定；迁移或代次变化由上层按 PLAN_STALE 重新预检。
    require(closure.is_object() && closure.at("format") == input_format && closure.at("routeId") == route_id &&
        closure.at("runtimeProfileId") == profile && closure.at("runtimeProfileHash") == binding.profile_hash &&
        closure.at("runtimeBuild") == binding.runtime_build && closure.at("runtimePairHash") == binding.runtime_pair_hash &&
        closure.at("compilerBuild") == binding.compiler_build && closure.at("cookerBuild") == binding.cooker_build,
        "PLAN_MISMATCH");
    auto out = sprite_png::compile_apk_snapshot(source, settings_id, text(closure.at("exportConfigDocumentId")),
        {binding.profile_hash, binding.cooker_build}, cook, checkpoint);
    require(out.bundle.manifest.at("runtimeProfileId") == profile, "BUNDLE_PROFILE_MISMATCH");
    // 编译期重新收集的来源必须落在预检登记的闭包内，不能带入预检没有看过的文档。
    std::set<std::string> admitted;
    for (const auto& row : closure.at("documents")) admitted.insert(text(row.at("documentId")));
    for (const auto& row : out.source_closure.at("documents"))
        require(admitted.contains(text(row.at("documentId"))), "APK_CLOSURE_MISMATCH");
    out.source_closure["routeId"] = route_id;
    out.source_closure["targetRulesetHash"] = binding.ruleset;
    out.source_closure["runtimeBuild"] = binding.runtime_build;
    out.source_closure["runtimePairHash"] = binding.runtime_pair_hash;
    out.source_closure["compilerBuild"] = binding.compiler_build;
    out.source_closure["sourceClosureHash"] = hash(closure.dump());
    return out;
}

sprite_png::Cook broker_cook(const GgapkBrokerV1& broker) {
    return [&broker](const Json& request, std::string_view png, std::string_view metadata, std::string_view settings) {
        AcceptState state;
        const auto wire = request.dump();
        const auto status = broker.cook(broker.user, view(wire), view(png), view(metadata), accept_result, &state);
        (void)settings;
        require(status == 0 && state.called && state.valid, "COOK_FAILED");
        return sprite_png::Cooked{state.descriptor.dump(), std::move(state.pixels), std::move(state.preimage)};
    };
}

sprite_png::Cook broker_cook_v2(const GgapkPngBrokerV2& broker) {
    return [&broker](const Json& request, std::string_view png, std::string_view metadata, std::string_view settings) {
        AcceptState state;
        const auto wire = request.dump();
        // Settings2 原字节来自同一保留快照（Builder::document 已读），由宿主 cooker 核对其长度、摘要与单位。
        const auto status = broker.cook(broker.user, view(wire), view(png), view(metadata), view(settings),
            accept_result, &state);
        require(status == 0 && state.called && state.valid, "COOK_FAILED");
        return sprite_png::Cooked{state.descriptor.dump(), std::move(state.pixels), std::move(state.preimage)};
    };
}
}
