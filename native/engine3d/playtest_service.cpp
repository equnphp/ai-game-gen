#include "engine3d/playtest_service.hpp"
#include "engine3d/playtest-replay.schema.hpp"
#include <algorithm>
#include <cmath>
namespace gg::engine3d {
namespace {
constexpr std::size_t request_max_bytes = 524288;
constexpr std::uint64_t event_budget = 4096;
constexpr std::uint64_t tick_budget = 3600;
constexpr const char* profile_id = "gg-native-scene3d-replay-dev-1";
constexpr std::uint32_t tick_rate = 60;

const Json& playtest_replay_schema() {
    static const Json value = parse(std::string(playtest_replay_schema_json));
    return value;
}
PlaytestServiceError service_error(const std::string& code, const std::string& path = {}, bool retryable = false) {
    return PlaytestServiceError{code, "playtest." + code, path, retryable};
}
Json service_error_json(const PlaytestServiceError& error) {
    return {{"code", error.code}, {"messageKey", error.message_key},
            {"path", error.path.empty() ? Json(nullptr) : Json(error.path)}, {"retryable", error.retryable}};
}
Json snapshot_ref_json(const PlaytestSnapshotRef& ref) {
    return {{"snapshotId", ref.snapshot_id}, {"projectId", ref.project_id}, {"branchId", ref.branch_id},
            {"headRevision", ref.head_revision}, {"manifestHash", ref.manifest_hash},
            {"schemaCatalogHash", ref.schema_catalog_hash}};
}
Json event_json(std::uint64_t tick, std::uint64_t event_seq, const DomainEvent& event) {
    // 空 ID 与 0 阶次按合同投影为 null；checkpoint 与 completed 事件带从 1 起的阶次。
    const bool has_key = !event.key_id.empty();
    const bool has_order = event.type == "checkpoint.entered" || event.type == "run.completed";
    return {{"tick", event.tick}, {"eventSeq", event_seq}, {"type", event.type},
            {"objectId", event.object_id.empty() ? Json(nullptr) : Json(event.object_id)},
            {"keyId", has_key ? Json(event.key_id) : Json(nullptr)},
            {"checkpointOrder", has_order ? Json(event.order) : Json(nullptr)}};
}
Json sample_json(const RenderFrame& frame) {
    return {{"tick", frame.tick},
            {"characterPosition", Json::array({frame.character_position[0], frame.character_position[1],
                                               frame.character_position[2]})},
            {"grounded", frame.grounded}, {"nextCheckpoint", frame.next_checkpoint}};
}
std::string profile_hash(const std::string& runtime_build_hash) {
    // 开发档配置绑定运行组件构建、Jolt 版本与输入/事件/步预算；规范 JSON 摘要。
    const Json descriptor = {{"eventBudget", event_budget}, {"inputBudget", event_budget},
        {"joltSourceCommit", "036ea7b1d717b3e713ac9d8cbd47118fb9cd5d60"}, {"joltVersion", "5.4.0"},
        {"profileId", profile_id}, {"runtimeBuildHash", runtime_build_hash},
        {"tickBudget", tick_budget}, {"tickRate", tick_rate}};
    return hash(descriptor.dump());
}
Json result_json(const PlaytestServiceRequest& request, const PlaytestSceneBinding& scene,
                 const CompiledScene& compiled, const PlaytestRuntimeIdentity& identity,
                 std::uint64_t committed, const Json& events, const Json& samples,
                 const std::string& status, const Json& save_state, const Json& failure) {
    return {{"format", "gg-scene3d-playtest-result/1"},
        {"snapshotRef", snapshot_ref_json(request.snapshot_ref)},
        {"sceneDocumentId", request.scene_document_id}, {"sceneVersionId", scene.version_id},
        {"sceneContentHash", scene.content_hash}, {"runtimeSnapshotHash", compiled.snapshot_hash},
        {"runtimeBuildHash", identity.runtime_build_hash}, {"profileId", profile_id},
        {"profileHash", profile_hash(identity.runtime_build_hash)},
        {"inputTraceHash", playtest_input_trace_hash(request)}, {"tickRate", tick_rate},
        {"requestedTicks", request.inputs.size()}, {"committedTicks", committed},
        {"events", events}, {"samples", samples}, {"status", status},
        {"saveState", save_state}, {"failure", failure}};
}
Json initialize_failure_result(const PlaytestServiceRequest& request, const PlaytestSceneBinding& scene,
                               const CompiledScene& compiled, const PlaytestRuntimeIdentity& identity,
                               const SceneError& error) {
    // 初始化失败：committedTicks=0、空事件与采样、saveState=null、phase=initialize。
    const Json failure = {{"phase", "initialize"}, {"code", error.code},
        {"path", error.path.empty() ? Json(nullptr) : Json(error.path)}, {"attemptedTick", 0}};
    return result_json(request, scene, compiled, identity, 0, Json::array(), Json::array(),
                       "failed", nullptr, failure);
}
}

PlaytestServiceError parse_playtest_request(const std::string& raw, PlaytestServiceRequest& out) {
    if (raw.size() > request_max_bytes) return service_error("LIMIT_EXCEEDED");
    Json request;
    try { request = Json::parse(raw); }
    catch (const Json::exception&) { return service_error("INVALID_MESSAGE"); }

    const auto& p = request.at("params");
    out.request_id = text(request.at("requestId"));
    const auto& ref = p.at("snapshotRef");
    out.snapshot_ref.snapshot_id = text(ref.at("snapshotId"));
    out.snapshot_ref.project_id = text(ref.at("projectId"));
    out.snapshot_ref.branch_id = text(ref.at("branchId"));
    out.snapshot_ref.head_revision = text(ref.at("headRevision"));
    out.snapshot_ref.manifest_hash = text(ref.at("manifestHash"));
    out.snapshot_ref.schema_catalog_hash = text(ref.at("schemaCatalogHash"));
    out.consumer_id = text(p.at("consumerId"));
    out.scene_document_id = text(p.at("sceneDocumentId"));
    out.return_samples = p.at("returnSamples").get<bool>();
    out.inputs.reserve(p.at("inputs").size());
    for (const auto& frame : p.at("inputs"))
        // 输入帧的 tick/sequence 是 JSON 整数；snapshotRef.headRevision 才是 decimal 字符串。
        out.inputs.push_back(PlaytestServiceInput{frame.at("tick").get<std::uint64_t>(),
            frame.at("sequence").get<std::uint64_t>(),
            frame.at("moveX").get<double>(), frame.at("moveZ").get<double>(), frame.at("respawn").get<bool>()});
    // 先检查全序列再建 Runtime；轴的有限性由冻结 Schema 数值校验兜底。
    for (std::size_t index = 0; index < out.inputs.size(); ++index) {
        const auto& input = out.inputs[index];
        if (input.tick != index + 1 || input.sequence != index + 1)
            return service_error("SCENE3D_TICK_SEQUENCE", "#/inputs/" + std::to_string(index));
        if (!std::isfinite(input.move_x) || !std::isfinite(input.move_z) ||
            std::abs(input.move_x) > 1 || std::abs(input.move_z) > 1 ||
            std::hypot(input.move_x, input.move_z) > 1.0000001)
            return service_error("SCENE3D_INPUT_AXES", "#/inputs/" + std::to_string(index));
    }
    return PlaytestServiceError{};
}

std::string playtest_input_trace_hash(const PlaytestServiceRequest& request) {
    Json trace = Json::array();
    for (const auto& input : request.inputs)
        trace.push_back({{"moveX", input.move_x}, {"moveZ", input.move_z},
                         {"respawn", input.respawn}, {"sequence", input.sequence}, {"tick", input.tick}});
    return hash(trace.dump());
}

Json run_playtest_service(const PlaytestServiceRequest& request, const PlaytestSceneBinding& scene,
                          const CompiledScene& compiled, const PlaytestRuntimeIdentity& identity,
                          std::unique_ptr<PhysicsWorld3D> injected_world) {
    const auto envelope = [&](bool ok, const Json& data, const PlaytestServiceError& error) -> Json {
        return {{"protocolVersion", "gg-scene3d-playtest/1"}, {"requestId", request.request_id},
                {"op", "playtest.scene3d.run"}, {"ok", ok},
                {"data", ok ? data : Json(nullptr)},
                {"error", ok ? Json(nullptr) : service_error_json(error)}};
    };
    // 运行组件核验未完成：不进入运行代，直接返回能力缺失。
    if (!identity.profile_verified)
        return envelope(false, {}, service_error("PROFILE_UNAVAILABLE"));
    // 先检查全序列再建 Runtime（防御性复检，调用方入口已做同一校验）。
    for (std::size_t index = 0; index < request.inputs.size(); ++index) {
        const auto& input = request.inputs[index];
        const auto path = "#/inputs/" + std::to_string(index);
        if (input.tick != index + 1 || input.sequence != index + 1)
            return envelope(false, {}, service_error("SCENE3D_TICK_SEQUENCE", path));
        if (!std::isfinite(input.move_x) || !std::isfinite(input.move_z) ||
            std::abs(input.move_x) > 1 || std::abs(input.move_z) > 1 ||
            std::hypot(input.move_x, input.move_z) > 1.0000001)
            return envelope(false, {}, service_error("SCENE3D_INPUT_AXES", path));
    }

    Json events = Json::array();
    Json samples = request.return_samples ? Json::array() : Json(nullptr);
    std::uint64_t committed = 0, event_seq = 0;
    bool completed = false;
    std::string status = "input_exhausted";
    Json failure = nullptr;
    Json save_state = nullptr;
    std::unique_ptr<Runtime> runtime;
    try {
        runtime = std::make_unique<Runtime>(compiled, std::nullopt, std::move(injected_world));
        if (request.return_samples) samples.push_back(sample_json(runtime->current_frame()));
    } catch (const SceneError& error) {
        Json result = initialize_failure_result(request, scene, compiled, identity, error);
        Json data = {{"result", result}, {"resultHash", hash(result.dump())}};
        return envelope(true, data, PlaytestServiceError{});
    }
    // 步进循环：受控 SceneError 形成状态 failed 的诊断结果；预算超限丢整步证据。
    for (const auto& input : request.inputs) {
        Json step_events = Json::array();
        try {
            const auto& emitted = runtime->step(
                InputFrame{input.tick, input.sequence, input.move_x, input.move_z, input.respawn});
            for (const auto& event : emitted)
                step_events.push_back(event_json(input.tick, event_seq + step_events.size() + 1, event));
        } catch (const SceneError& error) {
            // 失败步证据不进入结果；保留到上个成功 tick 的事件与采样，saveState=null。
            failure = {{"phase", "step"}, {"code", error.code},
                       {"path", error.path.empty() ? Json(nullptr) : Json(error.path)},
                       {"attemptedTick", committed + 1}};
            break;
        }
        if (event_seq + step_events.size() > event_budget) {
            // 累计事件超限：丢整步证据并结束运行代，committedTicks 仍为上一步。
            failure = {{"phase", "step"}, {"code", "PLAYTEST_EVENT_LIMIT"}, {"path", nullptr},
                       {"attemptedTick", committed + 1}};
            break;
        }
        for (const auto& event : step_events) events.push_back(event);
        event_seq += step_events.size();
        committed = input.tick;
        if (request.return_samples && input.tick % tick_rate == 0)
            samples.push_back(sample_json(runtime->current_frame()));
        if (runtime->completed()) { completed = true; break; }
    }
    if (failure.is_null()) {
        status = completed ? "completed" : "input_exhausted";
        save_state = runtime->save_state();
        if (request.return_samples && committed > 0) {
            // 最后一次成功步必须有采样；排序去重后升序。
            bool sampled = false;
            for (const auto& sample : samples)
                if (sample.at("tick") == committed) sampled = true;
            if (!sampled) samples.push_back(sample_json(runtime->current_frame()));
            std::sort(samples.begin(), samples.end(), [](const Json& left, const Json& right) {
                return left.at("tick").get<std::uint64_t>() < right.at("tick").get<std::uint64_t>(); });
        }
    }
    runtime.reset();
    Json result = result_json(request, scene, compiled, identity, committed, events, samples, status, save_state, failure);
    Json data = {{"result", result}, {"resultHash", hash(result.dump())}};
    return envelope(true, data, PlaytestServiceError{});
}
}
