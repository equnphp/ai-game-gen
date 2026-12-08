// H5 WebAudio 私有路线实现：闭包行与 audio_wav 预检共用同一套角色，加工经宿主 broker 同步完成。
#include "artifact/h5/webaudio_compile.hpp"
#include "core/document/model_v2.hpp"
#include "engine/catalog.hpp"
#include "engine/resource.hpp"
#include <set>
#include <string_view>

namespace gg::artifact::h5_webaudio {
namespace {
// 把角色表投影为闭包行：按文档 ID 升序，roles 升序去重。
Json document_rows(SnapshotReadPort& source, const std::map<std::string, std::set<std::string>>& roles,
                    const std::function<void()>& checkpoint) {
    Json rows = Json::array();
    for (const auto& [id, document_roles] : roles) {
        checkpoint();
        const auto& doc = source.state().documents.at(id);
        (void)source.document_bytes(id);
        Json role_array = Json::array();
        for (const auto& role : document_roles) role_array.push_back(role);
        rows.push_back({{"documentId", id}, {"kind", doc.kind}, {"schemaVersion", doc.schema},
            {"versionId", doc.version}, {"contentHash", doc.content_hash}, {"roles", role_array}});
    }
    return rows;
}
struct AcceptState {
    Json descriptor;
    std::string pcm, preimage;
    bool called = false, valid = false;
};
// accept 只接收一次结果；回调内不向宿主抛异常，失败以非零返回。
int32_t accept_result(void* sink, Ggh5Bytes descriptor, Ggh5Bytes pcm, Ggh5Bytes preimage) {
    auto* state = static_cast<AcceptState*>(sink);
    if (!state) return -2;
    if (state->called) { state->valid = false; return -2; }
    state->called = true;
    try {
        require(descriptor.data && descriptor.size && descriptor.size <= 16777216 && preimage.data && preimage.size
            && preimage.size <= 16777216 && pcm.data && pcm.size && pcm.size <= 67108864, "COOK_RESULT_INVALID");
        const std::string_view descriptor_bytes(reinterpret_cast<const char*>(descriptor.data), descriptor.size);
        state->descriptor = parse(descriptor_bytes);
        require(state->descriptor.is_object() && state->descriptor.dump() == descriptor_bytes, "COOK_RESULT_INVALID");
        state->pcm.assign(reinterpret_cast<const char*>(pcm.data), pcm.size);
        state->preimage.assign(reinterpret_cast<const char*>(preimage.data), preimage.size);
        state->valid = true;
        return 0;
    } catch (...) { return -3; }
}
}
Binding parse_binding(std::string_view utf8) {
    require(!utf8.empty() && utf8.size() <= 65536, "INVALID_MESSAGE");
    const auto value = parse(utf8);
    require(value.is_object() && value.size() == 7, "BINDING_INVALID");
    for (const auto* key : {"routeId", "targetRulesetHash", "installationProjectionHash", "buildBindingHash",
             "compilerBuild", "profileHash", "cookerBuild"})
        require(value.contains(key) && value.at(key).is_string(), "BINDING_INVALID");
    Binding binding;
    binding.route = text(value.at("routeId"));
    binding.ruleset = text(value.at("targetRulesetHash"));
    binding.installation = text(value.at("installationProjectionHash"));
    binding.build_binding = text(value.at("buildBindingHash"));
    binding.compiler_build = text(value.at("compilerBuild"));
    binding.profile_hash = text(value.at("profileHash"));
    binding.cooker_build = text(value.at("cookerBuild"));
    require(binding.route == route_id && binding.ruleset == target_ruleset_hash, "BINDING_INVALID");
    require(binding.compiler_build == compiler_build, "COMPILER_BUILD_MISMATCH");
    require(content_hash(binding.installation) && content_hash(binding.build_binding) && content_hash(binding.profile_hash)
        && content_hash(binding.cooker_build), "BINDING_INVALID");
    binding.audio = audio_wav::Binding{binding.profile_hash, binding.cooker_build, audio_wav::h5_profile};
    return binding;
}
BuildPlan prepare(SnapshotReadPort& source, const std::string& settings_id, const Json& options, const Binding& binding,
                  const std::function<void()>& checkpoint) {
    checkpoint();
    require(source.purpose() == "game_export", "SNAPSHOT_CONSUMER_INVALID");
    // 外层六字段与安装行闭合：规则集必须等于绑定值，其余为固定值。
    require(options.is_object() && options.size() == 6 && options.value("targetProfileId", Json(nullptr)) == "h5-v1" &&
        options.value("buildType", Json(nullptr)) == "debug" && options.value("targetRulesetHash", Json(nullptr)) == binding.ruleset &&
        options.contains("includeSourceMaps") && options.at("includeSourceMaps") == false &&
        options.contains("signingCredentialRef") && options.at("signingCredentialRef").is_null() &&
        options.contains("exportConfigDocumentId") && options.at("exportConfigDocumentId").is_string() &&
        uuid(text(options.at("exportConfigDocumentId"))), "TARGET_PROFILE_UNSUPPORTED");
    const auto registry = registry_from_hash(text(source.reference().at("schemaCatalogHash")));
    require(registry == ModelRegistry::public_offline, "SNAPSHOT_CATALOG_UNSUPPORTED");
    const auto& state = source.state();
    const auto config_id = text(options.at("exportConfigDocumentId"));
    require(state.documents.contains(config_id), "SNAPSHOT_REFERENCE_MISSING");
    const auto& config = state.documents.at(config_id);
    require(config.kind == "project.export" && config.schema == 2, "UNSUPPORTED_SCHEMA");
    require(config.body.at("target") == "h5" && config.body.at("profileId") == "h5-v1", "EXPORT_CONFIG_MISMATCH");
    const auto scene_id = text(config.body.at("entryScene").at("id"));
    auto survey = audio_wav::survey_snapshot(source, settings_id, scene_id, binding.audio, checkpoint);
    // 导出配置本身属于运行闭包之外的控制文档，但必须在闭包里可追溯。
    survey.roles[config_id].insert("export_config");
    BuildPlan plan;
    plan.id = random_uuid();
    plan.options = options;
    plan.diagnostics = std::move(survey.diagnostics);
    plan.h5_closure = {{"format", input_format}, {"snapshot", source.reference()}, {"settingsId", settings_id},
        {"exportConfigDocumentId", config_id}, {"entrySceneId", scene_id},
        {"documents", document_rows(source, survey.roles, checkpoint)}, {"assets", std::move(survey.assets)}};
    plan.hash = hash(Json{{"planVersion", 2}, {"route", route_id}, {"planId", plan.id}, {"snapshot", source.reference()},
        {"options", options}, {"sourceClosureHash", hash(plan.h5_closure.dump())},
        {"installationProjectionHash", binding.installation}, {"buildBindingHash", binding.build_binding},
        {"diagnostics", plan.diagnostics}}.dump());
    return plan;
}
Compiled compile(SnapshotReadPort& source, const std::string& settings_id, const BuildPlan& plan, const Binding& binding,
                 const Ggh5WebaudioBrokerV1& broker, const std::function<void()>& checkpoint) {
    require(plan.diagnostics.empty(), "PLAN_HAS_ERRORS");
    require(plan.h5_closure.is_object() && plan.h5_closure.at("format") == input_format, "PLAN_MISMATCH");
    const auto config_id = text(plan.options.at("exportConfigDocumentId"));
    const auto scene_id = text(plan.h5_closure.at("entrySceneId"));
    // broker 同步回调：请求只携已核来源、cookerBuild 与 profileHash；返回前已复制全部字节。
    audio_wav::Cook cook = [&](std::string_view cooker_build, std::string_view profile_hash,
                               const runtime::WavCookSource& origin, std::string_view wav) {
        const auto request = Json{{"source", {{"assetId", origin.asset_id}, {"assetVersionId", origin.version_id},
            {"sourceHash", origin.blob_hash}, {"sourceBytes", std::to_string(origin.source_bytes)},
            {"metadataHash", origin.metadata_hash}, {"mediaType", "audio/wav"}}},
            {"cookerBuild", cooker_build}, {"profileHash", profile_hash}}.dump();
        AcceptState state;
        const Ggh5Bytes request_view{reinterpret_cast<const uint8_t*>(request.data()), static_cast<uint32_t>(request.size())};
        const Ggh5Bytes wav_view{reinterpret_cast<const uint8_t*>(wav.data()), static_cast<uint32_t>(wav.size())};
        const Ggh5Bytes metadata_view{reinterpret_cast<const uint8_t*>(origin.metadata.data()),
            static_cast<uint32_t>(origin.metadata.size())};
        const auto status = broker.cook(broker.user, request_view, wav_view, metadata_view, &accept_result, &state);
        require(status == 0 && state.valid, "COOK_FAILED");
        runtime::WavCook result;
        result.descriptor = std::move(state.descriptor);
        // 回调只给原始 PCM 和规范描述符，重建尺寸后再分块，先用字节数限定帧数以避免溢出。
        try {
            const auto& descriptor = result.descriptor;
            const auto& rate = descriptor.at("sampleRateHz");
            const auto& channels = descriptor.at("channels");
            require(rate.is_number_unsigned() && rate >= 8000 && rate <= 96000 &&
                    channels.is_number_unsigned() && (channels == 1 || channels == 2), "COOK_RESULT_INVALID");
            result.pcm.sample_rate_hz = rate.get<std::uint32_t>();
            result.pcm.channels = channels.get<std::uint32_t>();
            result.pcm.frames = runtime::runtime_u64(descriptor.at("once").at("frames"));
            const auto stride = 4u * result.pcm.channels;
            require(state.pcm.size() % stride == 0 && result.pcm.frames == state.pcm.size() / stride,
                    "COOK_BLOCK_MISMATCH");
        } catch (const Json::exception&) {
            throw Error("COOK_RESULT_INVALID");
        }
        result.pcm.pcm = std::move(state.pcm);
        result.preimage = std::move(state.preimage);
        result.cook_key = hash(result.preimage);
        result.buffer_key = hash(result.descriptor.dump());
        return result;
    };
    // broker 返回的嵌套字段属于数据错误，不能让 JSON 类型异常令 ABI 上下文失效。
    audio_wav::Output out;
    try {
        out = audio_wav::compile_snapshot(source, settings_id, scene_id, binding.audio, cook, checkpoint);
    } catch (const Json::exception&) {
        throw Error("COOK_RESULT_INVALID");
    }
    // 来源结果：与 prepare 同顶层键，每个资产行附带加工结果，按 assetId 升序唯一。
    std::map<std::string, std::set<std::string>> roles;
    for (const auto& row : out.source_closure.at("documents")) {
        auto& set = roles[text(row.at("documentId"))];
        for (const auto& role : row.at("roles")) set.insert(text(role));
    }
    roles[config_id].insert("export_config");
    std::map<std::string, Json> assets;
    for (const auto& row : out.source_closure.at("assets"))
        require(assets.emplace(text(row.at("source").at("assetId")), row).second, "BUNDLE_DUPLICATE_ASSET");
    Json asset_rows = Json::array();
    for (const auto& [id, row] : assets) asset_rows.push_back(row);
    Compiled compiled;
    compiled.source_result = {{"format", result_format}, {"snapshot", source.reference()}, {"settingsId", settings_id},
        {"exportConfigDocumentId", config_id}, {"entrySceneId", scene_id},
        {"documents", document_rows(source, roles, checkpoint)}, {"assets", asset_rows}};
    // 投影回 prepare 格式：格式名复原、每个资产行只取 source；规范字节必须与 prepare 闭包完全相同。
    Json projected = compiled.source_result;
    projected["format"] = input_format;
    Json sources = Json::array();
    for (const auto& row : asset_rows) sources.push_back(row.at("source"));
    projected["assets"] = std::move(sources);
    require(projected.dump() == plan.h5_closure.dump(), "SOURCE_CLOSURE_MISMATCH");
    compiled.bundle = std::move(out.bundle);
    return compiled;
}
}
