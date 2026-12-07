// 3D 数据侧：单对象增删、GLB attach、资源绑定和版本冲突。
#include "core/document/model_v2.hpp"
#include "core/document/scene3d_model.hpp"
#include "core/tasks/core.hpp"
#include "engine3d/scene3d.hpp"
#include "engine3d_fixture.hpp"
#include <chrono>
#include <cstring>
#include <filesystem>
#include <iostream>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace engine3d_test;
using namespace std::chrono_literals;

namespace {
struct Harness {
    std::string root;
    Core core;
    explicit Harness(std::string root_path) : root(std::move(root_path)), core(root) {}
    std::string run(const Json& request) {
        auto task = std::make_shared<Task>();
        task->input = request.dump();
        task->reservation = 3145728;
        core.enqueue(task);
        for (unsigned attempt = 0; attempt < 2000; ++attempt) {
            const auto state = core.poll(task);
            if (state.at("state") == "SUCCEEDED" || state.at("state") == "FAILED" || state.at("state") == "CANCELLED") {
                std::string result = task->result;
                core.release(task);
                return result;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task);
        core.release(task);
        throw std::runtime_error("Core task did not finish");
    }
    Json submit(const Json& request) { return parse(raw(request)); }
    std::string raw(const Json& request) { return run(request); }
    Json data(const Json& request) {
        const auto result = submit(request);
        if (!result.at("ok").get<bool>()) throw std::runtime_error("unexpected Core error at " + request.at("op").get<std::string>() + ": " + result.at("error").dump() + " request=" + request.dump());
        return result.at("data");
    }
    std::string error(const Json& request) {
        const auto result = submit(request);
        if (result.at("ok").get<bool>()) throw std::runtime_error("expected Core error at " + request.at("op").get<std::string>() + " request=" + request.dump());
        return result.at("error").at("code").get<std::string>();
    }
    void upload(const std::string& upload_id, const std::vector<std::uint8_t>& bytes) {
        auto task = std::make_shared<Task>();
        task->work = Work::Upload;
        task->input = upload_id;
        task->offset = 0;
        task->bytes.assign(reinterpret_cast<const char*>(bytes.data()), bytes.size());
        task->reservation = bytes.size() + 4096;
        core.enqueue(task);
        for (unsigned attempt = 0; attempt < 2000; ++attempt) {
            const auto state = core.poll(task);
            if (state.at("state") == "SUCCEEDED" || state.at("state") == "FAILED" || state.at("state") == "CANCELLED") {
                const auto result = parse(task->result);
                core.release(task);
                if (!result.at("ok").get<bool>()) throw std::runtime_error("upload failed: " + result.at("error").at("code").get<std::string>());
                return;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task);
        core.release(task);
        throw std::runtime_error("upload did not finish");
    }
};

Json request(const std::string& op, Json params, const std::string& project = {}, const std::string& revision = {}) {
    Json value = {{"protocolVersion", "1.1"}, {"requestId", random_uuid()}, {"op", op}, {"params", std::move(params)}};
    if (!project.empty()) value["projectId"] = project;
    if (!revision.empty()) value["expectedRevision"] = revision;
    return value;
}

Json create_project(Harness& harness, const std::string& directory, const std::string& authoring_mode = "3d") {
    return harness.data(request("project.create", {{"directory", directory},
        {"name", authoring_mode == "3d" ? "3D 数据侧自有工程" : "音频引用自有工程"},
        {"projectId", random_uuid()}, {"defaultSceneId", random_uuid()}, {"settingsId", random_uuid()}, {"authoringMode", authoring_mode}}));
}

std::string revision(Harness& harness, const std::string& project) {
    return harness.data(request("project.read", Json::object(), project)).at("headRevision");
}

Json upload(Harness& harness, const std::string& project, const std::string& asset_id,
            const std::vector<std::uint8_t>& bytes, const std::string& media_type,
            const std::string& display_name = "cube.glb") {
    const auto hash_value = hash(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size()));
    const auto began = harness.data(request("asset.upload_begin", {{"assetId", asset_id},
        {"byteLength", std::to_string(bytes.size())}, {"mediaType", media_type},
        {"source", {{"kind", "local_file"}, {"displayName", display_name}}},
        {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}}, {"expectedHash", hash_value}}, project));
    harness.upload(began.at("uploadId").get<std::string>(), bytes);
    const auto finished = harness.data(request("asset.upload_finish", {{"uploadId", began.at("uploadId")}}, project));
    check(finished.at("contentHash") == hash_value, "upload content hash");
    return began;
}

// 三个 scene3d 写操作与 authoring.change.propose 共用必填的 expectedRegistryHash。
Json scene_request(const std::string& op, Json params, const std::string& project,
                   const std::string& revision, const std::string& registry) {
    params["expectedRegistryHash"] = registry;
    return request(op, std::move(params), project, revision);
}

Json object() {
    Json result;
    result["id"] = random_uuid();
    result["name"] = "Ground";
    result["kind"] = "static";
    result["transform"]["translation"] = Json::array({0, 0, 0});
    result["transform"]["rotation"] = Json::array({0, 0, 0, 1});
    result["transform"]["scale"] = Json::array({1, 1, 1});
    result["collider"]["shape"] = "box";
    result["collider"]["size"] = Json::array({2, 1, 2});
    return result;
}

Json commit(Harness& harness, const std::string& project, const Json& proposal) {
    const auto validated = harness.data(request("document.validate", {{"proposalId", proposal.at("proposalId")},
        {"proposalHash", proposal.at("proposalHash")}}, project, proposal.at("baseRevision").get<std::string>()));
    return harness.data(request("document.commit", {{"proposalId", proposal.at("proposalId")},
        {"validatedHash", validated.at("validatedHash")}}, project, proposal.at("baseRevision").get<std::string>()));
}

// 直接改写场景资源数组，用来构造版本相同但摘要、字节数或许可不同的已保存资源。
void save_resources(Harness& harness, const std::string& project, const std::string& scene, const Json& resources) {
    const auto proposal = harness.data(request("document.propose", {{"operations", Json::array({
        {{"kind", "set_field"}, {"documentId", scene}, {"path", "/resources"}, {"value", resources}}})}}, project, revision(harness, project)));
    commit(harness, project, proposal);
}

Json scene_resources(Harness& harness, const std::string& project, const std::string& scene) {
    return harness.data(request("document.read", {{"documentId", scene}}, project, revision(harness, project))).at("body").at("resources");
}

std::string sha256_of(const char* text) {
    return hash(std::string_view(text, std::strlen(text)));
}

// 44 字节标准头 + 4 字节 PCM 数据的最小自有 WAV；Core 只登记原始字节，不做解码或转码。
std::vector<std::uint8_t> wav_bytes() {
    const std::vector<std::uint8_t> data = {0x00, 0x00, 0x01, 0x00};
    std::vector<std::uint8_t> wav;
    const auto push = [&wav](const char* label) { wav.insert(wav.end(), label, label + std::strlen(label)); };
    const auto push_u32 = [&wav](std::uint32_t value) {
        for (unsigned shift = 0; shift < 32; shift += 8) wav.push_back(static_cast<std::uint8_t>(value >> shift));
    };
    const auto push_u16 = [&wav](std::uint16_t value) {
        wav.push_back(static_cast<std::uint8_t>(value));
        wav.push_back(static_cast<std::uint8_t>(value >> 8));
    };
    push("RIFF"); push_u32(36 + static_cast<std::uint32_t>(data.size())); push("WAVE");
    push("fmt "); push_u32(16); push_u16(1); push_u16(1); push_u32(8000); push_u32(8000); push_u16(1); push_u16(8);
    push("data"); push_u32(static_cast<std::uint32_t>(data.size()));
    wav.insert(wav.end(), data.begin(), data.end());
    return wav;
}
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const auto scratch = std::filesystem::absolute(argv[1]) / ("asset-" + random_uuid());
        std::filesystem::create_directories(scratch);
        Harness harness(scratch.string());
        // P-4：三条 scene3d 注册的识别、行元数据与写入口径。
        const std::string row_v2 = "sha256:d8bdbfb3ecfe11c85fa115fff96718c2f9c535483b34f6da5faebb43d5ac0c1f";
        const std::string row_d1 = "sha256:9bc8a392b12f3c0085feebbc696074de2b023fc040e50d6ebc18ff41424a36aa";
        const std::string row_a9 = "sha256:a9b772c12d28b6d0d129f11e25d135147a0293287bd58a0ed91eaffca4951fd8";
        check(scene3d_model::bound_registry_hash() == row_v2, "active scene3d registry is the v2 row");
        const auto history_rows = scene3d_model::history_registry_rows();
        check(history_rows.size() == 2 && history_rows.at(0).schema_catalog_hash == row_d1 &&
              history_rows.at(0).resource_validation == "strict_d1" &&
              history_rows.at(1).schema_catalog_hash == row_a9 &&
              history_rows.at(1).resource_validation == "field_units_transition", "two historical scene3d rows validated");
        check(scene3d_model::known_registry_hash(row_d1) && scene3d_model::known_registry_hash(row_a9) &&
              scene3d_model::known_registry_hash(row_v2) && !scene3d_model::known_registry_hash("sha256:" + std::string(64, 'f')),
              "known rows resolve, unknown hash stays unknown");
        check(registry_from_hash(row_d1) == ModelRegistry::scene3d && registry_from_hash(row_a9) == ModelRegistry::scene3d &&
              registry_from_hash(row_v2) == ModelRegistry::scene3d, "three rows resolve to the scene3d registry");
        check(registry_hash(ModelRegistry::scene3d) == row_v2, "writes always use the active registry hash");
        const auto project = create_project(harness, "AssetCore.ggproject");
        const auto project_id = project.at("projectId").get<std::string>();
        const auto scene_id = project.at("entrySceneId").get<std::string>();
        const auto registry_hash = harness.data(request("project.read", Json::object(), project_id)).at("schemaCatalogHash").get<std::string>();
        check(registry_hash == project.at("schemaCatalogHash").get<std::string>(), "create and read expose the same scene3d registry");

        // 新增：成功提案可按原字节重放，同号不同内容按幂等冲突拒绝。
        const auto object_id = random_uuid();
        Json first_object = object();
        first_object["id"] = object_id;
        const auto add_request = scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", first_object}}, project_id, "0", registry_hash);
        const auto added_raw = harness.raw(add_request);
        const auto added = parse(added_raw).at("data");
        check(added.at("objectId") == object_id && added.at("index") == 0 && added.at("status") == "proposed" &&
              added.at("registryHash") == registry_hash, "object add");
        check(harness.raw(add_request) == added_raw, "object add replay returns the original receipt");
        Json tampered_object = object();
        auto tampered_request = scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", tampered_object}}, project_id, "0", registry_hash);
        tampered_request["requestId"] = add_request.at("requestId");
        check(harness.error(tampered_request) == "IDEMPOTENCY_CONFLICT", "same request id with different content");
        // 提案阶段沿用 document.propose 的既有语义：只进易失缓存，持久 requests 表要到 commit 才有记录。
        check(harness.data(request("request.lookup", {{"targetRequestId", add_request.at("requestId")}}, project_id)).at("status") == "not_found", "proposal phase stays volatile");
        commit(harness, project_id, added);
        check(revision(harness, project_id) == "1", "object add commit advances the head");

        // 基线落后与重复 ID 都是可重放的 conflict，不生成提案；连续 8 次冲突后正常新增仍可成功。
        const auto stale = scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", first_object}}, project_id, "0", registry_hash);
        const auto stale_raw = harness.raw(stale);
        const auto stale_data = parse(stale_raw).at("data");
        check(stale_data.at("status") == "conflict" && stale_data.at("reasonCode") == "BASE_REVISION_MISMATCH" &&
              stale_data.at("proposalId").is_null() && stale_data.at("currentRevision") == "1", "base revision conflict");
        check(harness.raw(stale) == stale_raw, "conflict replay returns the original receipt");
        const auto duplicate = harness.data(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", first_object}}, project_id, "1", registry_hash));
        check(duplicate.at("status") == "conflict" && duplicate.at("reasonCode") == "OBJECT_ALREADY_EXISTS" &&
              duplicate.at("proposalId").is_null() && duplicate.at("objectId") == object_id, "duplicate object conflict");
        for (unsigned attempt = 0; attempt < 8; ++attempt) {
            Json extra = object();
            const auto leaked = harness.data(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", extra}}, project_id, "0", registry_hash));
            check(leaked.at("status") == "conflict", "repeated base conflict stays a conflict");
        }
        Json second = object();
        const auto second_id = second.at("id").get<std::string>();
        // 规范化后对象按 UUID 排序，下标取自两个 ID 的实际先后。
        const auto second_index = second_id < object_id ? 0 : 1;
        const auto second_added = harness.data(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", second}}, project_id, "1", registry_hash));
        check(second_added.at("objectId") == second_id && second_added.at("status") == "proposed" && second_added.at("index") == second_index, "conflicts leave no proposal behind");
        commit(harness, project_id, second_added);
        const auto second_removed = harness.data(scene_request("scene3d.object.remove", {{"documentId", scene_id}, {"objectId", second_id}}, project_id, "2", registry_hash));
        check(second_removed.at("removedObjectId") == second_id && second_removed.at("index") == second_index, "object remove");
        commit(harness, project_id, second_removed);

        // 对象引用未登记资源：类型化操作给专用错误码，通用文档路径保留引擎错误码和定位路径。
        Json unregistered = object();
        unregistered["kind"] = "model";
        unregistered["model"]["resourceId"] = random_uuid();
        const auto unregistered_id = unregistered.at("id").get<std::string>();
        try {
            Json scene = harness.data(request("document.read", {{"documentId", scene_id}}, project_id, revision(harness, project_id))).at("body");
            scene["objects"].push_back(unregistered);
            engine3d::normalize_scene(scene);
            throw std::runtime_error("expected SceneError for unregistered resource");
        } catch (const engine3d::SceneError& error) {
            check(error.code == "SCENE3D_RESOURCE_REFERENCE" &&
                  error.path == "#/objects/" + unregistered_id + "/model/resourceId", "unregistered resource keeps code and path");
        }
        const auto scene_now = harness.data(request("document.read", {{"documentId", scene_id}}, project_id, revision(harness, project_id))).at("body");
        Json with_unregistered = scene_now.at("objects");
        with_unregistered.push_back(unregistered);
        check(harness.error(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_field"}, {"documentId", scene_id}, {"path", "/objects"}, {"value", with_unregistered}}})}},
            project_id, revision(harness, project_id))) == "SCENE3D_RESOURCE_REFERENCE", "generic document edit rejects unregistered resource");

        // 请求自身不合法稳定走 error.code，与工程里是否已有同 ID 对象无关。
        Json unknown_object = object();
        unknown_object["unknown"] = 1;
        check(harness.error(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", unknown_object}}, project_id, "3", registry_hash)) == "SCENE3D_SCHEMA", "unknown object field rejected");
        Json missing_model = object();
        missing_model["kind"] = "model";
        check(harness.error(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", missing_model}}, project_id, "3", registry_hash)) == "SCENE3D_SCHEMA", "model kind without model block rejected");
        const auto missing_remove = harness.data(scene_request("scene3d.object.remove", {{"documentId", scene_id}, {"objectId", second_id}}, project_id, "3", registry_hash));
        check(missing_remove.at("status") == "conflict" && missing_remove.at("reasonCode") == "OBJECT_NOT_FOUND", "missing object conflict");
        const auto stale_remove = harness.data(scene_request("scene3d.object.remove", {{"documentId", scene_id}, {"objectId", object_id}}, project_id, "2", registry_hash));
        check(stale_remove.at("status") == "conflict" && stale_remove.at("reasonCode") == "BASE_REVISION_MISMATCH" &&
              stale_remove.at("objectId") == object_id, "remove base revision conflict");
        const std::string wrong_registry = "sha256:" + std::string(64, '0');
        check(harness.error(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", object()}}, project_id, "3", wrong_registry)) == "REGISTRY_MISMATCH", "registry mismatch");
        check(harness.error(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", random_uuid()}}, project_id, "3", wrong_registry)) == "REGISTRY_MISMATCH", "resource registry mismatch");

        // model 对象必须引用已在本场景登记的资源。
        Json model_object;
        model_object["id"] = random_uuid();
        model_object["name"] = "Cube";
        model_object["kind"] = "model";
        model_object["transform"]["translation"] = Json::array({0, 0, 0});
        model_object["transform"]["rotation"] = Json::array({0, 0, 0, 1});
        model_object["transform"]["scale"] = Json::array({1, 1, 1});
        model_object["model"]["resourceId"] = random_uuid();
        check(harness.error(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", model_object}}, project_id, "3", registry_hash)) == "SCENE3D_RESOURCE_MISSING", "model resource missing");

        // assetType 缺省仍为 binary；显式 model 才走 GLB 预检。
        GlbFixture cube = cube_glb();
        const auto bytes = build_glb(cube);
        const auto content_hash = hash(std::string_view(reinterpret_cast<const char*>(bytes.data()), bytes.size()));
        const auto asset_id = random_uuid();
        const auto began = upload(harness, project_id, asset_id, bytes, "model/gltf-binary");
        const auto attached = harness.data(request("asset.attach", {{"uploadId", began.at("uploadId")}, {"assetType", "model"}}, project_id, revision(harness, project_id)));
        check(attached.at("assetId") == asset_id && attached.at("contentHash") == content_hash && attached.at("durable").get<bool>(), "model attach");
        const auto version_id = attached.at("assetVersion").at("versionId").get<std::string>();
        check(attached.at("assetVersion").at("metadata").at("assetType") == "model" && attached.at("glb").at("originalHash") == content_hash &&
              attached.at("glb").at("triangles") == 12, "GLB preflight summary in attach receipt");
        const auto stored = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id)));
        check(stored.at("decodedInfo").at("status") == "preflight" && stored.at("metadata").at("model") == attached.at("glb"), "asset.read reports preflight");
        const std::vector<std::uint8_t> not_glb(32, 'x');
        const auto bad_upload = upload(harness, project_id, random_uuid(), not_glb, "model/gltf-binary", "broken.glb");
        check(harness.error(request("asset.attach", {{"uploadId", bad_upload.at("uploadId")}, {"assetType", "model"}}, project_id, revision(harness, project_id))) == "SCENE3D_GLB_MAGIC", "non-GLB model attach rejected by preflight");

        // 资源绑定：resourceId 取稳定的 assetId，回执带版本、摘要、字节数和许可。
        const auto resource = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(resource.at("resourceId") == asset_id && resource.at("version") == version_id && resource.at("sha256") == content_hash, "resource identity");
        check(resource.at("bytes") == bytes.size() && resource.at("license").at("source") == "cube.glb" &&
              resource.at("license").at("rights") == "self-owned", "resource license and bytes");
        commit(harness, project_id, resource);
        const auto unchanged = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(unchanged.at("status") == "unchanged" && unchanged.at("proposalId").is_null() &&
              unchanged.at("version") == version_id && unchanged.at("sha256") == content_hash, "resource unchanged");
        // 已登记但还没有对象引用的资源必须通过完整校验：这里顺手改场景名并走完 validate → commit。
        const auto named = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_field"}, {"documentId", scene_id}, {"path", "/name"}, {"value", "资源已登记的自有工程"}}})}}, project_id, revision(harness, project_id)));
        commit(harness, project_id, named);
        check(scene_resources(harness, project_id, scene_id).size() == 1, "registered unreferenced resource validates");

        // 同版本但许可、摘要或字节数不同的已保存资源分别给出可区分的 conflict。
        const auto saved = scene_resources(harness, project_id, scene_id);
        Json changed = saved;
        changed.at(0)["license"]["rights"] = "other";
        save_resources(harness, project_id, scene_id, changed);
        const auto license_conflict = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(license_conflict.at("status") == "conflict" && license_conflict.at("reasonCode") == "RESOURCE_LICENSE_MISMATCH" &&
              license_conflict.at("proposalId").is_null(), "resource license conflict");
        changed = saved;
        changed.at(0)["sha256"] = sha256_of("not the asset");
        save_resources(harness, project_id, scene_id, changed);
        const auto hash_conflict = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(hash_conflict.at("status") == "conflict" && hash_conflict.at("reasonCode") == "RESOURCE_HASH_MISMATCH" &&
              hash_conflict.at("proposalId").is_null() && hash_conflict.at("currentSha256") == content_hash, "resource hash conflict");
        changed = saved;
        changed.at(0)["bytes"] = bytes.size() + 1;
        save_resources(harness, project_id, scene_id, changed);
        const auto bytes_conflict = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(bytes_conflict.at("status") == "conflict" && bytes_conflict.at("reasonCode") == "RESOURCE_BYTES_MISMATCH", "resource bytes conflict");
        save_resources(harness, project_id, scene_id, saved);
        check(harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash)).at("status") == "unchanged", "restored resource is unchanged again");

        // 版本不同返回 conflict；带 expectedVersionId 的显式更新才生成提案。
        GlbFixture variant = cube_glb();
        variant.json["asset"]["generator"] = "GameGen self-owned cube v2";
        const auto variant_bytes = build_glb(variant);
        const auto variant_hash = hash(std::string_view(reinterpret_cast<const char*>(variant_bytes.data()), variant_bytes.size()));
        const auto variant_upload = upload(harness, project_id, random_uuid(), variant_bytes, "model/gltf-binary");
        // 替换内容时来源摘要必须随新内容更新；预检摘要由引擎按新字节重新生成。
        Json replacement_metadata = attached.at("assetVersion").at("metadata");
        replacement_metadata["provenance"]["sourceHash"] = variant_hash;
        const auto stale_provenance = harness.error(request("document.propose", {{"operations", Json::array({
            {{"kind", "replace_asset_content"}, {"assetId", asset_id}, {"uploadId", variant_upload.at("uploadId")},
             {"expectedVersionId", version_id}, {"metadata", attached.at("assetVersion").at("metadata")}}})}}, project_id, revision(harness, project_id)));
        check(stale_provenance == "HASH_MISMATCH", "replace keeps provenance bound to the new content");
        const auto replace_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "replace_asset_content"}, {"assetId", asset_id}, {"uploadId", variant_upload.at("uploadId")},
             {"expectedVersionId", version_id}, {"metadata", replacement_metadata}}})}}, project_id, revision(harness, project_id)));
        commit(harness, project_id, replace_proposal);
        const auto changed_asset = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id)));
        check(changed_asset.at("versionId") != version_id && changed_asset.at("contentHash") == variant_hash, "asset version replaced");
        check(changed_asset.at("metadata").at("model").at("originalHash") == variant_hash, "preflight summary follows new version");
        const auto version_conflict = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash));
        check(version_conflict.at("status") == "conflict" && version_conflict.at("reasonCode") == "RESOURCE_VERSION_MISMATCH" &&
              version_conflict.at("proposalId").is_null() && version_conflict.at("expectedVersion") == version_id, "resource version conflict");
        const auto stale_expectation = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id},
            {"expectedVersionId", version_id}}, project_id, revision(harness, project_id), registry_hash));
        check(stale_expectation.at("status") == "conflict" && stale_expectation.at("reasonCode") == "RESOURCE_VERSION_MISMATCH" &&
              stale_expectation.at("currentVersion") == changed_asset.at("versionId"), "resource expected version conflict");
        const auto new_version = changed_asset.at("versionId").get<std::string>();
        const auto update_resource = harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id},
            {"assetId", asset_id}, {"expectedVersionId", new_version}}, project_id, revision(harness, project_id), registry_hash));
        check(update_resource.at("status") == "proposed" && update_resource.at("version") == new_version &&
              update_resource.at("sha256") == variant_hash, "resource update expected version");
        commit(harness, project_id, update_resource);
        check(harness.data(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", asset_id}}, project_id, revision(harness, project_id), registry_hash)).at("status") == "unchanged", "updated resource is unchanged");
        model_object["model"]["resourceId"] = asset_id;
        const auto model_added = harness.data(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", model_object}}, project_id, revision(harness, project_id), registry_hash));
        check(model_added.at("status") == "proposed" && model_added.at("objectId") == model_object.at("id"), "model object references attached resource");
        commit(harness, project_id, model_added);
        // 同一资源可以被多个模型对象实例化。
        Json second_instance = model_object;
        second_instance["id"] = random_uuid();
        second_instance["name"] = "Cube instance";
        second_instance["transform"]["translation"] = Json::array({2, 0, 0});
        const auto instance_added = harness.data(scene_request("scene3d.object.add", {{"documentId", scene_id}, {"object", second_instance}},
            project_id, revision(harness, project_id), registry_hash));
        commit(harness, project_id, instance_added);
        check(harness.data(request("document.read", {{"documentId", scene_id}}, project_id, revision(harness, project_id))).at("body").at("objects").size() == 3, "two model objects share one resource");

        // 只改元数据时预检摘要必须沿用上一版本，不能手改，也不能把 binary 资产改成 model。
        const auto current_metadata = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id))).at("metadata");
        const auto current_version = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id))).at("versionId");
        Json tagged = current_metadata;
        tagged["tags"] = Json::array({"cube"});
        const auto tagged_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_asset_metadata"}, {"assetId", asset_id}, {"expectedVersionId", current_version}, {"metadata", tagged}}})}},
            project_id, revision(harness, project_id)));
        commit(harness, project_id, tagged_proposal);
        check(harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id))).at("metadata").at("tags") == Json::array({"cube"}), "model metadata tags update keeps the preflight summary");
        const auto tagged_version = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id, revision(harness, project_id))).at("versionId");
        Json edited_summary = tagged;
        edited_summary["model"]["triangles"] = 11;
        check(harness.error(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_asset_metadata"}, {"assetId", asset_id}, {"expectedVersionId", tagged_version}, {"metadata", edited_summary}}})}},
            project_id, revision(harness, project_id))) == "HASH_MISMATCH", "hand-edited preflight summary rejected");

        // 旧的 binary 资产不能当场景资源；binary attach 的回执保持逐字节不变。
        const auto binary_bytes = std::vector<std::uint8_t>{'{', '"', 'b', 'i', 'n', 'a', 'r', 'y', '"', ':', 't', 'r', 'u', 'e', '}'};
        const auto binary_id = random_uuid();
        const auto binary_upload = upload(harness, project_id, binary_id, binary_bytes, "application/octet-stream", "old.bin");
        const auto binary_request = request("asset.attach", {{"uploadId", binary_upload.at("uploadId")}}, project_id, revision(harness, project_id));
        const auto binary_raw = harness.raw(binary_request);
        const auto binary_json = parse(binary_raw);
        Json expected_binary = {{"ok", true}, {"requestId", binary_request.at("requestId")}, {"op", "asset.attach"},
            {"data", {{"transactionId", binary_json.at("data").at("transactionId")},
                     {"revision", binary_json.at("data").at("revision")}, {"snapshotId", binary_json.at("data").at("snapshotId")},
                     {"durable", true}, {"assetId", binary_id}, {"contentHash", binary_json.at("data").at("contentHash")}}},
            {"error", nullptr}};
        check(binary_raw == expected_binary.dump(), "binary attach receipt bytes unchanged");
        check(binary_json.at("data").at("contentHash") == hash(std::string_view(reinterpret_cast<const char*>(binary_bytes.data()), binary_bytes.size())), "binary attach content hash");
        check(harness.data(request("asset.read", {{"assetId", binary_id}}, project_id, revision(harness, project_id))).at("decodedInfo").at("status") == "not_decoded", "binary asset stays not decoded");
        check(harness.error(scene_request("scene3d.resource.attach", {{"documentId", scene_id}, {"assetId", binary_id}}, project_id, revision(harness, project_id), registry_hash)) == "UNSUPPORTED_SCHEMA", "binary asset is not a scene resource");
        Json promoted = tagged;
        promoted["name"] = "old.bin";
        promoted["logicalPath"] = "/Imported/" + binary_id;
        promoted["provenance"]["sourceName"] = "old.bin";
        promoted["provenance"]["sourceHash"] = binary_json.at("data").at("contentHash");
        check(harness.error(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_asset_metadata"}, {"assetId", binary_id}, {"expectedVersionId", harness.data(request("asset.read", {{"assetId", binary_id}},
                project_id, revision(harness, project_id))).at("versionId")}, {"metadata", promoted}}})}}, project_id, revision(harness, project_id))) == "HASH_MISMATCH", "binary asset cannot become model without new content");


        // audio/wav 上传在 attach 时登记 audio 分支：只收原始字节与 audio.import 默认设置。
        const auto wav_data = wav_bytes();
        const auto wav_hash = hash(std::string_view(reinterpret_cast<const char*>(wav_data.data()), wav_data.size()));
        const auto wav_id = random_uuid();
        const auto wav_upload = upload(harness, project_id, wav_id, wav_data, "audio/wav", "voice.wav");
        const auto wav_attached = harness.data(request("asset.attach", {{"uploadId", wav_upload.at("uploadId")}}, project_id, revision(harness, project_id)));
        check(wav_attached.at("contentHash") == wav_hash && wav_attached.at("durable").get<bool>(), "audio attach");
        const Json expected_audio_settings = {{"settingsKind", "audio.import"}, {"settingsVersion", 1}, {"values", {
            {"channels", "preserve"}, {"sampleRateHz", Json(nullptr)},
            {"normalize", {{"mode", "none"}, {"peakDb", -1}, {"lufs", -16}}},
            {"codec", "preserve"}, {"quality", 0.8}, {"dither", false}}}};
        const auto wav_read = harness.data(request("asset.read", {{"assetId", wav_id}}, project_id, revision(harness, project_id)));
        const auto& wav_metadata = wav_read.at("metadata");
        check(wav_metadata.at("assetType") == "audio", "audio assetType");
        check(wav_metadata.at("importSettings") == expected_audio_settings, "audio import settings use the registered defaults");
        check(wav_metadata.at("name") == "voice.wav" && wav_metadata.at("logicalPath") == "/Imported/" + wav_id &&
              wav_metadata.at("tags").empty() && wav_metadata.at("favorite") == false, "audio name and logical path");
        check(wav_metadata.at("provenance") == Json({{"sourceKind", "local_file"}, {"sourceName", "voice.wav"},
            {"sourceHash", wav_hash}, {"licenseId", "self-owned"}, {"attribution", ""}, {"commercialUse", "unknown"},
            {"localOnly", true}}), "audio provenance matches the upload source");
        check(wav_read.at("decodedInfo").at("status") == "not_decoded", "audio stays undecoded");
        // 登记形状受 assetMetadata Schema 约束：未知字段必须被拒。
        Json tampered_audio = wav_metadata;
        tampered_audio["unexpected"] = 1;
        check(harness.error(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_asset_metadata"}, {"assetId", wav_id}, {"expectedVersionId", wav_read.at("versionId")}, {"metadata", tampered_audio}}})}},
            project_id, revision(harness, project_id))) == "INVALID_MESSAGE", "audio metadata schema is enforced");
        // expectedHash 与内容不符：finish 直接拒绝，attach 不会发生。
        const auto mismatch_asset = random_uuid();
        const auto mismatch_begin = harness.data(request("asset.upload_begin", {{"assetId", mismatch_asset}, {"byteLength", "3"},
            {"mediaType", "audio/wav"}, {"source", {{"kind", "local_file"}, {"displayName", "broken.wav"}}},
            {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}}, {"expectedHash", sha256_of("not-this")}}, project_id));
        harness.upload(mismatch_begin.at("uploadId").get<std::string>(), std::vector<std::uint8_t>{'w', 'a', 'v'});
        check(harness.error(request("asset.upload_finish", {{"uploadId", mismatch_begin.at("uploadId")}}, project_id)) == "HASH_MISMATCH", "declared hash mismatch rejected before attach");

        harness.data(request("project.close", Json::object(), project_id, revision(harness, project_id)));
        // 重开工程读回：audio 登记与摘要必须持久。
        harness.data(request("project.open", {{"directory", "AssetCore.ggproject"}, {"mode", "read_write"}}));
        const auto wav_reopened = harness.data(request("asset.read", {{"assetId", wav_id}}, project_id, revision(harness, project_id)));
        check(wav_reopened.at("metadata") == wav_metadata && wav_reopened.at("contentHash") == wav_hash, "audio registration survives reopen");
        harness.data(request("project.close", Json::object(), project_id, revision(harness, project_id)));

        // P-3：audio.source@1 的 clip 只接 audio 资产引用（scene@2 / prefab@1，裁定第 1 条）。
        const auto scene2_project = create_project(harness, "AudioSource.ggproject", "2d");
        const auto scene2_project_id = scene2_project.at("projectId").get<std::string>();
        const auto scene2_id = scene2_project.at("entrySceneId").get<std::string>();
        const auto clip_asset = random_uuid();
        const auto clip_upload = upload(harness, scene2_project_id, clip_asset, wav_data, "audio/wav", "voice.wav");
        // 引用目标必须是已登记资产：先 attach，让工程资产表出现 assetType=audio 的条目。
        harness.data(request("asset.attach", {{"uploadId", clip_upload.at("uploadId")}}, scene2_project_id, revision(harness, scene2_project_id)));
        const auto scene_body = harness.data(request("document.read", {{"documentId", scene2_id}}, scene2_project_id, revision(harness, scene2_project_id))).at("body");
        const auto plane_id = scene_body.at("planes").begin().key();
        const auto entity_id = random_uuid();
        const auto component_id = random_uuid();
        const auto entity_with_clip = [&](const Json& clip) {
            return Json{{"name", "Voice"}, {"parentId", nullptr},
                {"transform", {{"x", 0.0}, {"y", 0.0}, {"rotation", 0.0}, {"scaleX", 1.0}, {"scaleY", 1.0}}},
                {"spatial", {{"planeId", plane_id}, {"heightOffset", 0.0},
                    {"vertical", {{"min", -1.0}, {"max", 1.0}}}, {"visualOffset", {{"x", 0.0}, {"y", 0.0}}}}},
                {"components", {{component_id, {{"id", component_id}, {"type", "audio.source"}, {"schemaVersion", 1}, {"enabled", true},
                    {"data", {{"clip", clip}, {"bus", "music"}, {"volume", 0.8}, {"loop", false}, {"playOnStart", true}, {"spatial", false}}}}}}},
                {"extensions", Json::object()}};
        };
        const auto clip_ref = Json{{"kind", "asset"}, {"id", clip_asset}, {"type", "audio"}, {"scopeDocumentId", nullptr}};
        const auto attach_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_field"}, {"documentId", scene2_id}, {"path", "/entities/" + entity_id}, {"value", entity_with_clip(clip_ref)}}})}},
            scene2_project_id, revision(harness, scene2_project_id)));
        commit(harness, scene2_project_id, attach_proposal);
        const auto saved_clip = harness.data(request("document.read", {{"documentId", scene2_id}}, scene2_project_id, revision(harness, scene2_project_id)))
            .at("body").at("entities").at(entity_id).at("components").at(component_id).at("data").at("clip");
        check(saved_clip == clip_ref, "audio clip reference saved");
        const auto clip_refs = harness.data(request("references.read", {{"target", {{"kind", "asset"}, {"id", clip_asset}, {"type", "audio"}, {"scopeDocumentId", nullptr}}},
            {"after", nullptr}, {"limit", 16}}, scene2_project_id, revision(harness, scene2_project_id)));
        check(clip_refs.at("items").size() == 1 && clip_refs.at("items").at(0).at("sourceDocumentId") == scene2_id &&
              clip_refs.at("items").at(0).at("required") == true && clip_refs.at("items").at(0).at("expectedType") == "audio" &&
              clip_refs.at("items").at(0).at("path") == "/entities/" + entity_id + "/components/" + component_id + "/data/clip",
              "clip reference index keeps required and audio expectedType");
        const auto snapshot_id = harness.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "audio-clip-check"}}, scene2_project_id, revision(harness, scene2_project_id))).at("snapshotId").get<std::string>();
        const auto snapshot_clip = harness.data(request("document.read", {{"documentId", scene2_id}, {"snapshotId", snapshot_id}}, scene2_project_id))
            .at("body").at("entities").at(entity_id).at("components").at(component_id).at("data").at("clip");
        check(snapshot_clip == clip_ref, "snapshot keeps the audio clip reference");
        const auto reject_clip = [&](const Json& clip) {
            const auto proposal = harness.data(request("document.propose", {{"operations", Json::array({
                {{"kind", "set_field"}, {"documentId", scene2_id}, {"path", "/entities/" + entity_id}, {"value", entity_with_clip(clip)}}})}},
                scene2_project_id, revision(harness, scene2_project_id)));
            return harness.error(request("document.validate", {{"proposalId", proposal.at("proposalId")},
                {"proposalHash", proposal.at("proposalHash")}}, scene2_project_id, revision(harness, scene2_project_id)));
        };
        check(reject_clip({{"kind", "document"}, {"id", random_uuid()}, {"type", "audio.clip"}, {"scopeDocumentId", nullptr}}) == "INVALID_REFERENCE", "document clip rejected");
        check(reject_clip({{"kind", "entity"}, {"id", entity_id}, {"type", "audio"}, {"scopeDocumentId", scene2_id}}) == "INVALID_REFERENCE", "entity clip rejected");
        check(reject_clip({{"kind", "subobject"}, {"id", plane_id}, {"type", "audio"}, {"scopeDocumentId", scene2_id}}) == "INVALID_REFERENCE", "subobject clip rejected");
        check(reject_clip({{"kind", "asset"}, {"id", clip_asset}, {"type", "audio.clip"}, {"scopeDocumentId", nullptr}}) == "INVALID_REFERENCE", "wrong expected type rejected");
        check(reject_clip(Json(nullptr)) == "INVALID_MESSAGE", "empty clip rejected by schema");
        check(reject_clip({{"kind", "asset"}, {"id", clip_asset}, {"type", "audio"}, {"scopeDocumentId", scene2_id}}) == "INVALID_REFERENCE", "non-null scope rejected");
        const auto not_audio = random_uuid();
        const auto not_audio_upload = upload(harness, scene2_project_id, not_audio, std::vector<std::uint8_t>{'x'}, "application/octet-stream", "notaudio.bin");
        harness.data(request("asset.attach", {{"uploadId", not_audio_upload.at("uploadId")}}, scene2_project_id, revision(harness, scene2_project_id)));
        check(reject_clip({{"kind", "asset"}, {"id", not_audio}, {"type", "audio"}, {"scopeDocumentId", nullptr}}) == "INVALID_REFERENCE", "non-audio asset rejected");
        harness.data(request("project.close", Json::object(), scene2_project_id, revision(harness, scene2_project_id)));
        std::cout << "asset tests passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
