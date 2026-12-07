// 无窗口 3D 试玩开发驱动：preview 租约 + 固定快照回放（协议 gg-scene3d-playtest/1）。
// 用法：
//   gg-playtest3d setup-route <root> <directory>            建 3D 工程并写入标准可通关夹具
//   gg-playtest3d setup-event-limit <root> <directory>      建 3D 工程并写入事件预算超限夹具
//   gg-playtest3d example-inputs <out>                      写标准路线输入脚本
//   gg-playtest3d event-limit-inputs <out>                  写事件预算超限输入脚本
//   gg-playtest3d capture <root> <directory> <sceneId> <purpose> <envelopeFile> <label> <outRequest>
//   gg-playtest3d touch-name <root> <directory> <new-name>  推进作者 head（校验同快照重跑）
//   gg-playtest3d run <db> <requestFile> <outResponse>      只读视图核验后执行回放
#include "core/document/scene3d_model.hpp"
#include "core/storage/sqlite/repository.hpp"
#include "engine3d/playtest_service.hpp"
#include "engine3d_fixture.hpp"
#include "compiler-build.hpp"
#include "contracts.hpp"
#include "gg_core_v1.h"
#include <fstream>
#include <iostream>
#include <thread>
namespace {
using namespace gg;
using namespace gg::engine3d;
gg_bytes_v1 bytes_of(const std::string& value) { return {reinterpret_cast<const std::uint8_t*>(value.data()), value.size()}; }
std::string take(gg_buffer_v1& buffer) {
    std::string value = buffer.len ? std::string(reinterpret_cast<const char*>(buffer.data), buffer.len) : "";
    gg_buffer_release(&buffer);
    return value;
}
[[noreturn]] void fail(const std::string& message) { std::cerr << message << '\n'; std::exit(2); }
std::string wait_task(gg_core core, gg_task task) {
    for (;;) {
        gg_buffer_v1 state{}, error{};
        if (gg_task_poll(core, task, &state, &error) != GG_OK) fail("poll: " + take(error));
        const auto current = take(state);
        if (current.find("\"SUCCEEDED\"") != std::string::npos || current.find("\"FAILED\"") != std::string::npos ||
            current.find("\"CANCELLED\"") != std::string::npos) break;
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    gg_buffer_v1 result{}, binary{}, error{};
    if (gg_task_take_result(core, task, &result, &binary, &error) != GG_OK) fail("take: " + take(error));
    std::string output = take(result);
    gg_buffer_release(&binary);
    if (gg_task_release(core, task, &error) != GG_OK) fail("release: " + take(error));
    return output;
}
std::string submit(gg_core core, const std::string& line) {
    gg_task task = 0; gg_buffer_v1 error{};
    if (gg_submit(core, bytes_of(line), &task, &error) != GG_OK) fail("submit: " + take(error));
    return wait_task(core, task);
}
Json must_ok(const std::string& raw, const std::string& step) {
    const auto value = parse(raw);
    if (!value.at("ok").get<bool>()) fail(step + " failed: " + raw);
    return value;
}
std::string read_file(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    return std::string(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}
void write_file(const std::string& path, const std::string& content) {
    std::ofstream out(path, std::ios::binary);
    out << content;
}
struct CoreSession {
    gg_core core = 0;
    explicit CoreSession(const std::string& root) {
        gg_core_config_v1 config{sizeof(gg_core_config_v1), gg_abi_version(), bytes_of(root), 0, 0};
        gg_buffer_v1 error{};
        if (gg_core_create(&config, &core, &error) != GG_OK) fail("core create: " + take(error));
    }
    ~CoreSession() {
        gg_buffer_v1 error{};
        if (core != 0) gg_core_destroy(core, &error);
    }
};
Json open_project(CoreSession& session, const std::string& directory, const std::string& request_id) {
    const Json request = {{"protocolVersion", "1.1"}, {"requestId", request_id}, {"op", "project.open"},
        {"params", {{"directory", directory}, {"mode", "read_write"}}}};
    return must_ok(submit(session.core, request.dump()), "project.open").at("data");
}
std::string head_revision(CoreSession& session, const std::string& project, const std::string& request_id) {
    const Json request = {{"protocolVersion", "1.1"}, {"requestId", request_id}, {"op", "project.read"},
        {"projectId", project}, {"params", Json::object()}};
    return must_ok(submit(session.core, request.dump()), "project.read").at("data").at("headRevision").get<std::string>();
}
void close_project(CoreSession& session, const std::string& project, const std::string& request_id) {
    must_ok(submit(session.core, (Json{{"protocolVersion", "1.1"}, {"requestId", request_id},
        {"op", "project.close"}, {"projectId", project}, {"params", Json::object()}}).dump()), "close");
}
}

int main(int argc, char** argv) {
    try {
        const std::string mode = argc > 1 ? argv[1] : "";
        const auto next_id = [] { return random_uuid(); };
        if (mode == "setup-route" || mode == "setup-event-limit") {
            if (argc != 4) return 3;
            CoreSession session(argv[2]);
            const Json created = must_ok(submit(session.core, (Json{
                {"protocolVersion", "1.1"}, {"requestId", next_id()}, {"op", "project.create"},
                {"params", {{"directory", std::string(argv[3])}, {"name", "试玩回放自有工程"},
                    {"projectId", random_uuid()}, {"defaultSceneId", random_uuid()},
                    {"settingsId", random_uuid()}, {"authoringMode", "3d"}}}}).dump()), "project.create").at("data");
            const auto project = created.at("projectId").get<std::string>();
            const auto scene_id = created.at("entrySceneId").get<std::string>();
            const bool event_limit = mode == "setup-event-limit";
            // 标准夹具沿行进路线放钥匙/门/检查点；事件预算夹具沿路线放 127 对钥匙/门 ×6 站，
            // 使每步约 254 条事件、累计越过 4096 后在 respawn 段触发预算边界。
            Json objects = event_limit ? Json::array() : engine3d_test::author_scene(false).at("objects");
            if (event_limit)
                for (std::size_t station = 0; station < 6; ++station)
                    for (std::size_t pair = 0; pair < 127; ++pair) {
                        const auto z = static_cast<double>(station * 2);
                        const auto suffix = std::to_string(station * 127 + pair);
                        const auto key_id = random_uuid();
                        objects.push_back({{"id", random_uuid()}, {"name", "k" + suffix}, {"kind", "key"},
                            {"trigger", {{"size", Json::array({0.5, 1.2, 0.5})}}},
                            {"key", {{"keyId", key_id}}},
                            {"transform", {{"translation", Json::array({0.0, 0.9, z})},
                                {"rotation", Json::array({0.0, 0.0, 0.0, 1.0})},
                                {"scale", Json::array({1.0, 1.0, 1.0})}}}});
                        objects.push_back({{"id", random_uuid()}, {"name", "d" + suffix}, {"kind", "door"},
                            {"collider", {{"shape", "box"}, {"size", Json::array({0.5, 2.0, 0.2})}}},
                            {"door", {{"keyId", key_id}}},
                            {"transform", {{"translation", Json::array({0.0, 1.0, z + 0.4})},
                                {"rotation", Json::array({0.0, 0.0, 0.0, 1.0})},
                                {"scale", Json::array({1.0, 1.0, 1.0})}}}});
                    }
            const auto head = head_revision(session, project, next_id());
            const Json propose = {{"protocolVersion", "1.1"}, {"requestId", next_id()}, {"op", "document.propose"},
                {"projectId", project}, {"expectedRevision", head},
                {"params", {{"operations", Json::array({{{"kind", "set_field"}, {"documentId", scene_id},
                    {"path", "/objects"}, {"value", objects}}})}}}};
            const auto proposal = must_ok(submit(session.core, propose.dump()), "propose").at("data");
            const Json validate = {{"protocolVersion", "1.1"}, {"requestId", next_id()}, {"op", "document.validate"},
                {"projectId", project}, {"expectedRevision", head},
                {"params", {{"proposalId", proposal.at("proposalId")}, {"proposalHash", proposal.at("proposalHash")}}}};
            const auto validated = must_ok(submit(session.core, validate.dump()), "validate").at("data");
            const Json commit = {{"protocolVersion", "1.1"}, {"requestId", next_id()}, {"op", "document.commit"},
                {"projectId", project}, {"expectedRevision", head},
                {"params", {{"proposalId", proposal.at("proposalId")},
                    {"validatedHash", validated.at("validatedHash")}}}};
            must_ok(submit(session.core, commit.dump()), "commit");
            close_project(session, project, next_id());
            std::cout << scene_id << '\n';
            return 0;
        }
        if (mode == "example-inputs" || mode == "event-limit-inputs") {
            if (argc != 3) return 3;
            Json inputs = Json::array();
            std::uint64_t tick = 0;
            const auto push = [&](double x, double z, bool respawn) {
                ++tick;
                inputs.push_back({{"tick", tick}, {"sequence", tick},
                    {"moveX", x}, {"moveZ", z}, {"respawn", respawn}});
            };
            if (mode == "example-inputs") {
                const std::vector<std::pair<std::uint64_t, std::pair<double, double>>> moves = {
                    {1, {0, 0}}, {180, {0, 1}}, {60, {0, 1}}, {60, {1, 0}},
                    {60, {-1, 0}}, {45, {0, 1}}, {60, {0, 1}}};
                for (const auto& [count, axes] : moves)
                    for (std::uint64_t i = 0; i < count; ++i) push(axes.first, axes.second, false);
            } else {
                for (std::uint64_t i = 0; i < 12; ++i) push(0, 1, false);
                // 后续全部 respawn：每步 1 条 checkpoint.respawned，累计越过 4096 触发预算边界。
                for (std::uint64_t i = 12; i < 3600; ++i) push(0, 0, true);
            }
            write_file(argv[2], Json{{"inputs", inputs}, {"returnSamples", true}}.dump());
            return 0;
        }
        if (mode == "capture") {
            if (argc != 9) return 3;
            CoreSession session(argv[2]);
            const std::string directory = argv[3];
            const std::string scene_id = argv[4];
            const std::string purpose = argv[5];
            const auto envelope = parse(read_file(argv[6]));
            const std::string label = argv[7];
            const auto request_id = next_id();
            const auto opened = open_project(session, directory, request_id);
            const auto project = opened.at("projectId").get<std::string>();
            const auto head = head_revision(session, project, next_id());
            const Json capture_request = {{"protocolVersion", "1.1"}, {"requestId", next_id()},
                {"op", "snapshot.capture"}, {"projectId", project}, {"expectedRevision", head},
                {"params", {{"purpose", purpose}, {"label", label}}}};
            const auto captured = must_ok(submit(session.core, capture_request.dump()), "capture").at("data");
            close_project(session, project, next_id());
            const Json request = {{"protocolVersion", "gg-scene3d-playtest/1"}, {"requestId", next_id()},
                {"op", "playtest.scene3d.run"},
                {"params", {{"snapshotRef", {{"snapshotId", captured.at("snapshotId")},
                    {"projectId", captured.at("projectId")}, {"branchId", captured.at("branchId")},
                    {"headRevision", captured.at("headRevision")}, {"manifestHash", captured.at("manifestHash")},
                    {"schemaCatalogHash", captured.at("schemaCatalogHash")}}},
                    {"consumerId", captured.at("consumerId")}, {"sceneDocumentId", scene_id},
                    {"inputs", envelope.at("inputs")}, {"returnSamples", envelope.at("returnSamples")}}}};
            write_file(argv[8], request.dump());
            return 0;
        }
        if (mode == "touch-name") {
            if (argc != 5) return 3;
            CoreSession session(argv[2]);
            const auto request_id = next_id();
            const auto opened = open_project(session, std::string(argv[3]), request_id);
            const auto project = opened.at("projectId").get<std::string>();
            // defaultSceneId 不在 project.open 回执里；project.read 的 rootDocuments 才有。
            const Json read_req = {{"protocolVersion", "1.1"}, {"requestId", next_id()}, {"op", "project.read"},
                {"projectId", project}, {"params", Json::object()}};
            const auto scene_id = must_ok(submit(session.core, read_req.dump()), "project.read")
                .at("data").at("rootDocuments").at("defaultSceneId").get<std::string>();
            const auto head = head_revision(session, project, next_id());
            const Json propose = {{"protocolVersion", "1.1"}, {"requestId", next_id()},
                {"op", "document.propose"}, {"projectId", project}, {"expectedRevision", head},
                {"params", {{"operations", Json::array({{{"kind", "set_field"}, {"documentId", scene_id},
                    {"path", "/name"}, {"value", std::string(argv[4])}}})}}}};
            const auto proposal = must_ok(submit(session.core, propose.dump()), "propose").at("data");
            const Json validate = {{"protocolVersion", "1.1"}, {"requestId", next_id()},
                {"op", "document.validate"}, {"projectId", project}, {"expectedRevision", head},
                {"params", {{"proposalId", proposal.at("proposalId")}, {"proposalHash", proposal.at("proposalHash")}}}};
            const auto validated = must_ok(submit(session.core, validate.dump()), "validate").at("data");
            const Json commit = {{"protocolVersion", "1.1"}, {"requestId", next_id()},
                {"op", "document.commit"}, {"projectId", project}, {"expectedRevision", head},
                {"params", {{"proposalId", proposal.at("proposalId")},
                    {"validatedHash", validated.at("validatedHash")}}}};
            must_ok(submit(session.core, commit.dump()), "commit");
            close_project(session, project, next_id());
            return 0;
        }
        if (mode == "run") {
            if (argc != 5) return 3;
            const std::string raw_request = read_file(argv[3]);
            PlaytestServiceRequest request;
            const auto parse_error = parse_playtest_request(raw_request, request);
            if (!parse_error.code.empty()) {
                // 结构与预检错误：仍写出 ok:false 回执（requestId 取请求里的值，缺失为 null）。
                Json request_id = nullptr;
                try { request_id = parse(raw_request).at("requestId"); } catch (const std::exception&) {}
                write_file(argv[4], (Json{{"protocolVersion", "gg-scene3d-playtest/1"}, {"requestId", request_id},
                    {"op", "playtest.scene3d.run"}, {"ok", false}, {"data", nullptr},
                    {"error", {{"code", parse_error.code}, {"messageKey", parse_error.message_key},
                        {"path", parse_error.path.empty() ? Json(nullptr) : Json(parse_error.path)},
                        {"retryable", parse_error.retryable}}}}).dump());
                return 0;
            }
            Store store;
            store.open(argv[2], false, true);
            const Json reference = {{"snapshotId", request.snapshot_ref.snapshot_id},
                {"projectId", request.snapshot_ref.project_id}, {"branchId", request.snapshot_ref.branch_id},
                {"headRevision", request.snapshot_ref.head_revision},
                {"manifestHash", request.snapshot_ref.manifest_hash},
                {"schemaCatalogHash", request.snapshot_ref.schema_catalog_hash}};
            PlaytestSceneBinding binding;
            CompiledScene compiled;
            try {
            SnapshotReadPort port(store, reference, request.consumer_id, [] {});
            // 本开发档只接受任务真实保留的 preview 租约。
            if (port.purpose() != "preview") throw gg::Error("SNAPSHOT_CONSUMER_INVALID");
            const auto& state = port.state();
            const auto asset_versions = state.asset_versions;
            const auto found = state.documents.find(request.scene_document_id);
            if (found == state.documents.end() || found->second.kind != "scene3d" || found->second.schema != 1)
                throw gg::Error("INVALID_REFERENCE");
            binding = PlaytestSceneBinding{found->second.version, found->second.content_hash};
            // 正文经租约通道重读并核内容摘要。
            // document_bytes 返回的就是 body 本身；哈希已在 port 内核验。
            const Json author_body = parse(port.document_bytes(request.scene_document_id));
            MemoryResources resources;
            for (const auto& resource : author_body.at("resources")) {
                const auto id = resource.at("id").get<std::string>();
                const auto asset = asset_versions.contains(id)
                    ? asset_versions.at(id) : throw gg::Error("SCENE3D_RESOURCE_MISSING");
                if (asset.version != text(resource.at("version")) || asset.content_hash != text(resource.at("sha256")) ||
                    std::to_string(asset.bytes) != text(resource.at("bytes")) ||
                    asset.media_type != text(resource.at("mediaType")))
                    throw gg::Error("SCENE3D_RESOURCE_HASH");
                const auto content = resource.at("sha256").get<std::string>();
                ResourceBlob blob;
                std::uint64_t offset = 0;
                while (offset < asset.bytes) {
                    const auto chunk = port.read_blob(content, offset, 1048576);
                    blob.bytes.insert(blob.bytes.end(), chunk.begin(), chunk.end());
                    offset += chunk.size();
                }
                resources.add(id, std::move(blob));
            }
            compiled = compile_scene(author_body, resources);
            } catch (const gg::Error& store_error) {
                std::cerr << "store phase error: " << store_error.code << "\n";
                throw;
            } // 只读视图在此关闭，运行代不持有 SQLite。
            const bool profile_verified = scene3d_model::available();
            const auto underscore = std::string(gg_compiler_build).rfind('-');
            const std::string runtime_build_hash = "sha256:" + std::string(gg_compiler_build).substr(underscore + 1);
            const auto response = run_playtest_service(request, binding, compiled,
                PlaytestRuntimeIdentity{runtime_build_hash, profile_verified});
            write_file(argv[4], response.dump());
            return 0;
        }
        std::cerr << "unknown mode\n";
        return 3;
    } catch (const gg::Error& error) {
        std::cerr << "error: " << error.code << '\n';
        return 5;
    } catch (const std::exception& error) {
        std::cerr << "error: " << error.what() << '\n';
        return 4;
    }
}

