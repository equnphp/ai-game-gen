// S-A1-01：通过真实Core任务接口验证局部提案、冲突、采用和原请求恢复。
#include "core/tasks/core.hpp"
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace std::chrono_literals;

namespace {
struct Harness {
    std::string root;
    Core core;
    explicit Harness(std::string root_path) : root(std::move(root_path)), core(root) {}
    Json call(const std::string& op, Json params, const std::string& project = {}, const std::string& revision = {}) {
        Json request = {{"protocolVersion", "1.1"}, {"requestId", random_uuid()}, {"op", op}, {"params", std::move(params)}};
        if (!project.empty()) request["projectId"] = project;
        if (!revision.empty()) request["expectedRevision"] = revision;
        return submit(request);
    }
    Json submit(const Json& request) {
        auto task = std::make_shared<Task>();
        task->input = request.dump();
        task->reservation = 3145728;
        core.enqueue(task);
        for (unsigned attempt = 0; attempt < 2000; ++attempt) {
            const auto state = core.poll(task);
            if (state.at("state") == "SUCCEEDED" || state.at("state") == "FAILED" || state.at("state") == "CANCELLED") {
                auto result = parse(task->result);
                core.release(task);
                return result;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task);
        core.release(task);
        throw std::runtime_error("Core task did not finish");
    }
    Json data(const Json& request) {
        const auto result = submit(request);
        if (!result.at("ok").get<bool>()) throw std::runtime_error("unexpected Core error at " + request.at("op").get<std::string>() + ": " + result.at("error").at("code").get<std::string>());
        return result.at("data");
    }
    std::string error(const Json& request) {
        const auto result = submit(request);
        if (result.at("ok").get<bool>()) throw std::runtime_error("expected Core error");
        return result.at("error").at("code").get<std::string>();
    }
};

Json request(const std::string& op, Json params, const std::string& project = {}, const std::string& revision = {}, const std::string& id = {}) {
    Json value = {{"protocolVersion", "1.1"}, {"requestId", id.empty() ? random_uuid() : id}, {"op", op}, {"params", std::move(params)}};
    if (!project.empty()) value["projectId"] = project;
    if (!revision.empty()) value["expectedRevision"] = revision;
    return value;
}

void check(bool condition, const std::string& message) {
    if (!condition) throw std::runtime_error(message);
}

Json create_project(Harness& harness, const std::string& directory, const std::string& mode = "3d") {
    Json params = {{"directory", directory}, {"name", "S-A1-01 自有工程"}, {"projectId", random_uuid()},
                   {"defaultSceneId", random_uuid()}, {"settingsId", random_uuid()}, {"authoringMode", mode}};
    return harness.data(request("project.create", std::move(params)));
}

Json seed_object(Harness& harness, const Json& project, const Json& object) {
    const auto scene = project.at("entrySceneId").get<std::string>();
    const auto project_id = project.at("projectId").get<std::string>();
    const auto proposal = harness.data(request("document.propose", {{"operations", Json::array({
        {{"kind", "set_field"}, {"documentId", scene}, {"path", "/objects"}, {"value", Json::array({object})}}})}}, project_id, "0"));
    const auto validated = harness.data(request("document.validate", {{"proposalId", proposal.at("proposalId")}, {"proposalHash", proposal.at("proposalHash")}}, project_id, "0"));
    return harness.data(request("document.commit", {{"proposalId", proposal.at("proposalId")}, {"validatedHash", validated.at("validatedHash")}}, project_id, "0"));
}

Json authoring_request(const Json& project, const Json& object, const std::string& revision,
                       const std::string& registry, Json changes, const std::string& id = {}) {
    return request("authoring.change.propose", {{"expectedRegistryHash", registry},
        {"scope", {{"documentIds", Json::array({project.at("entrySceneId")})}, {"objectIds", Json::array({object.at("id")})}}},
        {"changes", std::move(changes)}}, project.at("projectId").get<std::string>(), revision, id);
}
}

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const auto scratch = std::filesystem::absolute(argv[1]) / ("authoring-" + random_uuid());
        std::filesystem::create_directories(scratch);
        Harness harness(scratch.string());
        const auto project = create_project(harness, "A1Core.ggproject");
        const auto scene = project.at("entrySceneId").get<std::string>();
        const auto project_id = project.at("projectId").get<std::string>();
        const auto registry = project.at("schemaCatalogHash").get<std::string>();
        const auto project_read = harness.data(request("project.read", Json::object(), project_id, "0"));
        check(project_read.at("schemaCatalogHash") == registry, "3D project.read registry differs from create receipt");

        Json object = {{"id", random_uuid()}, {"name", "Ground"}, {"kind", "static"},
                       {"transform", {{"translation", Json::array({0, 0, 0})}, {"rotation", Json::array({0, 0, 0, 1})}, {"scale", Json::array({1, 1, 1})}}},
                       {"collider", {{"shape", "box"}, {"size", Json::array({2, 1, 2})}}}};
        const auto seed = seed_object(harness, project, object);
        check(seed.at("revision") == "1", "seed revision");
        const auto object_id = object.at("id").get<std::string>();
        const Json change = {{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "transform/translation"},
                             {"expectedValue", Json::array({0, 0, 0})}, {"value", Json::array({1.5, 2, 3})}, {"unit", "m"}};
        const auto proposed = harness.data(authoring_request(project, object, "1", registry, Json::array({change})));
        check(proposed.at("status") == "proposed", "proposal status");
        check(proposed.at("normalizedOperations").at(0).at("path") == "/objects/0/transform/translation", "objectId was not resolved to array index");
        check(proposed.at("diff").at(0).at("before") == Json::array({0.0, 0.0, 0.0}), "diff before");
        check(proposed.at("diff").at(0).at("after") == Json::array({1.5, 2, 3}), "diff after");
        const auto proposal_id = proposed.at("proposalId").get<std::string>();
        const auto status = harness.data(request("document.proposal.read", {{"proposalId", proposal_id}}, project_id, "1"));
        check(status.at("status") == "proposed" && status.at("validatedHash").is_null(), "proposal.read before validation");
        const auto validated = harness.data(request("document.validate", {{"proposalId", proposal_id}, {"proposalHash", proposed.at("proposalHash")}}, project_id, "1"));
        const auto status_validated = harness.data(request("document.proposal.read", {{"proposalId", proposal_id}}, project_id, "1"));
        check(status_validated.at("status") == "validated" && status_validated.at("validatedHash") == validated.at("validatedHash"), "proposal.read after validation");
        const auto commit_request = request("document.commit", {{"proposalId", proposal_id}, {"validatedHash", validated.at("validatedHash")}}, project_id, "1");
        const auto committed = harness.data(commit_request);
        check(committed.at("durable") == true && committed.at("revision") == "2", "adoption receipt");
        const auto lookup = harness.data(request("request.lookup", {{"targetRequestId", commit_request.at("requestId")}}, project_id, "2"));
        check(lookup.at("status") == "SUCCEEDED" && lookup.at("op") == "document.commit", "commit request.lookup");
        check(harness.data(request("request.lookup", {{"targetRequestId", random_uuid()}}, project_id, "2")).at("status") == "not_found", "unknown request.lookup");

        const auto field_conflict = harness.data(authoring_request(project, object, "2", registry, Json::array({change})));
        check(field_conflict.at("status") == "conflict" && field_conflict.at("proposalId").is_null(), "expectedValue conflict");
        check(field_conflict.at("conflicts").at(0).at("currentValue") == Json::array({1.5, 2, 3}), "expectedValue conflict current value");
        const auto base_request = authoring_request(project, object, "1", registry, Json::array({{{"documentId", scene}, {"objectId", object_id},
            {"fieldPath", "name"}, {"expectedValue", "Ground"}, {"value", "Ground"}}}));
        const auto base_conflict = harness.data(base_request);
        check(base_conflict.at("status") == "conflict" && base_conflict.at("reason") == "BASE_REVISION_MISMATCH", "baseRevision conflict");
        check(harness.data(base_request) == base_conflict, "conflict receipt replay");
        const auto missing_id = random_uuid();
        const auto missing_change = Json{{"documentId", scene}, {"objectId", missing_id},
            {"fieldPath", "name"}, {"expectedValue", "Ground"}, {"value", "Ground"}};
        const auto object_conflict = harness.data(request("authoring.change.propose", {{"expectedRegistryHash", registry},
            {"scope", {{"documentIds", Json::array({scene})}, {"objectIds", Json::array({object_id, missing_id})}}},
            {"changes", Json::array({missing_change})}}, project_id, "2"));
        check(object_conflict.at("status") == "conflict" && object_conflict.at("reason") == "OBJECT_NOT_FOUND", "objectId conflict");
        check(harness.error(authoring_request(project, object, "2", registry, Json::array({missing_change}))) == "INVALID_REFERENCE", "out-of-scope objectId");

        const auto node_scope_request = request("authoring.change.propose", {{"expectedRegistryHash", registry},
            {"scope", {{"documentIds", Json::array({scene})}, {"nodeIds", Json::array({random_uuid()})}}},
            {"changes", Json::array({change})}}, project_id, "2");
        check(harness.error(node_scope_request) == "UNSUPPORTED_SCHEMA", "nonempty nodeIds rejected");

        const Json sequential_one = {{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "transform/translation"},
            {"expectedValue", Json::array({1.5, 2, 3})}, {"value", Json::array({2, 2, 3})}, {"unit", "m"}};
        const Json sequential_two = {{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "transform/translation"},
            {"expectedValue", Json::array({2, 2, 3})}, {"value", Json::array({3, 2, 3})}, {"unit", "m"}};
        const auto sequential = harness.data(authoring_request(project, object, "2", registry, Json::array({sequential_one, sequential_two})));
        check(sequential.at("normalizedOperations").size() == 2, "sequential changes preserved");
        check(sequential.at("diff").at(0).at("before") == Json::array({1.5, 2, 3}) &&
              sequential.at("diff").at(0).at("after") == Json::array({3, 2, 3}), "sequential diff uses original before and final after");

        Json replacement = object;
        replacement["transform"]["translation"] = Json::array({9, 9, 9});
        const Json current_objects = harness.data(request("document.read", {{"documentId", scene}}, project_id, "2")).at("body").at("objects");
        const Json replace_objects = {{"documentId", scene}, {"fieldPath", "objects"}, {"expectedValue", current_objects}, {"value", Json::array({replacement})}};
        const Json after_replace = {{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "transform/translation"},
            {"expectedValue", Json::array({9, 9, 9})}, {"value", Json::array({4, 4, 4})}, {"unit", "m"}};
        const auto replaced = harness.data(authoring_request(project, object, "2", registry, Json::array({replace_objects, after_replace})));
        check(replaced.at("normalizedOperations").at(1).at("path") == "/objects/0/transform/translation", "sequential parent replacement resolves object UUID in candidate");
        check(replaced.at("diff").at(1).at("before") == Json::array({1.5, 2, 3}) &&
              replaced.at("diff").at(1).at("after") == Json::array({4, 4, 4}), "parent replacement diff before/after");

        const auto unit_change = Json{{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "transform/translation"},
            {"expectedValue", Json::array({1.5, 2, 3})}, {"value", Json::array({2, 2, 3})}, {"unit", "cm"}};
        check(harness.error(authoring_request(project, object, "2", registry, Json::array({unit_change}))) == "UNIT_MISMATCH", "unit mismatch");
        const auto registry_change = Json{{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "name"},
            {"expectedValue", "Ground"}, {"value", "Ground"}};
        check(harness.error(authoring_request(project, object, "2", "sha256:0000000000000000000000000000000000000000000000000000000000000000", Json::array({registry_change}))) == "REGISTRY_MISMATCH", "registry mismatch");
        const auto bad_path = Json{{"documentId", scene}, {"objectId", object_id}, {"fieldPath", "id"},
            {"expectedValue", object_id}, {"value", object_id}};
        check(harness.error(authoring_request(project, object, "2", registry, Json::array({bad_path}))) == "INVALID_PATH", "invalid field path");
        Json too_many = Json::array();
        for (unsigned index = 0; index < 65; ++index) too_many.push_back(registry_change);
        check(harness.error(authoring_request(project, object, "2", registry, std::move(too_many))) == "LIMIT_EXCEEDED", "change count limit");

        const auto same_id = random_uuid();
        const auto first_idem = harness.data(authoring_request(project, object, "2", registry, Json::array({registry_change}), same_id));
        check(first_idem.at("status") == "proposed", "idempotent first request");
        Json changed_body = registry_change;
        changed_body["value"] = "Ground2";
        check(harness.error(authoring_request(project, object, "2", registry, Json::array({changed_body}), same_id)) == "IDEMPOTENCY_CONFLICT", "idempotency conflict");
        check(harness.error(request("document.proposal.read", {{"proposalId", random_uuid()}}, project_id, "2")) == "PROPOSAL_EXPIRED", "unknown proposal");

        // 提案建立后推进 head，状态查询必须返回 conflict 而不是旧 proposal 可采用。
        const auto pending = harness.data(authoring_request(project, object, "2", registry, Json::array({registry_change})));
        const auto other_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_field"}, {"documentId", scene}, {"path", "/moveSpeed"}, {"value", 2.5}}})}}, project_id, "2"));
        const auto other_validated = harness.data(request("document.validate", {{"proposalId", other_proposal.at("proposalId")}, {"proposalHash", other_proposal.at("proposalHash")}}, project_id, "2"));
        harness.data(request("document.commit", {{"proposalId", other_proposal.at("proposalId")}, {"validatedHash", other_validated.at("validatedHash")}}, project_id, "2"));
        const auto pending_status = harness.data(request("document.proposal.read", {{"proposalId", pending.at("proposalId")}}, project_id, "3"));
        check(pending_status.at("status") == "conflict", "proposal.read after head change");
        check(pending_status.at("conflicts").at(0).at("objectId") == object_id &&
              pending_status.at("conflicts").at(0).at("fieldPath") == "name", "proposal.read preserves original change identity");

        // 混合文档族的新提案明确拒绝，旧快照仍按最小注册读取。
        const auto mixed_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "create_document"}, {"documentId", random_uuid()}, {"documentKind", "scene"}, {"schemaVersion", 2},
             {"body", {{"name", "MixedScene"}, {"planes", {{random_uuid(), {{"name", "Plane"}, {"baseHeight", 0}}}}}, {"entities", Json::object()}, {"extensions", Json::object()}}}}})}}, project_id, "3"));
        const auto mixed_validated = harness.data(request("document.validate", {{"proposalId", mixed_proposal.at("proposalId")}, {"proposalHash", mixed_proposal.at("proposalHash")}}, project_id, "3"));
        harness.data(request("document.commit", {{"proposalId", mixed_proposal.at("proposalId")}, {"validatedHash", mixed_validated.at("validatedHash")}}, project_id, "3"));
        check(harness.error(authoring_request(project, object, "4", registry, Json::array({registry_change}))) == "UNSUPPORTED_SCHEMA", "mixed document families rejected for new proposals");

        // 旧 scene@2 的对象表是对象而不是数组，确认该分支没有改变旧路径的结果。
        harness.data(request("project.close", Json::object(), project_id, "4"));
        const auto legacy = create_project(harness, "Legacy.ggproject", "2d");
        const auto legacy_scene = legacy.at("entrySceneId").get<std::string>();
        const auto legacy_project = legacy.at("projectId").get<std::string>();
        const auto legacy_initial = harness.data(request("document.read", {{"documentId", legacy_scene}}, legacy_project, "0"));
        const auto entity_id = random_uuid();
        const auto plane_id = legacy_initial.at("body").at("planes").begin().key();
        Json entity = {{"name", "OldEntity"}, {"parentId", nullptr}, {"extensions", Json::object()},
                       {"transform", {{"x", 1}, {"y", 2}, {"rotation", 0}, {"scaleX", 1}, {"scaleY", 1}}},
                       {"spatial", {{"planeId", plane_id}, {"heightOffset", 0},
                                    {"vertical", {{"min", 0}, {"max", 100}}},
                                    {"visualOffset", {{"x", 0}, {"y", 0}}}}},
                       {"components", Json::object()}};
        const auto legacy_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "set_field"}, {"documentId", legacy_scene}, {"path", "/entities"}, {"value", Json::object({{entity_id, entity}})}}})}}, legacy_project, "0"));
        const auto legacy_validated = harness.data(request("document.validate", {{"proposalId", legacy_proposal.at("proposalId")}, {"proposalHash", legacy_proposal.at("proposalHash")}}, legacy_project, "0"));
        harness.data(request("document.commit", {{"proposalId", legacy_proposal.at("proposalId")}, {"validatedHash", legacy_validated.at("validatedHash")}}, legacy_project, "0"));
        const auto legacy_edited = harness.data(request("document.read", {{"documentId", legacy_scene}}, legacy_project, "1"));
        Json expected_legacy = legacy_initial.at("body");
        expected_legacy["entities"][entity_id] = entity;
        check(legacy_edited.at("body").dump() == expected_legacy.dump(), "legacy scene@2 no-array set_field changed bytes");

        harness.data(request("project.close", Json::object(), legacy_project, "1"));
        std::cout << "authoring tests passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}








