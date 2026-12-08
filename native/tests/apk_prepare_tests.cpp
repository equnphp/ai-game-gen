// APK 主视口首片的固定快照预检：真实 Core 建工程、写场景/输入映射/行为图/导出配置、保留快照，
// 再从只读快照预检并编译。阻断项以 error 级诊断返回；干净场景可编出 APK 触控档的 Bundle。
#include "artifact/apk/prepare.hpp"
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
using artifact::apk_webview::Binding;

namespace {
struct Harness {
    std::string root;
    Core core;
    explicit Harness(std::string root_path) : root(std::move(root_path)), core(root) {}
    Json wait(const std::shared_ptr<Task>& task) {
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
    Json submit(const Json& request) {
        auto task = std::make_shared<Task>();
        task->input = request.dump();
        task->reservation = 3145728;
        core.enqueue(task);
        return wait(task);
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
        const auto result = wait(task);
        if (!result.at("ok").get<bool>()) throw std::runtime_error("asset upload chunk failed");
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
Json reference(const std::string& id, const char* type) {
    return {{"kind", "document"}, {"type", type}, {"id", id}, {"scopeDocumentId", nullptr}};
}
Json component(const std::string& id, const char* type, Json data) {
    return {{"id", id}, {"schemaVersion", 1}, {"enabled", true}, {"type", type}, {"data", std::move(data)}};
}
Json camera(const std::string& id, bool main = true) {
    return component(id, "camera2d", {{"followEntity", nullptr}, {"main", main}, {"projection", "orthographic"},
        {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}});
}
Json controller(const std::string& id, const std::string& map, unsigned player) {
    return component(id, "input.controller", {{"map", reference(map, "input.map")}, {"player", player}, {"enabledWhenPaused", false}});
}
Json behavior(const std::string& id, const std::string& graph) {
    return component(id, "graph.behavior", {{"graph", reference(graph, "graph")}, {"entry", "onTick"}, {"initialVariables", Json::object()}});
}
Json binding_row(const char* device, const char* control, double scale = 1) {
    return {{"device", device}, {"control", control}, {"scale", scale}};
}
Json entity(Json components, const std::string& plane) {
    return {{"name", "Actor"}, {"parentId", nullptr}, {"extensions", Json::object()}, {"components", std::move(components)},
        {"transform", {{"x", 0}, {"y", 0}, {"rotation", 0}, {"scaleX", 1}, {"scaleY", 1}}},
        {"spatial", {{"planeId", plane}, {"heightOffset", 0},
                     {"vertical", {{"min", 0}, {"max", 0}}}, {"visualOffset", {{"x", 0}, {"y", 0}}}}}};
}
Json node(const char* type, Json parameters) {
    return {{"type", type}, {"typeVersion", 1}, {"parameters", std::move(parameters)}, {"position", {{"x", 0}, {"y", 0}}}};
}
Json edge(const char* kind, const char* from, const char* from_port, const char* to, const char* to_port) {
    return {{"kind", kind}, {"from", {{"node", from}, {"port", from_port}}},
            {"to", {{"node", to}, {"port", to_port}}}};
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
    Json reference_value = Json::object();
    for (const auto* key : {"projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash"})
        reference_value[key] = snapshot.at(key);
    return reference_value;
}
// 场景变体：primary=主触点齐备；virtual=混入虚拟控件绑定；keyboard=行为读到的动作只有键盘；
// player1=触点属于玩家 1；none=没有输入与行为图；nocamera=没有主摄像机；h5config=导出配置指向 H5。
struct Built {
    std::string directory, settings, config, scene, map, move, jump;
    Json exported, preview;
};
Built build(const fs::path& scratch, const char* variant) {
    fs::create_directories(scratch);
    const std::string_view mode = variant;
    const bool inputs = mode != "none" && mode != "nocamera";
    Harness harness(scratch.string());
    const auto project_id = random_uuid(), settings_id = random_uuid(), default_scene = random_uuid();
    const auto scene_id = random_uuid(), plane = random_uuid(), actor = random_uuid(), viewer = random_uuid();
    const auto camera_id = random_uuid(), controller_id = random_uuid(), behavior_id = random_uuid();
    const auto map_id = random_uuid(), move = random_uuid(), jump = random_uuid(), graph_id = random_uuid();
    const auto config_id = random_uuid();
    harness.data(request("project.create", {{"projectId", project_id}, {"name", "APK touch fixture"},
        {"directory", "apk-touch.ggproject"}, {"settingsId", settings_id}, {"defaultSceneId", default_scene}}));
    std::string revision = harness.data(request("project.read", Json::object(), project_id)).at("headRevision");
    const auto author = harness.data(request("document.read", {{"documentId", default_scene}}, project_id));
    Json body = author.at("body");
    body["planes"] = {{plane, {{"name", "Ground"}, {"baseHeight", 0}}}};
    Json viewer_components = Json::object(), actor_components = Json::object();
    if (mode != "nocamera") viewer_components[camera_id] = camera(camera_id);
    if (inputs) {
        actor_components[controller_id] = controller(controller_id, map_id, mode == "player1" ? 1 : 0);
        actor_components[behavior_id] = behavior(behavior_id, graph_id);
    }
    body["entities"] = {{viewer, entity(std::move(viewer_components), plane)}, {actor, entity(std::move(actor_components), plane)}};
    Json operations = Json::array();
    const auto create = [&](const char* kind, int schema, const std::string& id, Json document_body) {
        operations.push_back({{"kind", "create_document"}, {"documentKind", kind}, {"schemaVersion", schema},
            {"documentId", id}, {"body", std::move(document_body)}});
    };
    if (inputs) {
        // 行为图实际读取 Move：它是必需输入。Jump 不被读取，只用于验证虚拟控件绑定。
        Json move_bindings = Json::array({binding_row("touch", "primary/position/x"), binding_row("touch", "primary/position/y")});
        if (mode == "keyboard")
            move_bindings = Json::array({binding_row("keyboard", "key/ArrowRight/x", 1), binding_row("keyboard", "key/ArrowLeft/x", -1)});
        Json jump_bindings = Json::array({binding_row("touch", "primary/pressed")});
        if (mode == "virtual") jump_bindings.push_back(binding_row("touch", "virtual/button/pressed"));
        create("input.map", 1, map_id, {{"name", "Controls"}, {"extensions", Json::object()}, {"actions", {
            {move, {{"name", "Move"}, {"valueType", "vec2"}, {"bindings", move_bindings}}},
            {jump, {{"name", "Jump"}, {"valueType", "bool"}, {"bindings", jump_bindings}}}}}});
        const auto tick = random_uuid(), self = random_uuid(), read = random_uuid(), translate = random_uuid();
        create("graph", 1, graph_id, {{"name", "Walk"}, {"graphType", "behavior"}, {"variables", Json::object()},
            {"extensions", Json::object()},
            {"entries", {{"onStart", nullptr}, {"onTick", tick}, {"onInput", nullptr}, {"onSignal", nullptr}}},
            {"nodes", {{tick, node("event.tick", Json::object())}, {self, node("entity.self", Json::object())},
                       {read, node("input.read", {{"action", {{"type", "string"}, {"value", move}}}})},
                       {translate, node("entity.translate", Json::object())}}},
            {"edges", {{random_uuid(), edge("exec", tick.c_str(), "next", translate.c_str(), "in")},
                       {random_uuid(), edge("data", self.c_str(), "value", translate.c_str(), "entity")},
                       {random_uuid(), edge("data", read.c_str(), "value", translate.c_str(), "delta")}}}});
    }
    create("scene", 2, scene_id, std::move(body));
    const bool h5 = mode == "h5config";
    create("project.export", 2, config_id, {{"appDisplayName", "Touch fixture"},
        {"display", {{"fit", "contain"}, {"height", 360}, {"orientation", "auto"}, {"width", 640}}},
        {"entryScene", {{"kind", "document"}, {"type", "scene"}, {"scopeDocumentId", nullptr}, {"id", scene_id}}},
        {"environment", nullptr}, {"identity", {{"appId", "com.aimeta.gamegen.fixture"}, {"packageId", "com.aimeta.gamegen.fixture"},
            {"versionCode", 1}, {"versionName", "1.0"}}}, {"moduleOverrides", Json::object()},
        {"profileId", h5 ? "h5-v1" : "apk-webview-v1"}, {"publicOptions", Json::object()}, {"target", h5 ? "h5" : "apk"}});
    const auto proposal = harness.data(request("document.propose", {{"operations", operations}}, project_id, revision));
    const auto validated = harness.data(request("document.validate",
        {{"proposalId", proposal.at("proposalId")}, {"proposalHash", proposal.at("proposalHash")}}, project_id, revision));
    const auto committed = harness.data(request("document.commit", {{"proposalId", proposal.at("proposalId")},
        {"validatedHash", validated.at("validatedHash")}}, project_id, revision));
    Built out;
    out.exported = harness.data(request("snapshot.retain", {{"snapshotId", committed.at("snapshotId")}, {"purpose", "game_export"}}, project_id));
    out.preview = harness.data(request("snapshot.retain", {{"snapshotId", committed.at("snapshotId")}, {"purpose", "preview"}}, project_id));
    harness.data(request("project.close", Json::object(), project_id));
    out.directory = (scratch / "apk-touch.ggproject").string();
    out.settings = settings_id; out.config = config_id; out.scene = scene_id; out.map = map_id; out.move = move; out.jump = jump;
    return out;
}

Json options(const std::string& config) {
    return {{"targetProfileId", "apk-webview-v1"}, {"targetRulesetHash", artifact::apk_webview::target_ruleset_hash},
        {"exportConfigDocumentId", config}, {"buildType", "debug"}, {"includeSourceMaps", false},
        {"signingCredentialRef", "local-signing:fixture"}};
}
bool has(const Json& diagnostics, const char* code, const std::string& document, const std::string& path) {
    for (const auto& row : diagnostics)
        if (row.at("code") == code && row.at("severity") == "error" && row.at("documentId") == document &&
            row.at("path").is_string() && row.at("path") == path && row.at("messageKey") == std::string("artifact.") + code) return true;
    return false;
}
bool role(const Json& plan, const std::string& document, const char* name) {
    for (const auto& row : plan.at("documents"))
        if (row.at("documentId") == document)
            for (const auto& item : row.at("roles")) if (item == name) return true;
    return false;
}
const artifact::sprite_png::Cook no_cook = [](const Json&, std::string_view, std::string_view, std::string_view) -> artifact::sprite_png::Cooked {
    throw Error("COOK_UNEXPECTED");
};
template<class Work> std::string rejected(Work work) {
    try { work(); } catch (const Error& error) { return error.code; }
    return {};
}
// v2 broker 替身：记录宿主 Cook 收到的四份字节，并按状态决定是否调用 accept。
struct FakeCook {
    std::string descriptor = "{\"cookKey\":\"sha256:abc\"}", pixels = "rgba-bytes", preimage = "{\"recipeVersion\":\"gg-image-rgba8-1\"}";
    std::string request, png, metadata, settings;
    std::string delivered_descriptor, delivered_pixels, delivered_preimage;
    int calls = 0, accept_status = 0, cook_status = 0;
    bool accepted = false;
};
Ggh5Bytes cook_bytes(const std::string& text) {
    return {reinterpret_cast<const std::uint8_t*>(text.data()), static_cast<std::uint32_t>(text.size())};
}
std::string cook_text(Ggh5Bytes bytes) { return {reinterpret_cast<const char*>(bytes.data), bytes.size}; }
// sink 属于 C++ 包装自己的接收状态，替身不读取它；交付内容与状态经 user 指向的替身记录，
// accept 的返回码原样作为 cook 的结果（宿主被拒时不得报告成功）。
int32_t fake_cook(void* user, Ggh5Bytes request, Ggh5Bytes png, Ggh5Bytes metadata, Ggh5Bytes settings,
                  Ggh5WebaudioAccept accept, void* sink) {
    auto* state = static_cast<FakeCook*>(user);
    ++state->calls;
    state->request = cook_text(request);
    state->png = cook_text(png);
    state->metadata = cook_text(metadata);
    state->settings = cook_text(settings);
    if (state->cook_status) return state->cook_status;
    state->delivered_descriptor = state->descriptor;
    state->delivered_pixels = state->pixels;
    state->delivered_preimage = state->preimage;
    const auto status = accept(sink, cook_bytes(state->descriptor), cook_bytes(state->pixels), cook_bytes(state->preimage));
    state->accepted = status == 0;
    return status;
}
} // namespace

int main(int argc, char** argv) {
    if (argc != 2) return 2;
    // 每次运行使用全新目录：Core 不允许在已有工程目录上再次创建。
    const fs::path root = fs::absolute(argv[1]) / ("apk-prepare-" + random_uuid());
    fs::create_directories(root);
    const char* stage = "binding";
    try {
        using artifact::apk_webview::input_format;
        using artifact::apk_webview::profile;
        using artifact::apk_webview::route_id;
        const Binding binding{route_id, artifact::apk_webview::target_ruleset_hash, hash("apk-profile"),
            "gg-game-abi1.1-0123456789abcdef", hash("apk-pair"), artifact::compiler_build, hash("apk-cooker")};
        {
            const Json valid = {{"routeId", route_id}, {"targetRulesetHash", artifact::apk_webview::target_ruleset_hash},
                {"runtimeProfileId", profile}, {"runtimeProfileHash", binding.profile_hash}, {"runtimeBuild", binding.runtime_build},
                {"runtimePairHash", binding.runtime_pair_hash}, {"compilerBuild", binding.compiler_build}, {"cookerBuild", binding.cooker_build}};
            const auto parsed = artifact::apk_webview::parse_binding(valid.dump());
            check(parsed.runtime_pair_hash == binding.runtime_pair_hash && parsed.cooker_build == binding.cooker_build, "binding round trip");
            auto bad = valid; bad.erase("runtimePairHash");
            check(rejected([&] { (void)artifact::apk_webview::parse_binding(bad.dump()); }) == "BINDING_INVALID", "seven fields rejected");
            bad = valid; bad["routeId"] = "gg-h5-graph1-source-2a.dev.1";
            check(rejected([&] { (void)artifact::apk_webview::parse_binding(bad.dump()); }) == "BINDING_INVALID", "foreign route rejected");
            bad = valid; bad["runtimeProfileId"] = "gg-wasm32-graph1-sprite-png-dev-1";
            check(rejected([&] { (void)artifact::apk_webview::parse_binding(bad.dump()); }) == "BINDING_INVALID", "foreign profile rejected");
            bad = valid; bad["compilerBuild"] = "sha256:0000000000000000000000000000000000000000000000000000000000000000";
            check(rejected([&] { (void)artifact::apk_webview::parse_binding(bad.dump()); }) == "COMPILER_BUILD_MISMATCH", "compiler identity bound");
        }
        stage = "cook";
        {
            // v2 把同一保留快照的 Settings2 原字节与 PNG、metadata、request 一并交给宿主，结果原样返回。
            FakeCook fake;
            const GgapkPngBrokerV2 broker{sizeof(GgapkPngBrokerV2), 2, &fake, fake_cook};
            const auto cook = artifact::apk_webview::broker_cook_v2(broker);
            const Json request = {{"source", {{"assetId", "asset"}}}};
            const auto cooked = cook(request, "png-bytes", "metadata-bytes", "settings-bytes");
            check(fake.calls == 1 && fake.accepted && fake.request == request.dump() && fake.png == "png-bytes" &&
                fake.metadata == "metadata-bytes" && fake.settings == "settings-bytes",
                "v2 cook forwards all four byte views: calls=" + std::to_string(fake.calls) + " accepted=" +
                std::to_string(fake.accepted) + " request=[" + fake.request + "] png=[" + fake.png + "] metadata=[" +
                fake.metadata + "] settings=[" + fake.settings + "]");
            check(cooked.descriptor == fake.descriptor && cooked.rgba == fake.pixels && cooked.preimage == fake.preimage &&
                fake.delivered_descriptor == fake.descriptor, "cook returns exactly what accept delivered");
            fake = FakeCook{};
            fake.cook_status = -5;
            check(rejected([&] { (void)cook(request, "png", "metadata", "settings"); }) == "COOK_FAILED", "cook failure is reported");
            // 描述符不是规范 JSON 原字节时 C++ 接收端拒绝，宿主必须把这个失败如实带回。
            fake = FakeCook{};
            fake.descriptor = "{ \"cookKey\": \"sha256:abc\" }";
            check(rejected([&] { (void)cook(request, "png", "metadata", "settings"); }) == "COOK_FAILED", "accept rejection is reported");
            fake = FakeCook{};
            fake.preimage.clear();
            check(rejected([&] { (void)cook(request, "png", "metadata", "settings"); }) == "COOK_FAILED", "empty preimage is rejected");
        }
        stage = "primary";
        const auto primary = build(root / "primary", "primary");
        {
            Reader reader(primary.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(primary.exported), primary.exported.at("consumerId"), [] {});
            auto plan = artifact::apk_webview::prepare(port, primary.settings, options(primary.config), binding, [] {});
            check(plan.diagnostics.empty(), "clean touch scene has no diagnostics: " + plan.diagnostics.dump());
            check(plan.h5_closure.at("format") == input_format && plan.h5_closure.at("routeId") == route_id &&
                plan.h5_closure.at("runtimeProfileId") == profile, "closure carries the route identity");
            check(role(plan.h5_closure, primary.map, "input_map") && role(plan.h5_closure, primary.scene, "entry_scene") &&
                role(plan.h5_closure, primary.config, "export_config"), "closure roles cover input map, entry scene and export config");
            const auto again = artifact::apk_webview::prepare(port, primary.settings, options(primary.config), binding, [] {});
            check(again.hash != plan.hash && again.h5_closure.dump() == plan.h5_closure.dump(), "plan id is fresh while closure is stable");
            const auto out = artifact::apk_webview::compile(port, primary.settings, plan, binding, no_cook, [] {});
            const auto& manifest = out.bundle.manifest;
            check(manifest.at("runtimeProfileId") == profile && manifest.at("runtimeProfileHash") == binding.profile_hash, "bundle carries the APK profile");
            // 包层能力沿冻结的 Bundle1.2 枚举；触控能力由 runtime.describe 在档位层报告。
            check(manifest.at("requiredCapabilities") == Json::array({"graph1.base.v1", "host.io.1.1", "render.webgl1.quad80.v1"}),
                "bundle capabilities stay within the frozen Bundle 1.2 enum");
            check(manifest.at("inputMaps").at(primary.map).at("actions").at(primary.move).at("family") == "position",
                "primary position lowered as the position family");
            check(out.source_closure.at("format") == input_format &&
                out.source_closure.at("sourceClosureHash") == hash(plan.h5_closure.dump()), "compile closure is bound to the precheck");
            auto stale = binding;
            stale.runtime_pair_hash = hash("other-pair");
            check(rejected([&] { (void)artifact::apk_webview::compile(port, primary.settings, plan, stale, no_cook, [] {}); }) == "PLAN_MISMATCH",
                "compile rejects a foreign generation");
            auto bad = options(primary.config);
            bad["targetProfileId"] = "h5-v1";
            check(rejected([&] { (void)artifact::apk_webview::prepare(port, primary.settings, bad, binding, [] {}); }) == "TARGET_PROFILE_UNSUPPORTED",
                "options are closed to the APK profile");
            bad = options(primary.config);
            bad["signingCredentialRef"] = nullptr;
            check(rejected([&] { (void)artifact::apk_webview::prepare(port, primary.settings, bad, binding, [] {}); }) == "TARGET_PROFILE_UNSUPPORTED",
                "signing reference is required");
            SnapshotReadPort preview(reader.store, snapshot_reference(primary.preview), primary.preview.at("consumerId"), [] {});
            check(rejected([&] { (void)artifact::apk_webview::prepare(preview, primary.settings, options(primary.config), binding, [] {}); }) ==
                "SNAPSHOT_CONSUMER_INVALID", "preview purpose rejected");
        }
        stage = "none";
        {
            // 没有必需玩法输入的自动播放内容仍依基础目标规则接收。
            const auto none = build(root / "none", "none");
            Reader reader(none.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(none.exported), none.exported.at("consumerId"), [] {});
            const auto plan = artifact::apk_webview::prepare(port, none.settings, options(none.config), binding, [] {});
            check(plan.diagnostics.empty(), "autoplay content is admitted: " + plan.diagnostics.dump());
            const auto out = artifact::apk_webview::compile(port, none.settings, plan, binding, no_cook, [] {});
            check(out.bundle.manifest.at("scene").at("entities").size() == 2, "autoplay bundle keeps both entities");
        }
        stage = "virtual";
        {
            const auto virtual_scene = build(root / "virtual", "virtual");
            Reader reader(virtual_scene.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(virtual_scene.exported), virtual_scene.exported.at("consumerId"), [] {});
            const auto plan = artifact::apk_webview::prepare(port, virtual_scene.settings, options(virtual_scene.config), binding, [] {});
            check(has(plan.diagnostics, "APK_TOUCH_VIRTUAL_CONTROL_UNSUPPORTED", virtual_scene.map,
                "/actions/" + virtual_scene.jump + "/bindings/1"), "virtual binding is located: " + plan.diagnostics.dump());
            check(plan.diagnostics.size() == 1 && plan.diagnostics.at(0).at("sourceIds") == Json::array({virtual_scene.jump}), "virtual binding names its action");
            check(rejected([&] { (void)artifact::apk_webview::compile(port, virtual_scene.settings, plan, binding, no_cook, [] {}); }) == "PLAN_HAS_ERRORS",
                "blocked plan cannot compile");
        }
        stage = "keyboard";
        {
            const auto keyboard = build(root / "keyboard", "keyboard");
            Reader reader(keyboard.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(keyboard.exported), keyboard.exported.at("consumerId"), [] {});
            const auto plan = artifact::apk_webview::prepare(port, keyboard.settings, options(keyboard.config), binding, [] {});
            check(has(plan.diagnostics, "APK_TOUCH_PRIMARY_REQUIRED", keyboard.map, "/actions/" + keyboard.move), "keyboard-only required input is blocked: " + plan.diagnostics.dump());
            check(plan.diagnostics.size() == 1 && plan.diagnostics.at(0).at("sourceIds") == Json::array({keyboard.move}), "missing touch names the action");
        }
        stage = "player1";
        {
            const auto other = build(root / "player1", "player1");
            Reader reader(other.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(other.exported), other.exported.at("consumerId"), [] {});
            const auto plan = artifact::apk_webview::prepare(port, other.settings, options(other.config), binding, [] {});
            check(has(plan.diagnostics, "APK_TOUCH_PRIMARY_REQUIRED", other.map, "/actions/" + other.move) && plan.diagnostics.size() == 1,
                "another player's touch cannot serve the main viewport: " + plan.diagnostics.dump());
        }
        stage = "nocamera";
        {
            const auto cameraless = build(root / "nocamera", "nocamera");
            Reader reader(cameraless.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(cameraless.exported), cameraless.exported.at("consumerId"), [] {});
            const auto plan = artifact::apk_webview::prepare(port, cameraless.settings, options(cameraless.config), binding, [] {});
            check(has(plan.diagnostics, "CAMERA_MAIN_MISSING", cameraless.scene, "/entities"), "main camera stays required");
        }
        stage = "h5config";
        {
            const auto foreign = build(root / "h5config", "h5config");
            Reader reader(foreign.directory);
            SnapshotReadPort port(reader.store, snapshot_reference(foreign.exported), foreign.exported.at("consumerId"), [] {});
            check(rejected([&] { (void)artifact::apk_webview::prepare(port, foreign.settings, options(foreign.config), binding, [] {}); }) ==
                "EXPORT_CONFIG_MISMATCH", "export config must target the APK profile");
        }
        std::cout << "apk prepare ok\n";
        return 0;
    } catch (const Error& error) {
        std::cerr << stage << ": " << error.code << '\n';
        return 1;
    } catch (const std::exception& error) {
        std::cerr << stage << ": " << error.what() << '\n';
        return 1;
    }
}