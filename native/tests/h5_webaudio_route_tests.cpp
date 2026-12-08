// H5 WebAudio 私有路由端到端：真实 Core 工程/快照 → C++ Artifact prepare/execute → 私有槽落盘。
// 独立 cook broker 在同进程复用 runtime::cook_whole_wav；真实外置 cooker 进程和浏览器出声不在本测试范围。
#include "artifact/audio/wav_compile.hpp"
#include "artifact/build.hpp"
#include "artifact/h5/bridge.h"
#include "engine/audio_wav.hpp"
#include "engine/catalog.hpp"
#include "core/tasks/core.hpp"
#include "platform/platform.hpp"

#include <algorithm>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <map>
#include <memory>
#include <optional>
#include <set>
#include <stdexcept>
#include <string>
#include <thread>
#include <utility>
#include <vector>

using namespace gg;
namespace fs = std::filesystem;

namespace {

constexpr auto route_id = "gg-h5-graph1-webaudio-pcm.dev.1";
constexpr auto webaudio_ruleset = "sha256:fb3de0f761c1ccd51e98f9981ba016912ce325432a6380b991baf3ac230e5074";
constexpr auto png_ruleset = "sha256:72acd8364be28ee1f0ae8b82b844a15ed9086937c4039edcd7dcca1a7d47519c";

struct Harness {
    std::string root;
    Core core;
    explicit Harness(std::string root_path) : root(std::move(root_path)), core(root) {}
    Json submit(const Json& request) {
        auto task = std::make_shared<Task>();
        task->input = request.dump();
        task->reservation = 3145728;
        core.enqueue(task);
        Json result;
        for (unsigned attempt = 0; attempt < 4000; ++attempt) {
            const auto state = core.poll(task);
            if (state.at("state") == "SUCCEEDED" || state.at("state") == "FAILED" || state.at("state") == "CANCELLED") {
                result = parse(task->result);
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        core.release(task);
        if (result.is_null()) throw std::runtime_error("Core task did not finish");
        return result;
    }
    Json data(const Json& request) {
        const auto result = submit(request);
        if (!result.at("ok").get<bool>())
            throw std::runtime_error("unexpected Core error at " + request.at("op").get<std::string>() + ": "
                + result.at("error").at("code").get<std::string>());
        return result.at("data");
    }
    void upload(const std::string& id, const std::string& bytes) {
        auto task = std::make_shared<Task>();
        task->work = Work::Upload;
        task->input = id;
        task->offset = 0;
        task->bytes = bytes;
        task->reservation = bytes.size() + 4096;
        core.enqueue(task);
        Json result;
        for (unsigned attempt = 0; attempt < 4000; ++attempt) {
            const auto state = core.poll(task);
            if (state.at("state") == "SUCCEEDED" || state.at("state") == "FAILED" || state.at("state") == "CANCELLED") {
                result = parse(task->result);
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        core.release(task);
        if (result.is_null() || !result.at("ok").get<bool>()) throw std::runtime_error("asset upload chunk failed");
    }
};

Json request(const std::string& op, Json params, const std::string& project = {}, const std::string& revision = {}) {
    Json value = {{"protocolVersion", "1.1"}, {"requestId", random_uuid()}, {"op", op}, {"params", std::move(params)}};
    if (!project.empty()) value["projectId"] = project;
    if (!revision.empty()) value["expectedRevision"] = revision;
    return value;
}

void check(bool condition, const std::string& message) {
    if (!condition) throw std::runtime_error(message);
}

std::string read(const fs::path& path) {
    std::ifstream file(path, std::ios::binary);
    if (!file) throw std::runtime_error("missing file " + path.string());
    return {std::istreambuf_iterator<char>(file), {}};
}

void write_file(const fs::path& path, const std::string& bytes) {
    std::ofstream file(path, std::ios::binary);
    if (!file) throw std::runtime_error("cannot write " + path.string());
    file << bytes;
}

Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

Json entity(Json components, const std::string& plane) {
    return {{"name", "Entity"}, {"parentId", nullptr}, {"extensions", Json::object()}, {"components", std::move(components)},
        {"transform", {{"x", 0}, {"y", 0}, {"rotation", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"planeId", plane}, {"heightOffset", 0},
                     {"vertical", {{"min", 0}, {"max", 0}}}, {"visualOffset", xy(0, 0)}}}};
}

Json snapshot_reference(const Json& snapshot) {
    Json reference = Json::object();
    for (const auto* key : {"projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash"})
        reference[key] = snapshot.at(key);
    return reference;
}

struct Reader {
    RootGrant root;
    std::unique_ptr<ProjectLocation> location;
    std::shared_ptr<void> fence;
    Store store;
    std::optional<Transaction> transaction;
    explicit Reader(const std::string& scratch) : root(scratch) {
        std::cerr << "[reader] enter\n";
        location = root.current_project_read_only();
        std::cerr << "[reader] location\n";
        fence = location->maintenance_fence(false);
        std::cerr << "[reader] fence\n";
        store.open(location->database, false, true);
        std::cerr << "[reader] store opened\n";
        store.verify_structure();
        std::cerr << "[reader] verified\n";
        transaction.emplace(store, Transaction::Access::read);
        std::cerr << "[reader] transaction\n";
    }
};

enum class Scenario { normal, unsupported_sprite, no_audio };

struct Fixture {
    fs::path root;
    std::string project_root;
    std::string artifact_root;
    std::string settings_id;
    std::string scene_id;
    std::string export_config_id;
    Json exported;
    Json preview;
    std::string wav;
    std::string asset_id;
    std::string asset_version;
    std::string metadata_hash;
};

Json route_request(const std::string& method, Json params, const std::string& request_id = "") {
    return {{"protocolVersion", "1.0"}, {"requestId", request_id.empty() ? random_uuid() : request_id},
            {"method", method}, {"params", std::move(params)}};
}

Json webaudio_options(const std::string& export_config_id, const std::string& ruleset = webaudio_ruleset) {
    return {{"targetProfileId", "h5-v1"}, {"buildType", "debug"}, {"targetRulesetHash", ruleset},
            {"includeSourceMaps", false}, {"signingCredentialRef", nullptr},
            {"exportConfigDocumentId", export_config_id}};
}

struct TestIdentity { std::string profile_hash, cooker_build; };

const TestIdentity& test_identity() {
    static const TestIdentity value = [] {
        const char* profile = std::getenv("GG_H5_PROFILE_HASH");
        const char* cooker = std::getenv("GG_H5_COOKER_BUILD");
        // 同代身份必须成对提供；不设置时保留既有回归夹具身份。
        check((profile == nullptr) == (cooker == nullptr), "profile and cooker identities must be supplied together");
        TestIdentity identity{profile ? profile : hash("webaudio-test-profile"),
                              cooker ? cooker : hash("test-cooker")};
        check(content_hash(identity.profile_hash) && content_hash(identity.cooker_build), "invalid test identity hash");
        return identity;
    }();
    return value;
}

Json binding_json(const std::string& wav_bytes, const std::string& ruleset = webaudio_ruleset) {
    return {{"routeId", route_id}, {"targetRulesetHash", ruleset},
            {"installationProjectionHash", hash(wav_bytes + "/installation-projection")},
            {"buildBindingHash", hash(wav_bytes + "/build-binding")},
            {"compilerBuild", std::string(artifact::compiler_build)},
            {"profileHash", test_identity().profile_hash},
            {"cookerBuild", test_identity().cooker_build}};
}

bool has_exact_keys(const Json& value, const std::vector<std::string>& keys) {
    if (!value.is_object() || value.size() != keys.size()) return false;
    return std::all_of(keys.begin(), keys.end(), [&](const std::string& key) { return value.contains(key); });
}

bool sorted_unique_strings(const Json& values) {
    if (!values.is_array()) return false;
    std::vector<std::string> items;
    for (const auto& value : values) {
        if (!value.is_string()) return false;
        items.push_back(text(value));
    }
    return std::is_sorted(items.begin(), items.end()) && std::adjacent_find(items.begin(), items.end()) == items.end();
}

bool empty_or_missing(const fs::path& path) {
    std::error_code error;
    if (!fs::exists(path, error) || error) return true;
    return fs::is_empty(path, error) && !error;
}

Fixture make_fixture(const fs::path& scratch, Scenario scenario, const std::string& name) {
    const auto root = scratch / name;
    fs::create_directories(root / "private");
    std::cerr << "[fixture " << name << "] begin\n";
    Harness harness(root.string());
    const auto project_id = random_uuid(), settings_id = random_uuid(), default_scene = random_uuid();
    const auto scene_id = random_uuid(), plane = random_uuid(), sound = random_uuid(), camera = random_uuid();
    const auto component_id = random_uuid(), camera_id = random_uuid(), asset_id = random_uuid();
    const auto sprite_entity = random_uuid(), sprite_component = random_uuid(), export_config_id = random_uuid();
    const auto png_id = random_uuid();
    harness.data(request("project.create", {{"projectId", project_id}, {"name", "H5 WebAudio route fixture"},
        {"directory", "route.ggproject"}, {"settingsId", settings_id}, {"defaultSceneId", default_scene}}));
    std::string revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");
    const auto wav = read(scratch / "input-golden.wav");
    const auto wav_hash = hash(wav);
    const auto began = harness.data(request("asset.upload_begin", {{"assetId", asset_id},
        {"byteLength", std::to_string(wav.size())}, {"mediaType", "audio/wav"},
        {"source", {{"kind", "local_file"}, {"displayName", "golden.wav"}}},
        {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}}, {"expectedHash", wav_hash}}, project_id));
    harness.upload(began.at("uploadId"), wav);
    harness.data(request("asset.upload_finish", {{"uploadId", began.at("uploadId")}}, project_id));
    harness.data(request("asset.attach", {{"uploadId", began.at("uploadId")}}, project_id, revision));
    revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");

    if (scenario == Scenario::unsupported_sprite) {
        const auto png = std::string("fake-png-bytes");
        const auto began = harness.data(request("asset.upload_begin", {{"assetId", png_id},
            {"byteLength", std::to_string(png.size())}, {"mediaType", "image/png"},
            {"source", {{"kind", "local_file"}, {"displayName", "sprite.png"}}},
            {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}},
            {"expectedHash", hash(png)}}, project_id));
        harness.upload(began.at("uploadId"), png);
        harness.data(request("asset.upload_finish", {{"uploadId", began.at("uploadId")}}, project_id));
        const Json image_metadata = {{"name", "sprite.png"}, {"logicalPath", "/Imported/" + png_id},
            {"tags", Json::array()}, {"favorite", false}, {"assetType", "image"},
            {"importSettings", {{"settingsKind", "image.default"}, {"settingsVersion", 1},
                                {"values", Json::object()}}},
            {"provenance", {{"sourceKind", "local_file"}, {"sourceName", "sprite.png"},
                            {"sourceHash", hash(png)}, {"licenseId", "self-owned"},
                            {"attribution", ""}, {"commercialUse", "unknown"}, {"localOnly", true}}}};
        const auto image_proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "attach_asset"}, {"uploadId", began.at("uploadId")}, {"metadata", image_metadata}}})}},
            project_id, revision));
        const auto image_validated = harness.data(request("document.validate",
            {{"proposalId", image_proposal.at("proposalId")},
             {"proposalHash", image_proposal.at("proposalHash")}}, project_id, revision));
        harness.data(request("document.commit", {{"proposalId", image_proposal.at("proposalId")},
            {"validatedHash", image_validated.at("validatedHash")}}, project_id, revision));
        revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");
    }

    const auto author = harness.data(request("document.read", {{"documentId", default_scene}}, project_id));
    Json source = author.at("body");
    source["planes"] = {{plane, {{"name", "Ground"}, {"baseHeight", 0}}}};
    Json components = Json::object();
    if (scenario != Scenario::no_audio) {
        components[component_id] = {{"id", component_id}, {"schemaVersion", 1}, {"enabled", true},
            {"type", "audio.source"},
            {"data", {{"clip", {{"kind", "asset"}, {"id", asset_id}, {"type", "audio"}, {"scopeDocumentId", nullptr}}},
                      {"bus", "master"}, {"volume", 0.8}, {"loop", false}, {"playOnStart", true}, {"spatial", false}}}};
    }
    components[camera_id] = {{"id", camera_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "camera2d"},
        {"data", {{"followEntity", nullptr}, {"main", true}, {"projection", "orthographic"},
                  {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}}}};
    if (scenario == Scenario::unsupported_sprite) {
        // 作者模型的 sprite2d 使用版本 1；运行时构件的版本 2 字段不能写入场景文档。
        components[sprite_component] = {{"id", sprite_component}, {"schemaVersion", 1}, {"enabled", true},
            {"type", "sprite2d"},
            {"data", {{"asset", {{"kind", "asset"}, {"type", "image"}, {"id", png_id},
                      {"scopeDocumentId", nullptr}}}, {"anchor", xy(0.5, 0.5)},
                      {"tint", "#ffffffff"}, {"layer", 0}, {"order", 0}, {"flipX", false}, {"flipY", false}}}};
    }
    source["entities"] = Json::object();
    if (scenario != Scenario::no_audio) source["entities"][sound] = entity({{component_id, components.at(component_id)}}, plane);
    source["entities"][camera] = entity({{camera_id, components.at(camera_id)}}, plane);
    if (scenario == Scenario::unsupported_sprite)
        source["entities"][sprite_entity] = entity({{sprite_component, components.at(sprite_component)}}, plane);

    const auto scene_proposal = harness.data(request("document.propose", {{"operations", Json::array({
        {{"kind", "create_document"}, {"documentKind", "scene"}, {"schemaVersion", 2},
         {"documentId", scene_id}, {"body", source}}})}}, project_id, revision));
    const auto scene_validated = harness.data(request("document.validate",
        {{"proposalId", scene_proposal.at("proposalId")}, {"proposalHash", scene_proposal.at("proposalHash")}}, project_id, revision));
    const auto scene_committed = harness.data(request("document.commit", {{"proposalId", scene_proposal.at("proposalId")},
        {"validatedHash", scene_validated.at("validatedHash")}}, project_id, revision));
    revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");

    const Json export_body = {{"appDisplayName", "H5 WebAudio route test"},
        {"display", {{"fit", "contain"}, {"height", 360}, {"orientation", "landscape"}, {"width", 640}}},
        {"entryScene", {{"id", scene_id}, {"kind", "document"}, {"scopeDocumentId", nullptr}, {"type", "scene"}}},
        {"environment", nullptr},
        {"identity", {{"appId", "webaudio-route-test"}, {"packageId", "com.gamegen.webaudio.route"},
                      {"versionCode", 1}, {"versionName", "1.0.0"}}},
        {"moduleOverrides", Json::object()}, {"profileId", "h5-v1"}, {"publicOptions", Json::object()},
        {"target", "h5"}};
    const auto export_proposal = harness.data(request("document.propose", {{"operations", Json::array({
        {{"kind", "create_document"}, {"documentKind", "project.export"}, {"schemaVersion", 2},
         {"documentId", export_config_id}, {"body", export_body}}})}}, project_id, revision));
    const auto export_validated = harness.data(request("document.validate",
        {{"proposalId", export_proposal.at("proposalId")}, {"proposalHash", export_proposal.at("proposalHash")}}, project_id, revision));
    const auto export_committed = harness.data(request("document.commit", {{"proposalId", export_proposal.at("proposalId")},
        {"validatedHash", export_validated.at("validatedHash")}}, project_id, revision));
    const auto exported = harness.data(request("snapshot.retain", {{"snapshotId", export_committed.at("snapshotId")},
        {"purpose", "game_export"}}, project_id));
    const auto preview = harness.data(request("snapshot.retain", {{"snapshotId", export_committed.at("snapshotId")},
        {"purpose", "preview"}}, project_id));
    // 快照作者注册表必须是真实 E；H1 是编译节点目录，历史 D 不能代替 E。
    check(exported.at("schemaCatalogHash") == "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec",
          "fixture must use the public E source registry");
    harness.data(request("project.close", Json::object(), project_id));

    std::cerr << "[fixture " << name << "] read-only reopen\n";
    Reader reader((root / "route.ggproject").string());
    const auto rows = reader.store.query(
        "SELECT asset_version_id,metadata_json FROM asset_versions WHERE asset_id=?", {asset_id});
    std::cerr << "[fixture " << name << "] project closed and reopened\n";
    check(rows.size() == 1, "fixture asset version row");
    const auto asset_version = text(rows[0][0]);
    const auto metadata_hash = hash(text(rows[0][1]));
    check(!asset_version.empty() && !metadata_hash.empty(), "fixture asset identity");
    std::cerr << "[reader] explicit teardown begin\n";
    reader.transaction.reset();
    std::cerr << "[reader] transaction reset\n";
    reader.store.close();
    std::cerr << "[reader] store closed\n";
    reader.fence.reset();
    std::cerr << "[reader] fence reset\n";
    reader.location.reset();
    std::cerr << "[reader] location reset\n";

    Fixture fixture;
    fixture.root = root;
    fixture.project_root = (root / "route.ggproject").string();
    fixture.artifact_root = (root / "private").string();
    fixture.settings_id = settings_id;
    fixture.scene_id = scene_id;
    fixture.export_config_id = export_config_id;
    fixture.exported = exported;
    fixture.preview = preview;
    fixture.wav = wav;
    fixture.asset_id = asset_id;
    fixture.asset_version = asset_version;
    fixture.metadata_hash = metadata_hash;
    std::cerr << "[fixture " << name << "] ready\n";
    return fixture;
}

struct CookState {
    const Fixture* fixture = nullptr;
    Json request;
    unsigned calls = 0;
    int return_code = 0;
    bool duplicate_accept = false;
    bool noncanonical_descriptor = false;
    int duplicate_status = 0;
    GgaContext* reentry_context = nullptr;
    int reentry_status = 0;
    std::string expected_profile_hash, expected_cooker_build;
    std::string error;
};

Ggh5Bytes bytes_view(const std::string& value) {
    Ggh5Bytes bytes{};
    bytes.data = reinterpret_cast<const uint8_t*>(value.data());
    bytes.size = static_cast<std::uint32_t>(value.size());
    return bytes;
}

std::string bytes_value(const Ggh5Bytes& bytes) {
    if (!bytes.data && bytes.size == 0) return {};
    if (!bytes.data) throw std::runtime_error("broker null bytes with nonzero size");
    return {reinterpret_cast<const char*>(bytes.data), bytes.size};
}

int32_t test_cook(void* user, Ggh5Bytes request, Ggh5Bytes wav, Ggh5Bytes metadata,
                  Ggh5WebaudioAccept accept, void* sink) {
    auto* state = static_cast<CookState*>(user);
    if (!state) return -1;
    ++state->calls;
    if (state->return_code != 0) return state->return_code;
    try {
        if (state->reentry_context) {
            // 同一 context 的同步回调不得递归 submit，即使请求本身格式正确。
            const auto nested = route_request("prepare", webaudio_options(state->fixture->export_config_id)).dump();
            state->reentry_status = ggh5_submit_v1(state->reentry_context, nested.data(), static_cast<uint32_t>(nested.size()));
        }
        state->request = parse(bytes_value(request));
        check(has_exact_keys(state->request, {"source", "cookerBuild", "profileHash"}), "cook request exact keys");
        const auto& source = state->request.at("source");
        check(has_exact_keys(source, {"assetId", "assetVersionId", "sourceHash", "sourceBytes", "metadataHash", "mediaType"}),
              "cook source exact keys");
        check(text(source.at("assetId")) == state->fixture->asset_id, "cook source assetId");
        check(text(source.at("assetVersionId")) == state->fixture->asset_version, "cook source version");
        check(text(source.at("sourceHash")) == hash(state->fixture->wav), "cook source hash");
        check(text(source.at("sourceBytes")) == std::to_string(state->fixture->wav.size()), "cook source bytes");
        check(text(source.at("metadataHash")) == state->fixture->metadata_hash, "cook metadata hash");
        check(text(source.at("mediaType")) == "audio/wav", "cook media type");
        check(text(state->request.at("cookerBuild")) == state->expected_cooker_build, "cook cooker identity");
        check(text(state->request.at("profileHash")) == state->expected_profile_hash, "cook profile identity");

        runtime::WavCookSource origin{
            text(source.at("assetId")), text(source.at("assetVersionId")), text(source.at("sourceHash")),
            text(source.at("metadataHash")), bytes_value(metadata),
            std::stoull(text(source.at("sourceBytes")))};
        const auto cooked = runtime::cook_whole_wav(text(state->request.at("cookerBuild")),
            text(state->request.at("profileHash")), origin, bytes_value(wav));
        const auto descriptor = state->noncanonical_descriptor ? cooked.descriptor.dump(2) : cooked.descriptor.dump();
        const int32_t accepted = accept(sink, bytes_view(descriptor), bytes_view(cooked.pcm.pcm),
                                        bytes_view(cooked.preimage));
        if (state->noncanonical_descriptor) return 0;
        check(accepted == 0, "host accepted cooked bytes");
        if (state->duplicate_accept) {
            state->duplicate_status = accept(sink, bytes_view(descriptor), bytes_view(cooked.pcm.pcm),
                                             bytes_view(cooked.preimage));
            // 模拟不可信 broker 忽略第二次回调的拒绝并声称成功。
        }
        return 0;
    } catch (const std::exception& error) {
        state->error = error.what();
        return -9;
    }
}

std::unique_ptr<GgaContext, decltype(&gga_close)> open_context(const Fixture& fixture, const Json& snapshot) {
    const Json config = {{"bridgeVersion", "1.0"},
        {"projectRootUtf8", fixture.project_root},
        {"privateArtifactRootUtf8", fixture.artifact_root},
        {"snapshot", snapshot_reference(snapshot)},
        {"consumerId", text(snapshot.at("consumerId"))}};
    GgaContext* context = nullptr;
    const auto raw = config.dump();
    const auto opened = gga_open(raw.data(), static_cast<std::uint32_t>(raw.size()), &context);
    check(opened == 0 && context != nullptr, "gga_open failed: " + std::to_string(opened));
    return {context, &gga_close};
}

std::string result_raw(GgaContext* context) {
    const auto size = gga_result_size(context);
    check(size > 0, "artifact result is empty");
    std::vector<char> bytes(size);
    const auto copied = gga_result_copy(context, bytes.data(), size);
    check(copied == static_cast<int32_t>(size), "artifact result copy length");
    gga_result_release(context);
    return {bytes.data(), bytes.size()};
}

std::string submit_raw(GgaContext* context, const Json& message) {
    const auto raw = message.dump();
    const auto submitted = ggh5_submit_v1(context, raw.data(), static_cast<std::uint32_t>(raw.size()));
    check(submitted == 0, "ggh5_submit_v1 transport failed: " + std::to_string(submitted));
    return result_raw(context);
}

Json submit(GgaContext* context, const Json& message) {
    return parse(submit_raw(context, message));
}

Json submit_error(GgaContext* context, const Json& message, const char* expected_code) {
    const auto reply = submit(context, message);
    check(reply.at("ok").get<bool>() == false, std::string("expected route error ") + expected_code);
    check(text(reply.at("error").at("code")) == expected_code,
          std::string("expected ") + expected_code + ", observed " + text(reply.at("error").at("code")));
    return reply;
}

Ggh5WebaudioBrokerV1 make_broker(CookState& state) {
    return {sizeof(Ggh5WebaudioBrokerV1), 1, &state, &test_cook};
}

void bind_success(GgaContext* context, const Fixture& fixture, CookState& state) {
    const auto binding = binding_json(fixture.wav);
    state.expected_cooker_build = text(binding.at("cookerBuild"));
    state.expected_profile_hash = text(binding.at("profileHash"));
    const auto raw = binding.dump();
    auto broker = make_broker(state);
    const auto bound = ggh5_webaudio_bind_v1(context, raw.data(), static_cast<std::uint32_t>(raw.size()), &broker);
    check(bound == 0, "valid webaudio binding failed: " + std::to_string(bound));
}

void check_closure(const Json& prepare, const Fixture& fixture) {
    const auto& data = prepare.at("data");
    check(has_exact_keys(data, {"planId", "planHash", "snapshot", "options", "sourceClosure",
                                "sourceClosureHash", "compilerBuild", "diagnostics"}), "prepare data exact fields");
    check(data.at("diagnostics").empty(), "normal route has no diagnostics");
    check(text(data.at("compilerBuild")) == std::string(artifact::compiler_build), "prepare compiler identity");
    check(data.at("snapshot") == snapshot_reference(fixture.exported), "prepare snapshot reference");

    const auto& closure = data.at("sourceClosure");
    check(has_exact_keys(closure, {"format", "snapshot", "settingsId", "exportConfigDocumentId",
                                   "entrySceneId", "documents", "assets"}), "source closure exact fields");
    check(text(closure.at("format")) == "gg-h5-webaudio-source-input/1", "source closure format");
    check(closure.at("snapshot") == snapshot_reference(fixture.exported), "closure snapshot");
    check(text(closure.at("settingsId")) == fixture.settings_id, "closure settings id");
    check(text(closure.at("exportConfigDocumentId")) == fixture.export_config_id, "closure export id");
    check(text(closure.at("entrySceneId")) == fixture.scene_id, "closure entry scene");

    const auto& documents = closure.at("documents");
    check(documents.size() == 3, "closure has settings, export config and scene");
    bool saw_settings = false, saw_export = false, saw_scene = false;
    std::vector<std::string> document_ids;
    for (const auto& row : documents) {
        check(has_exact_keys(row, {"documentId", "kind", "schemaVersion", "versionId", "contentHash", "roles"}),
              "closure document row fields");
        check(sorted_unique_strings(row.at("roles")), "closure roles sorted and unique");
        const auto id = text(row.at("documentId"));
        document_ids.push_back(id);
        saw_settings = saw_settings || (id == fixture.settings_id && row.at("roles") == Json::array({"settings"}));
        saw_export = saw_export || (id == fixture.export_config_id && row.at("roles") == Json::array({"export_config"}));
        saw_scene = saw_scene || (id == fixture.scene_id && row.at("roles") == Json::array({"entry_scene"}));
    }
    check(saw_settings && saw_export && saw_scene, "closure document roles");
    check(std::is_sorted(document_ids.begin(), document_ids.end()), "closure documents sorted by documentId");

    const auto& assets = closure.at("assets");
    check(assets.size() == 1, "closure has exactly one asset");
    const auto& source = assets.at(0);
    check(has_exact_keys(source, {"assetId", "assetVersionId", "sourceHash", "sourceBytes", "metadataHash", "mediaType"}),
          "closure source exact fields");
    check(text(source.at("assetId")) == fixture.asset_id, "closure asset id");
    check(text(source.at("assetVersionId")) == fixture.asset_version, "closure asset version");
    check(text(source.at("sourceHash")) == hash(fixture.wav), "closure source hash");
    check(text(source.at("sourceBytes")) == std::to_string(fixture.wav.size()), "closure source bytes");
    check(text(source.at("metadataHash")) == fixture.metadata_hash, "closure metadata hash");
    check(text(source.at("mediaType")) == "audio/wav", "closure media type");
    check(text(data.at("sourceClosureHash")) == hash(closure.dump()), "closure digest");
}

bool diagnostics_contains(const Json& diagnostics, const char* code) {
    return std::any_of(diagnostics.begin(), diagnostics.end(), [&](const Json& row) {
        return text(row.at("code")) == code;
    });
}

void execute_success(GgaContext* context, const Fixture& fixture, const Json& prepare, CookState& state) {
    const auto& prepared = prepare.at("data");
    check(state.error.empty(), "cook broker error: " + state.error);
    const auto execute_reply = submit(context, route_request("execute", {
        {"planId", prepared.at("planId")}, {"planHash", prepared.at("planHash")}}));
    check(execute_reply.at("ok").get<bool>() == true,
          "execute failed: " + execute_reply.dump() + "; broker=" + state.error);
    const auto& data = execute_reply.at("data");
    check(has_exact_keys(data, {"artifact", "diagnostics", "sourceResultHash"}), "execute data exact fields");
    check(data.at("diagnostics").empty(), "successful execute has no diagnostics");
    const auto& artifact = data.at("artifact");
    check(has_exact_keys(artifact, {"artifactId", "contentHash", "manifestHash", "bytes", "kind"}), "artifact fields");
    check(text(artifact.at("kind")) == "runtime_bundle", "artifact kind");

    const fs::path artifact_dir = fs::path(fixture.artifact_root) / text(artifact.at("artifactId"));
    const auto manifest = read(artifact_dir / "manifest.json");
    check(text(artifact.at("manifestHash")) == hash(manifest), "artifact manifest digest");
    check(text(artifact.at("contentHash")) == hash(manifest), "artifact content digest");
    const auto ready_raw = read(artifact_dir / "ready.json");
    const auto source_result_raw = read(artifact_dir / "source-result.json");
    const auto ready = parse(ready_raw);
    const auto source_result = parse(source_result_raw);
    check(text(ready.at("format")) == "gg-artifact-ready-1", "ready format");
    check(text(ready.at("manifestHash")) == hash(manifest), "ready manifest digest");
    check(text(ready.at("sourceResultHash")) == text(data.at("sourceResultHash")), "ready source result hash");
    check(text(data.at("sourceResultHash")) == hash(source_result_raw), "execute source result digest");

    check(has_exact_keys(source_result, {"format", "snapshot", "settingsId", "exportConfigDocumentId",
                                         "entrySceneId", "documents", "assets"}), "source result exact fields");
    check(text(source_result.at("format")) == "gg-h5-webaudio-source-result/1", "source result format");
    check(source_result.at("documents") == prepare.at("data").at("sourceClosure").at("documents"), "source result documents");
    check(source_result.at("assets").size() == 1, "source result has one asset");
    const auto& cooked_row = source_result.at("assets").at(0);
    check(has_exact_keys(cooked_row, {"source", "bufferKey", "cookKey", "pcmSha256", "pcmBytes"}),
          "cooked asset exact fields");
    check(cooked_row.at("source") == prepare.at("data").at("sourceClosure").at("assets").at(0),
          "source survives prepare/execute unchanged");
    check(text(cooked_row.at("pcmSha256")).starts_with("sha256:"), "pcm digest shape");
    check(text(cooked_row.at("pcmBytes")) == std::to_string(std::stoull(text(cooked_row.at("pcmBytes")))),
          "pcm bytes decimal string");

    Json projected = source_result;
    projected["format"] = "gg-h5-webaudio-source-input/1";
    Json projected_assets = Json::array();
    for (const auto& row : source_result.at("assets")) projected_assets.push_back(row.at("source"));
    projected["assets"] = std::move(projected_assets);
    check(projected.dump() == prepare.at("data").at("sourceClosure").dump(), "source result projects to prepare closure");

    const auto parsed_manifest = parse(manifest);
    check(text(parsed_manifest.at("bundleFormat")) == "gg-runtime-bundle-1.2", "webaudio bundle format");
    check(text(parsed_manifest.at("runtimeProfileId")) == "gg-wasm32-graph1-webaudio-pcm-dev-1", "webaudio profile id");
    check(parsed_manifest.at("runtimeProfileHash") == test_identity().profile_hash, "bound profile hash");
    check(parsed_manifest.at("requiredCapabilities") == Json::array({"audio.io.v1", "host.io.1.1"}),
          "webaudio capabilities");
    check(parsed_manifest.at("audio").at("buffers").size() == 1, "one audio buffer");
    check(parsed_manifest.at("audio").at("sources").size() == 1, "one audio source");
    std::set<std::string> declared_blocks;
    std::uint64_t content_bytes = manifest.size();
    for (const auto& block : parsed_manifest.at("blocks")) {
        const auto purpose = text(block.at("purpose"));
        check(purpose == "asset" || purpose == "graph_ir" || purpose == "audio_pcm", "allowed block purpose");
        const auto key = text(block.at("hash"));
        check(declared_blocks.emplace(key).second, "manifest block is unique");
        const auto bytes = read(artifact_dir / "blocks" / key.substr(7));
        check(hash(bytes) == key && text(block.at("bytes")) == std::to_string(bytes.size()), "block bytes match digest and length");
        content_bytes += bytes.size();
    }
    check(text(artifact.at("bytes")) == std::to_string(content_bytes), "artifact total bytes");
    std::string pcm;
    for (const auto& chunk : parsed_manifest.at("audio").at("buffers").at(0).at("descriptor").at("once").at("chunks")) {
        const auto key = text(chunk.at("block").at("hash"));
        pcm += read(artifact_dir / "blocks" / key.substr(7));
    }
    check(text(cooked_row.at("pcmSha256")) == hash(pcm), "cooked PCM digest matches emitted bytes");
    check(text(cooked_row.at("pcmBytes")) == std::to_string(pcm.size()), "cooked PCM byte count matches emitted bytes");
    std::cout << "[artifact] " << artifact_dir.string() << " profileHash=" << test_identity().profile_hash
              << " cookerBuild=" << test_identity().cooker_build << '\n';
}


} // namespace
int main(int argc, char** argv) {
    if (argc != 3) return 2;
    try {
        const auto scratch = fs::absolute(argv[1]) / ("h5-webaudio-route-" + random_uuid());
        fs::create_directories(scratch);
        const auto wav = read(fs::path(argv[2]) / "golden.wav");
        write_file((scratch / "input-golden.wav").string(), wav);

        // 三类核心夹具：正向、另加启用 sprite2d、没有任何启用 audio.source。
        auto normal = make_fixture(scratch, Scenario::normal, "normal");
        std::cerr << "[main] normal fixture ready\n";
        auto sprite = make_fixture(scratch, Scenario::unsupported_sprite, "unsupported-sprite");
        auto silent = make_fixture(scratch, Scenario::no_audio, "no-audio");

        // 绑定契约负例：null、size/version、键数、身份和哈希形状。
        CookState binding_state;
        binding_state.fixture = &normal;
        {
            auto context = open_context(normal, normal.exported);
            const auto binding = binding_json(normal.wav);
            const auto binding_raw = binding.dump();
            auto broker = make_broker(binding_state);
            check(ggh5_webaudio_bind_v1(nullptr, binding_raw.data(),
                static_cast<std::uint32_t>(binding_raw.size()), &broker) == -1, "null context binding");
            check(ggh5_webaudio_bind_v1(context.get(), nullptr,
                static_cast<std::uint32_t>(binding_raw.size()), &broker) == -1, "null binding");
            check(ggh5_webaudio_bind_v1(context.get(), binding_raw.data(),
                static_cast<std::uint32_t>(binding_raw.size()), nullptr) == -1, "null broker");

            auto bad_size = broker;
            bad_size.size = sizeof(Ggh5WebaudioBrokerV1) - 1;
            check(ggh5_webaudio_bind_v1(context.get(), binding_raw.data(),
                static_cast<std::uint32_t>(binding_raw.size()), &bad_size) == -1, "broker size mismatch");
            auto bad_version = broker;
            bad_version.version = 2;
            check(ggh5_webaudio_bind_v1(context.get(), binding_raw.data(),
                static_cast<std::uint32_t>(binding_raw.size()), &bad_version) == -1, "broker version mismatch");

            auto extra_keys = binding;
            extra_keys["extra"] = 1;
            auto extra_raw = extra_keys.dump();
            check(ggh5_webaudio_bind_v1(context.get(), extra_raw.data(),
                static_cast<std::uint32_t>(extra_raw.size()), &broker) == -3, "binding key count");

            std::vector<std::pair<std::string, int32_t>> rejects;
            for (const auto& [key, value] : std::map<std::string, Json>{
                     {"routeId", "wrong-route"}, {"targetRulesetHash", png_ruleset},
                     {"installationProjectionHash", "not-a-hash"},
                     {"buildBindingHash", "sha256:UPPER"}, {"compilerBuild", "wrong-compiler"},
                     {"profileHash", "webaudio-test-profile"}, {"cookerBuild", "test-cooker"}}) {
                auto bad = binding_json(normal.wav);
                bad[key] = value;
                rejects.emplace_back(bad.dump(), -3);
            }
            for (const auto& [raw_binding, expected] : rejects) {
                const auto rejected = ggh5_webaudio_bind_v1(context.get(), raw_binding.data(),
                    static_cast<std::uint32_t>(raw_binding.size()), &broker);
                check(rejected == expected, "binding rejection returned " + std::to_string(rejected));
            }

            bind_success(context.get(), normal, binding_state);
            auto duplicate_broker = make_broker(binding_state);
            const auto duplicate_binding = binding_json(normal.wav).dump();
            check(ggh5_webaudio_bind_v1(context.get(), duplicate_binding.data(),
                static_cast<std::uint32_t>(duplicate_binding.size()), &duplicate_broker) == -7,
                "duplicate webaudio binding");
        }
        // 首次 submit 与未绑定路线各用独立 context，避免违反绑定先于首次提交的合同。
        {
            auto context = open_context(normal, normal.exported);
            submit_error(context.get(), route_request("prepare",
                webaudio_options(normal.export_config_id)), "AUDIO_ROUTE_UNBOUND");
        }
        {
            CookState state;
            state.fixture = &normal;
            auto context = open_context(normal, normal.exported);
            const std::string malformed = "{";
            check(ggh5_submit_v1(context.get(), malformed.data(), static_cast<std::uint32_t>(malformed.size())) == -1,
                  "malformed first submit must fail");
            auto broker = make_broker(state);
            const auto binding = binding_json(normal.wav).dump();
            check(ggh5_webaudio_bind_v1(context.get(), binding.data(), static_cast<std::uint32_t>(binding.size()),
                  &broker) == -7, "binding after bad first submit must be rejected");
        }

        // 正向 prepare/execute、planHash 负例、幂等与冲突。
        CookState normal_cook;
        normal_cook.fixture = &normal;
        std::string prepare_reply_bytes;
        {
            auto context = open_context(normal, normal.exported);
            bind_success(context.get(), normal, normal_cook);
            auto prepare_request = route_request("prepare", webaudio_options(normal.export_config_id),
                "33333333-3333-4333-8333-000000000001");
            prepare_reply_bytes = submit_raw(context.get(), prepare_request);
            const auto prepare = parse(prepare_reply_bytes);
            check(prepare.at("ok").get<bool>() == true, "normal prepare failed");
            check_closure(prepare, normal);
            const auto repeat_bytes = submit_raw(context.get(), prepare_request);
            const auto repeat = parse(repeat_bytes);
            check(repeat.at("ok").get<bool>() == true, "idempotent prepare failed");
            check(repeat_bytes == prepare_reply_bytes, "same requestId and bytes did not replay reply bytes");

            auto conflicting = prepare_request;
            conflicting["params"]["includeSourceMaps"] = true;
            submit_error(context.get(), conflicting, "REQUEST_ID_CONFLICT");

            const auto& prepared = repeat.at("data");
            submit_error(context.get(), route_request("execute", {
                {"planId", prepared.at("planId")}, {"planHash", hash("wrong-plan-hash")}},
                "33333333-3333-4333-8333-000000000002"), "PLAN_MISMATCH");
            execute_success(context.get(), normal, repeat, normal_cook);
        }
        check(normal_cook.calls == 1, "normal route cooked exactly once");
        check(normal_cook.error.empty(), "normal cook broker error: " + normal_cook.error);
        check(prepare_reply_bytes.size() > 0, "captured prepare reply");

        // preview 用途与 PNG ruleset 分别在 prepare 阶段拒绝。
        {
            CookState state;
            state.fixture = &normal;
            auto context = open_context(normal, normal.preview);
            bind_success(context.get(), normal, state);
            submit_error(context.get(), route_request("prepare",
                webaudio_options(normal.export_config_id)), "SNAPSHOT_CONSUMER_INVALID");
        }
        {
            CookState state;
            state.fixture = &normal;
            auto context = open_context(normal, normal.exported);
            bind_success(context.get(), normal, state);
            submit_error(context.get(), route_request("prepare",
                webaudio_options(normal.export_config_id, png_ruleset)), "TARGET_PROFILE_UNSUPPORTED");
        }

        // 诊断可 prepare，execute 前必须阻断。
        {
            CookState state;
            state.fixture = &sprite;
            auto context = open_context(sprite, sprite.exported);
            bind_success(context.get(), sprite, state);
            const auto prepare = submit(context.get(), route_request("prepare",
                webaudio_options(sprite.export_config_id)));
            check(prepare.at("ok").get<bool>() == true, "sprite diagnostic prepare failed");
            check(diagnostics_contains(prepare.at("data").at("diagnostics"), "H5_COMPONENT_UNSUPPORTED"),
                  "sprite diagnostic is missing");
            const auto& prepared = prepare.at("data");
            submit_error(context.get(), route_request("execute", {
                {"planId", prepared.at("planId")}, {"planHash", prepared.at("planHash")}}), "PLAN_HAS_ERRORS");
            check(state.calls == 0, "failed plan must not call the cook broker");
        }
        {
            CookState state;
            state.fixture = &silent;
            auto context = open_context(silent, silent.exported);
            bind_success(context.get(), silent, state);
            const auto prepare = submit(context.get(), route_request("prepare",
                webaudio_options(silent.export_config_id)));
            check(prepare.at("ok").get<bool>() == true, "missing audio diagnostic prepare failed");
            check(diagnostics_contains(prepare.at("data").at("diagnostics"), "AUDIO_SOURCE_MISSING"),
                  "missing audio diagnostic is absent");
            const auto& prepared = prepare.at("data");
            submit_error(context.get(), route_request("execute", {
                {"planId", prepared.at("planId")}, {"planHash", prepared.at("planHash")}}), "PLAN_HAS_ERRORS");
            check(state.calls == 0, "failed plan must not call the cook broker");
        }

        // cook 拒收时 execute 失败，私有根不得留下 ready 标记。
        {
            auto failed_fixture = normal;
            failed_fixture.artifact_root = (normal.root / "f").string();
            fs::create_directories(failed_fixture.artifact_root);
            CookState state;
            state.fixture = &failed_fixture;
            state.return_code = -9;
            auto context = open_context(failed_fixture, failed_fixture.exported);
            bind_success(context.get(), failed_fixture, state);
            const auto prepare = submit(context.get(), route_request("prepare",
                webaudio_options(normal.export_config_id)));
            check(prepare.at("ok").get<bool>() == true, "cook-failure prepare failed");
            const auto& prepared = prepare.at("data");
            submit_error(context.get(), route_request("execute", {
                {"planId", prepared.at("planId")}, {"planHash", prepared.at("planHash")}}), "COOK_FAILED");
            check(state.calls == 1, "rejected cook was invoked exactly once");
            for (const auto& entry : fs::recursive_directory_iterator(failed_fixture.artifact_root))
                check(entry.path().filename() != "ready.json", "failed cook left a ready marker");
        }

        // 专项对抗场景单独启用，以便先取得主链和普通负例的独立结果。
        if (std::getenv("GG_H5_ADVERSARIAL") != nullptr) {
            for (const int scenario : {0, 1, 2}) {
                const bool duplicate = scenario == 0;
                auto hostile = normal;
                // 输出块文件名含 SHA-256；使用短目录名，避免测试路径碰到 Windows 路径长度上限。
                hostile.artifact_root = (normal.root / (duplicate ? "d" : scenario == 1 ? "n" : "r")).string();
                fs::create_directories(hostile.artifact_root);
                CookState state;
                state.fixture = &hostile;
                state.duplicate_accept = duplicate;
                state.noncanonical_descriptor = scenario == 1;
                auto context = open_context(hostile, hostile.exported);
                if (scenario == 2) state.reentry_context = context.get();
                bind_success(context.get(), hostile, state);
                const auto prepare = submit(context.get(), route_request("prepare", webaudio_options(hostile.export_config_id)));
                check(prepare.at("ok").get<bool>(), "adversarial prepare failed");
                const auto& prepared = prepare.at("data");
                const auto result = submit(context.get(), route_request("execute", {
                    {"planId", prepared.at("planId")}, {"planHash", prepared.at("planHash")}}));
                if (scenario == 2) {
                    check(state.reentry_status == -2, "reentrant submit must return -2, got " + std::to_string(state.reentry_status));
                    check(result.at("ok").get<bool>(), "outer execute failed after rejecting reentrant submit: " + result.dump()
                          + "; broker=" + state.error);
                    continue;
                }
                check(!result.at("ok").get<bool>(), duplicate ? "duplicate accept unexpectedly published" :
                      "noncanonical descriptor unexpectedly published");
                check(text(result.at("error").at("code")) == "COOK_FAILED", "invalid cook must report COOK_FAILED");
                if (duplicate) check(state.duplicate_status != 0, "second accept unexpectedly succeeded");
                for (const auto& entry : fs::recursive_directory_iterator(hostile.artifact_root))
                    check(entry.path().filename() != "ready.json", "invalid cook result left a ready marker");
            }
        }

        std::cout << "h5 webaudio route tests passed\n";
        return 0;
    } catch (const Error& error) {
        std::cerr << error.code << '\n';
        return 1;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
