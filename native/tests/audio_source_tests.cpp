// 整段 WAV 正式来源路由：真实 Core 建工程、上传并登记音频资产、写场景、保留快照，再从只读快照编译并与固定向量比对。
#include "artifact/audio/wav_compile.hpp"
#include "engine/catalog.hpp"
#include "core/tasks/core.hpp"
#include "platform/platform.hpp"
#include <chrono>
#include <filesystem>
#include <fstream>
#include <iostream>
#include <iterator>
#include <optional>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace std::chrono_literals;
namespace fs = std::filesystem;

namespace {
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
            std::this_thread::sleep_for(10ms);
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
    // 分块上传走 Core 的二进制任务入口，与编辑器导入资产使用同一条路径。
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
            std::this_thread::sleep_for(10ms);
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
    if (!file) throw std::runtime_error("missing fixture " + path.string());
    return {std::istreambuf_iterator<char>(file), {}};
}

Json xy(double x, double y) { return {{"x", x}, {"y", y}}; }

Json entity(Json components, const std::string& plane) {
    return {{"name", "Sound"}, {"parentId", nullptr}, {"extensions", Json::object()}, {"components", std::move(components)},
        {"transform", {{"x", 0}, {"y", 0}, {"rotation", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"planeId", plane}, {"heightOffset", 0},
                     {"vertical", {{"min", 0}, {"max", 0}}}, {"visualOffset", xy(0, 0)}}}};
}

// 只读打开已关闭的工程并建立快照读取端口。
struct Reader {
    RootGrant root;
    std::unique_ptr<ProjectLocation> location;
    std::shared_ptr<void> fence;
    Store store;
    std::optional<Transaction> transaction;
    explicit Reader(const std::string& scratch) : root(scratch) {
        location = root.current_project_read_only();
        if (!location) throw std::runtime_error("current project is missing");
        fence = location->maintenance_fence(false);
        store.open(location->database, false, true);
        store.verify_structure();
        transaction.emplace(store, Transaction::Access::read);
    }
};

Json snapshot_reference(const Json& snapshot) {
    Json reference = Json::object();
    for (const auto* key : {"projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash"})
        reference[key] = snapshot.at(key);
    return reference;
}
}

int main(int argc, char** argv) {
    if (argc != 3) return 2;
    try {
        const auto scratch = fs::absolute(argv[1]) / ("audio-source-" + random_uuid());
        fs::create_directories(scratch);
        const fs::path vectors = argv[2];
        Harness harness(scratch.string());
        const auto project_id = random_uuid(), settings_id = random_uuid(), default_scene = random_uuid();
        const auto scene_id = random_uuid(), plane = random_uuid(), sound = random_uuid(), camera = random_uuid();
        const auto component_id = random_uuid(), camera_id = random_uuid(), asset_id = random_uuid();
        harness.data(request("project.create", {{"projectId", project_id}, {"name", "Whole-WAV source fixture"},
            {"directory", "audio-source.ggproject"}, {"settingsId", settings_id}, {"defaultSceneId", default_scene}}));
        std::string revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");
        // 上传并登记音频资产：声明内容摘要，分块写入，完成后核对摘要。
        const auto wav = read(vectors / "golden.wav");
        const auto content_hash = hash(wav);
        const auto began = harness.data(request("asset.upload_begin", {{"assetId", asset_id},
            {"byteLength", std::to_string(wav.size())}, {"mediaType", "audio/wav"},
            {"source", {{"kind", "local_file"}, {"displayName", "golden.wav"}}},
            {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}}, {"expectedHash", content_hash}}, project_id));
        harness.upload(began.at("uploadId"), wav);
        const auto finished = harness.data(request("asset.upload_finish", {{"uploadId", began.at("uploadId")}}, project_id));
        check(finished.at("contentHash") == content_hash, "upload content hash");
        harness.data(request("asset.attach", {{"uploadId", began.at("uploadId")}}, project_id, revision));
        revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");
        const auto registered = harness.data(request("asset.read", {{"assetId", asset_id}}, project_id));
        check(registered.at("metadata").at("assetType") == "audio", "audio asset is registered as audio");
        // 场景：一个非空间整段音源加主摄像机。
        const auto author = harness.data(request("document.read", {{"documentId", default_scene}}, project_id));
        Json source = author.at("body");
        source["planes"] = {{plane, {{"name", "Ground"}, {"baseHeight", 0}}}};
        const Json audio_component = {{"id", component_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "audio.source"},
            {"data", {{"clip", {{"kind", "asset"}, {"id", asset_id}, {"type", "audio"}, {"scopeDocumentId", nullptr}}},
                      {"bus", "master"}, {"volume", 0.8}, {"loop", false}, {"playOnStart", true}, {"spatial", false}}}};
        const Json camera_component = {{"id", camera_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "camera2d"},
            {"data", {{"followEntity", nullptr}, {"main", true}, {"projection", "orthographic"},
                      {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}}}};
        source["entities"] = Json::object();
        source["entities"][sound] = entity({{component_id, audio_component}}, plane);
        source["entities"][camera] = entity({{camera_id, camera_component}}, plane);
        const auto proposal = harness.data(request("document.propose", {{"operations", Json::array({
            {{"kind", "create_document"}, {"documentKind", "scene"}, {"schemaVersion", 2},
             {"documentId", scene_id}, {"body", source}}})}}, project_id, revision));
        const auto validated = harness.data(request("document.validate",
            {{"proposalId", proposal.at("proposalId")}, {"proposalHash", proposal.at("proposalHash")}}, project_id, revision));
        const auto committed = harness.data(request("document.commit", {{"proposalId", proposal.at("proposalId")},
            {"validatedHash", validated.at("validatedHash")}}, project_id, revision));
        const auto exported = harness.data(request("snapshot.retain", {{"snapshotId", committed.at("snapshotId")}, {"purpose", "game_export"}}, project_id));
        // 负例用途：同一快照按预览保留时，路由必须拒绝。
        const auto preview = harness.data(request("snapshot.retain", {{"snapshotId", committed.at("snapshotId")}, {"purpose", "preview"}}, project_id));
        harness.data(request("project.close", Json::object(), project_id));

        // 只读重开以工程文件夹为根：与物理开发驱动读取固定快照的入口一致。
        Reader reader((scratch / "audio-source.ggproject").string());
        const auto settings = text(reader.store.scalar("SELECT settings_document_id FROM project WHERE singleton=1"));
        const auto golden = parse(read(vectors / "golden.descriptor.json"));
        // 运行档身份取本构建的音频开发档哈希；cooker 身份取实际执行的可执行文件摘要，与开发驱动一致。
        // 固定向量里的档位与 cooker 身份是合成的，不能用来运行整包。
        const artifact::audio_wav::Binding binding{contracts::audio_profile_hash(), hash(read(fs::absolute(argv[0])))};
        check(!binding.profile_hash.empty(), "audio dev profile hash is compiled in");
        const artifact::audio_wav::Cook cook = [](std::string_view build, std::string_view profile_hash,
                                                   const runtime::WavCookSource& origin, std::string_view bytes) {
            return runtime::cook_whole_wav(build, profile_hash, origin, bytes);
        };
        {
            SnapshotReadPort port(reader.store, snapshot_reference(exported), exported.at("consumerId"), [] {});
            const auto out = artifact::audio_wav::compile_snapshot(port, settings, scene_id, binding, cook, [] {});
            const auto& manifest = out.bundle.manifest;
            check(manifest.at("audio").at("buffers").size() == 1 && manifest.at("audio").at("sources").size() == 1,
                "one buffer and one source");
            const auto& row = manifest.at("audio").at("buffers").at(0);
            // cookKey 含真实资产版本，不能与固定向量比对；缓冲键必须等于规范描述符的摘要。
            check(text(row.at("descriptor").at("cookKey")).starts_with("sha256:"), "cookKey is a digest");
            check(text(row.at("bufferKey")) == hash(text(row.at("descriptor").dump())), "bufferKey is the descriptor digest");
            check(manifest.at("assets").size() == 1 && manifest.at("assets").at(0).at("assetId") == asset_id, "asset row");
            std::size_t pcm_blocks = 0, asset_blocks = 0;
            for (const auto& block : manifest.at("blocks")) {
                if (block.at("purpose") == "audio_pcm") ++pcm_blocks;
                if (block.at("purpose") == "asset") ++asset_blocks;
            }
            check(asset_blocks == 1 && pcm_blocks == golden.at("once").at("chunks").size(), "block purposes");
            // PCM 只取决于 WAV 字节，必须与交接文档固定的 PCM 摘要一致。
            check(text(out.source_closure.at("assets").at(0).at("pcmSha256"))
                      .ends_with("4a7d95ce8adc43b162e8b5365154d8cae815ac3b1b48c0403dcf30cfcea0edf6"),
                "closure carries the fixed pcm digest");
        }
        {
            SnapshotReadPort port(reader.store, snapshot_reference(preview), preview.at("consumerId"), [] {});
            bool rejected = false;
            try {
                (void)artifact::audio_wav::compile_snapshot(port, settings, scene_id, binding, cook, [] {});
            } catch (const Error& error) {
                rejected = error.code == "SNAPSHOT_CONSUMER_INVALID";
            }
            check(rejected, "preview purpose is rejected by the export route");
        }
        std::cout << "audio source ok\n";
        return 0;
    } catch (const Error& error) {
        std::cerr << error.code << '\n';
        return 1;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
