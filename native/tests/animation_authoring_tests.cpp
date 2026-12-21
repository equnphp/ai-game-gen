// 验证动画作者文档经真实 Core 事务持久化，并保护旧快照及引用完整性。
#include "core/tasks/core.hpp"
#include "core/document/document.hpp"
#include "artifact/animation/sprite_sources.hpp"
#include "engine/catalog.hpp"
#include "engine/resource.hpp"
#include <array>
#include <chrono>
#include <filesystem>
#include <iostream>
#include <numbers>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace std::chrono_literals;
namespace {
void check(bool ok, const std::string& why) { if (!ok) throw std::runtime_error(why); }
Json request(const std::string& op, Json params, const std::string& project = {}, const std::string& rev = {}) {
    Json result = {{"protocolVersion", "1.1"}, {"requestId", random_uuid()}, {"op", op}, {"params", std::move(params)}};
    if (!project.empty()) result["projectId"] = project;
    if (!rev.empty()) result["expectedRevision"] = rev;
    return result;
}
struct Harness {
    Core core;
    explicit Harness(const std::string& root) : core(root) {}
    Json submit(const Json& input) {
        auto task = std::make_shared<Task>(); task->input = input.dump(); task->reservation = 3145728;
        return submit(task);
    }
    Json submit(const std::shared_ptr<Task>& task) {
        core.enqueue(task);
        for (unsigned i = 0; i < 2000; ++i) {
            auto status = core.poll(task);
            if (status.at("state") == "SUCCEEDED" || status.at("state") == "FAILED" || status.at("state") == "CANCELLED") {
                auto value = parse(task->result); core.release(task); return value;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task); core.release(task); throw std::runtime_error("Core task timeout");
    }
    Json data(const Json& input) {
        auto value = submit(input);
        if (!value.at("ok").get<bool>()) throw std::runtime_error(input.at("op").get<std::string>() + ": " + value.at("error").dump());
        return value.at("data");
    }
};
std::string head(Harness& h, const std::string& project) {
    return h.data(request("project.read", Json::object(), project)).at("headRevision");
}
Json validate(Harness& h, const std::string& project, const std::string& rev, const Json& operations) {
    auto proposed = h.data(request("document.propose", {{"operations", operations}}, project, rev));
    auto verified = h.data(request("document.validate", {{"proposalId", proposed.at("proposalId")},
        {"proposalHash", proposed.at("proposalHash")}}, project, rev));
    return {{"proposalId", proposed.at("proposalId")}, {"validatedHash", verified.at("validatedHash")}};
}
Json commit(Harness& h, const std::string& project, const Json& operations) {
    const auto rev = head(h, project);
    auto result = h.data(request("document.commit", validate(h, project, rev, operations), project, rev));
    check(result.at("durable") == true, "事务没有持久化"); return result;
}
void rejected(Harness& h, const std::string& project, const Json& operations, const std::string& why, const std::string& code = {}) {
    const auto rev = head(h, project);
    auto value = h.submit(request("document.propose", {{"operations", operations}}, project, rev));
    if (value.at("ok").get<bool>()) {
        const auto& p = value.at("data");
        value = h.submit(request("document.validate", {{"proposalId", p.at("proposalId")}, {"proposalHash", p.at("proposalHash")}}, project, rev));
    }
    check(!value.at("ok").get<bool>(), why + " 应被拒绝");
    if (!code.empty()) check(value.at("error").at("code") == code, why + " 错误码：" + value.at("error").dump());
    check(head(h, project) == rev, why + " 导致 head 推进");
    // 失败校验保留短期提案；重开隔离各负例，避免命中八项提案上限。
    h.data(request("project.close", Json::object(), project));
    h.data(request("project.open", {{"directory", "Author.ggproject"}, {"mode", "read_write"}}));
    check(head(h, project) == rev, why + " 重开后 head 改变");
}
Json set_field(const std::string& id, const std::string& path, Json value) {
    return {{"kind", "set_field"}, {"documentId", id}, {"path", path}, {"value", std::move(value)}};
}
Json read_doc(Harness& h, const std::string& project, const std::string& id, const std::string& snapshot = {}) {
    Json params = {{"documentId", id}};
    if (!snapshot.empty()) params["snapshotId"] = snapshot;
    return h.data(request("document.read", params, project)).at("body");
}
Json track(const std::string& scene, const std::string& entity) {
    return {{"target", {{"kind", "entity"}, {"id", entity}, {"type", "entity"}, {"scopeDocumentId", scene}}},
            {"path", "/transform/x"}, {"valueType", "f64"},
            {"keys", Json::array({{{"tick", 0}, {"value", {{"type", "f64"}, {"value", 0}}}, {"easing", "linear"}},
                                  {{"tick", 10}, {"value", {{"type", "f64"}, {"value", 10}}}, {"easing", "linear"}}})}};
}

Json snapshot_ref(const Json& receipt) {
    Json result = Json::object();
    for (const auto* field : {"projectId", "branchId", "snapshotId", "headRevision", "manifestHash", "schemaCatalogHash"})
        result[field] = receipt.at(field);
    return result;
}

std::string import_test_sprite(Harness& h, const std::string& project) {
    // 生成的一像素 PNG 通过真实上传和采用事务接入作者工程。
    const auto png = runtime::decode_base64("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAAC0lEQVR4nGP4DwQACfsD/fteaysAAAAASUVORK5CYII=", 68);
    const auto id = random_uuid();
    const auto began = h.data(request("asset.upload_begin", {{"assetId", id}, {"byteLength", std::to_string(png.size())},
        {"mediaType", "image/png"}, {"source", {{"kind", "local_file"}, {"displayName", "sprite.png"}}},
        {"license", {{"identifier", "self-owned"}, {"status", "allowed"}}}, {"expectedHash", hash(png)}}, project));
    const auto upload = text(began.at("uploadId"));
    auto task = std::make_shared<Task>();
    task->work = Work::Upload;
    task->input = upload;
    task->bytes = png;
    task->reservation = png.size() + 4096;
    check(h.submit(task).at("ok") == true, "精灵 PNG 上传失败");
    h.data(request("asset.upload_finish", {{"uploadId", upload}}, project));
    const Json metadata = {{"name", "sprite.png"}, {"logicalPath", "/Imported/" + id},
        {"tags", Json::array()}, {"favorite", false}, {"assetType", "image"},
        {"importSettings", {{"settingsKind", "image.import"}, {"settingsVersion", 1},
            {"values", {{"alphaMode", "straight"}, {"colorSpace", "srgb"}, {"compression", "lossless"},
                {"filter", "nearest"}, {"maxDimension", nullptr}, {"mipmaps", false}, {"pixelsPerMeter", 100}, {"wrap", "clamp"}}}}},
        {"provenance", {{"sourceKind", "local_file"}, {"sourceName", "sprite.png"}, {"sourceHash", hash(png)},
            {"licenseId", "self-owned"}, {"attribution", ""}, {"commercialUse", "unknown"}, {"localOnly", true}}}};
    commit(h, project, Json::array({{{"kind", "attach_asset"}, {"uploadId", upload}, {"metadata", metadata}}}));
    return id;
}
}
int main(int argc, char** argv) {
    if (argc != 2) return 2;
    try {
        const auto dir = std::filesystem::absolute(argv[1]) / ("animation-author-" + random_uuid());
        std::filesystem::create_directories(dir);
        Harness h(dir.string());
        // 无正文的类型查询也必须认出动画文档，不能阻断同目录下的地图等其他文档。
        const auto catalog = h.data(request("schema.catalog.list", {{"after",nullptr},{"limit",100}}));
        const auto clip_info = h.data(request("schema.describe", {{"kind","animation.clip"},{"schemaVersion",1}}));
        check(clip_info.at("schemaHash")==hash(clip_info.at("schemaJson").dump()) &&
              clip_info.at("mutablePaths")==Json::array({"/durationTicks","/events","/loop","/tracks"}) &&
              clip_info.at("referenceRules").size()==2, "动画目录缺少写路径或目标引用");
        int clips=0, maps=0;
        for(const auto& row:catalog.at("items")) {
            if(row.at("kind")=="animation.clip" && row.at("schemaVersion")==1) {
                ++clips;
                check(row.at("schemaHash")==clip_info.at("schemaHash"),"动画目录与描述不一致");
            }
            if(row.at("kind")=="map.navigation" && row.at("schemaVersion")==1)++maps;
        }
        check(clips==1 && maps==1, "动画和地图必须在同一个作者目录中可见");
        auto created = h.data(request("project.create", {{"directory", "Author.ggproject"}, {"name", "动画作者测试"},
            {"projectId", random_uuid()}, {"defaultSceneId", random_uuid()}, {"settingsId", random_uuid()}, {"authoringMode", "2d"}}));
        const std::string project = created.at("projectId"), scene = created.at("entrySceneId");
        const auto roots = h.data(request("project.read", Json::object(), project)).at("rootDocuments");
        const auto settings_id = text(roots.at("settingsId"));
        const auto initial = read_doc(h, project, scene);
        const auto old = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "动画前"}}, project, head(h, project)));
        const std::string old_snapshot = old.at("snapshotId"), old_registry = old.at("schemaCatalogHash");
        const auto& public_e = registry_hash(ModelRegistry::public_offline);
        check(public_e == "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec", "旧 E 登记摘要变化");
        const auto export_config = random_uuid();
        const Json export_body = {{"appDisplayName", "动画兼容验证"},
            {"display", {{"fit", "contain"}, {"height", 360}, {"orientation", "landscape"}, {"width", 640}}},
            {"entryScene", {{"id", scene}, {"kind", "document"}, {"scopeDocumentId", nullptr}, {"type", "scene"}}},
            {"environment", nullptr}, {"identity", {{"appId", "animation-compat"},
                {"packageId", "com.gamegen.animation.compat"}, {"versionCode", 1}, {"versionName", "1.0.0"}}},
            {"moduleOverrides", Json::object()}, {"profileId", "h5-v1"}, {"publicOptions", Json::object()}, {"target", "h5"}};
        commit(h, project, Json::array({{{"kind", "create_document"}, {"documentKind", "project.export"},
            {"schemaVersion", 2}, {"documentId", export_config}, {"body", export_body}}}));
        const auto before_animation = h.data(request("snapshot.capture", {{"purpose", "game_export"}, {"label", "公开 E"}},
            project, head(h, project)));
        check(before_animation.at("schemaCatalogHash") == public_e, "活动动画作者目录改变了旧导出快照");
        const auto plane = initial.at("planes").begin().key();
        const auto entity = random_uuid(), other_entity = random_uuid(), player = random_uuid(), clip = random_uuid();
        Json object = {{"name", "目标"}, {"parentId", nullptr},
            {"transform", {{"x", 0}, {"y", 0}, {"rotation", 0}, {"scaleX", 1}, {"scaleY", 1}}},
            {"spatial", {{"planeId", plane}, {"heightOffset", 0}, {"vertical", {{"min", -1}, {"max", 1}}},
                         {"visualOffset", {{"x", 0}, {"y", 0}}}}}, {"components", Json::object()}, {"extensions", Json::object()}};
        commit(h, project, Json::array({set_field(scene, "/entities/" + entity, object),
                                       set_field(scene, "/entities/" + other_entity, object)}));
        Json clip_body = {{"durationTicks", 10}, {"loop", false}, {"tracks", Json::array({track(scene, entity)})}, {"events", Json::array()}};
        const auto create_clip = [&](const std::string& id, const Json& body) {
            return Json{{"kind", "create_document"}, {"documentId", id}, {"documentKind", "animation.clip"}, {"schemaVersion", 1}, {"body", body}};
        };
        auto bad = clip_body; bad["tracks"][0]["target"]["id"] = random_uuid();
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "不存在的动画目标", "INVALID_REFERENCE");
        bad = clip_body; bad["tracks"][0]["target"]["scopeDocumentId"] = random_uuid();
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "错误场景域", "INVALID_REFERENCE");
        bad = clip_body; bad["tracks"][0]["keys"][1]["tick"] = 0;
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "关键帧非递增");
        bad = clip_body; bad["tracks"][0]["keys"][1]["tick"] = 11;
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "关键帧超过片段时长");
        bad = clip_body; const Json duplicate = bad["tracks"][0]; bad["tracks"].push_back(duplicate);
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "重复动画轨道");
        bad = clip_body; bad["tracks"][0]["path"] = "/transform/scaleX";
        bad["tracks"][0]["keys"][0]["value"]["value"] = -1;
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "缩放键与初始缩放异号");
        bad = clip_body; bad["tracks"][0]["path"] = "/transform/scaleX";
        bad["tracks"][0]["keys"][0]["value"]["value"] = 0;
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "缩放键为零");
        bad = clip_body; bad["tracks"].push_back(track(scene, other_entity));
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "剪辑轨道指向不同实体", "INVALID_REFERENCE");
        bad = clip_body; bad["tracks"][0]["path"] = "/components/" + random_uuid() + "/data/tint";
        bad["tracks"][0]["valueType"] = "rgba";
        bad["tracks"][0]["keys"][0]["value"] = {{"type", "rgba"}, {"value", "#ffffffff"}};
        bad["tracks"][0]["keys"][1]["value"] = {{"type", "rgba"}, {"value", "#000000ff"}};
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "tint 引用不存在的组件", "INVALID_REFERENCE");
        bad = clip_body; bad["durationTicks"] = 0; bad["loop"] = true; bad["tracks"][0]["keys"].erase(1);
        rejected(h, project, Json::array({create_clip(random_uuid(), bad)}), "零时长循环");
        auto rotation = track(scene, entity);
        rotation["path"] = "/transform/rotation";
        rotation["keys"][1]["value"]["value"] = 180;
        clip_body["tracks"].push_back(std::move(rotation));
        auto position_y = track(scene, entity);
        position_y["path"] = "/transform/y";
        position_y["keys"][1]["value"]["value"] = -7;
        clip_body["tracks"].push_back(std::move(position_y));
        for (const auto* path : {"/transform/scaleY", "/transform/scaleX"}) {
            auto scale = track(scene, entity);
            scale["path"] = path;
            scale["keys"][0]["value"]["value"] = 1;
            scale["keys"][1]["value"]["value"] = 2;
            clip_body["tracks"].push_back(std::move(scale));
        }
        commit(h, project, Json::array({create_clip(clip, clip_body)}));
        check(read_doc(h, project, clip) == clip_body, "剪辑正文未正确读回");
        const auto snap = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "动画版本"}}, project, head(h, project)));
        check(snap.at("schemaCatalogHash") == "sha256:361baf52af192cf0ba35d001ef787259787fea450c04423e8d859f191f6bc950", "动画快照登记摘要错误");
        const Json component = {{"id", player}, {"type", "animation.player"}, {"schemaVersion", 1}, {"enabled", true},
            {"data", {{"clip", {{"kind", "document"}, {"id", clip}, {"type", "animation.clip"}, {"scopeDocumentId", nullptr}}},
                      {"playOnStart", true}, {"speed", 1}, {"layer", 0}}}};
        // 停用只影响运行；它仍必须引用存在且归属于同实体的剪辑。
        auto disabled = component; disabled["enabled"] = false;
        auto wrong_owner = object; wrong_owner["components"][player] = disabled;
        rejected(h, project, Json::array({set_field(scene, "/entities/" + other_entity, wrong_owner)}),
                 "停用播放器挂载到错误实体", "INVALID_REFERENCE");
        auto missing_clip = object; disabled["data"]["clip"]["id"] = random_uuid();
        missing_clip["components"][player] = disabled;
        rejected(h, project, Json::array({set_field(scene, "/entities/" + entity, missing_clip)}),
                 "停用播放器引用不存在剪辑", "INVALID_REFERENCE");
        auto two_enabled = object; auto second = component; const auto second_player = random_uuid();
        second["id"] = second_player; two_enabled["components"][player] = component;
        two_enabled["components"][second_player] = second;
        rejected(h, project, Json::array({set_field(scene, "/entities/" + entity, two_enabled)}),
                 "同一实体存在两个启用播放器", "INVALID_REFERENCE");
        object["components"][player] = component;
        commit(h, project, Json::array({set_field(scene, "/entities/" + entity, object)}));
        const auto snapshot_receipt = h.data(request("snapshot.capture", {{"purpose", "game_export"}, {"label", "固定动画输入"}}, project, head(h, project)));
        const auto ref_for_compile = snapshot_ref(snapshot_receipt);
        const auto consumer_id = text(snapshot_receipt.at("consumerId"));
        const auto checkpoint = [] {};
        // 该测试只覆盖固定源读取，profile 和 compiler 测试值不可用于安装或运行。
        const artifact::sprite_animation::AuthorAnimationBinding binding{hash("animation-source-only"), "source-test",
            text(ref_for_compile.at("schemaCatalogHash")), contracts::animation_track_registry_hash()};
        const auto fixed_sources = [&] {
            Store reader;
            reader.open((dir / "Author.ggproject" / "project.sqlite").string(), false, true);
            Transaction view(reader, Transaction::Access::read);
            SnapshotReadPort source(reader, ref_for_compile, consumer_id, checkpoint);
            return artifact::sprite_animation::read_retained_sources(source, ref_for_compile,
                settings_id, scene, binding, checkpoint);
        };
        const auto compiled = fixed_sources();
        const auto& lowered = compiled.animation_plan.at("players").at(0).at("tracks");
        const std::array<std::pair<std::string_view, double>, 5> expected = {{
            {"local.rotation", std::numbers::pi}, {"local.scaleX", 2}, {"local.scaleY", 2}, {"local.x", 10}, {"local.y", -7},
        }};
        check(lowered.size() == expected.size(), "没有降低全部 TRS 轨道");
        for (std::size_t i = 0; i < expected.size(); ++i) {
            const auto& [field, end] = expected[i];
            check(lowered.at(i).at("fieldId") == field && lowered.at(i).at("keys").at(1).at("value") == end,
                  "TRS 轨道顺序或运行值不符");
        }
        check(compiled.cache_preimage.at("clipRows").size() == 1 &&
              compiled.animation_plan.at("snapshotRef") == ref_for_compile, "输入闭包未固定真实快照");
        check(read_doc(h, project, scene).at("entities").at(entity).at("components").at(player) == component, "播放器未持久化");
        const auto ref = h.data(request("references.read", {{"target", {{"kind", "document"}, {"id", clip}, {"type", "animation.clip"},
            {"scopeDocumentId", nullptr}}}, {"after", nullptr}, {"limit", 16}}, project, head(h, project)));
        check(ref.at("items").size() == 1 && ref.at("items").at(0).at("required") == true, "播放器引用索引错误");
        rejected(h, project, Json::array({{{"kind", "delete_document"}, {"documentId", clip}}}), "删除被引用剪辑", "INVALID_REFERENCE");
        rejected(h, project, Json::array({{{"kind", "remove_field"}, {"documentId", scene}, {"path", "/entities/" + entity}}}), "删除被引用实体", "INVALID_REFERENCE");
        check(read_doc(h, project, scene, old_snapshot) == initial, "旧快照正文变化");
        const auto retained = h.data(request("snapshot.retain", {{"snapshotId", old_snapshot}, {"purpose", "archive"}}, project));
        check(retained.at("schemaCatalogHash") == old_registry && retained.at("manifestHash") == old.at("manifestHash"), "旧快照登记或摘要变化");
        const auto rev_before_undo = head(h, project);
        h.data(request("history.undo", Json::object(), project, rev_before_undo));
        check(read_doc(h, project, scene).at("entities").at(entity).at("components").empty(), "撤销没有恢复无播放器场景");
        const auto compiled_after_head_change = fixed_sources();
        check(compiled_after_head_change.animation_plan == compiled.animation_plan &&
              compiled_after_head_change.cache_preimage == compiled.cache_preimage,
              "活动修订变化导致历史固定动画输入变化");
        h.data(request("history.redo", Json::object(), project, head(h, project)));
        check(read_doc(h, project, scene).at("entities").at(entity).at("components").at(player) == component, "重做没有恢复播放器");
        h.data(request("project.close", Json::object(), project));
        h.data(request("project.open", {{"directory", "Author.ggproject"}, {"mode", "read_write"}}));
        check(read_doc(h, project, clip) == clip_body && read_doc(h, project, scene, old_snapshot) == initial, "重开后新旧文档不一致");
        check(read_doc(h, project, clip, snap.at("snapshotId").get<std::string>()) == clip_body, "动画历史正文不一致");
        check(read_doc(h, project, export_config) == export_body, "动画作者目录破坏了旧导出配置读取");
        // 删除最后一处动画时新快照回到原 E，保存过的动画历史仍须按自身注册读取。
        commit(h, project, Json::array({{{"kind", "remove_field"}, {"documentId", scene},
                                 {"path", "/entities/" + entity + "/components/" + player}},
                                 {{"kind", "delete_document"}, {"documentId", clip}}}));
        const auto after_animation = h.data(request("snapshot.capture", {{"purpose", "game_export"}, {"label", "移除动画后"}},
            project, head(h, project)));
        check(after_animation.at("schemaCatalogHash") == public_e, "移除最后一处动画后没有恢复公开 E");
        check(fixed_sources().animation_plan == compiled.animation_plan, "移除当前动画破坏了固定历史快照");
        h.data(request("snapshot.release", {{"consumerId", consumer_id}}, project));
        bool rejected_released = false;
        try {
            (void)fixed_sources();
        } catch (const Error& error) {
            rejected_released = error.code == "SNAPSHOT_CONSUMER_INVALID";
        }
        check(rejected_released, "动画编译读取已释放的快照租约");
        const auto image = import_test_sprite(h, project);
        const auto sprite_one = random_uuid(), sprite_two = random_uuid();
        auto sprites = object;
        sprites["components"] = Json::object();
        for (const auto& id : {sprite_one, sprite_two}) {
            sprites["components"][id] = {{"id", id}, {"type", "sprite2d"}, {"schemaVersion", 1}, {"enabled", true},
                {"data", {{"asset", {{"kind", "asset"}, {"id", image}, {"type", "image"}, {"scopeDocumentId", nullptr}}},
                    {"tint", "#ffffffff"}, {"anchor", {{"x", 0.5}, {"y", 0.5}}},
                    {"layer", 0}, {"order", 0}, {"flipX", false}, {"flipY", false}}}};
        }
        const std::string tint_catalog = "sha256:610a1735717e1d8b0a65f79e0149bf6249fabdecdce8885877b46d8b5f1c8586";
        const auto capture = [&] {
            return h.data(request("snapshot.capture", {{"purpose", "game_export"}, {"label", "双精灵作者输入"}},
                project, head(h, project)));
        };
        const auto entity_path = "/entities/" + entity;
        const auto camera_id = random_uuid();
        const Json camera = {{"id", camera_id}, {"schemaVersion", 1}, {"enabled", true}, {"type", "camera2d"},
            {"data", {{"followEntity", nullptr}, {"main", true}, {"projection", "orthographic"},
                {"viewport", {{"width", 640}, {"height", 360}}}, {"zoom", 1}}}};
        commit(h, project, Json::array({set_field(scene, entity_path, sprites),
            set_field(scene, "/entities/" + other_entity + "/components/" + camera_id, camera)}));
        check(capture().at("schemaCatalogHash") == tint_catalog, "放入两只精灵时没有选择子注册");
        auto tint = track(scene, entity);
        tint["path"] = "/components/" + sprite_two + "/data/tint";
        tint["valueType"] = "rgba";
        tint["keys"][0]["value"] = {{"type", "rgba"}, {"value", "#102030ff"}};
        tint["keys"][1]["value"] = {{"type", "rgba"}, {"value", "#445566ff"}};
        const auto tint_clip = random_uuid(), tint_player = random_uuid();
        const Json tint_body = {{"durationTicks", 10}, {"loop", false},
            {"tracks", Json::array({tint})}, {"events", Json::array()}};
        auto disabled_sprite = sprites;
        disabled_sprite["components"][sprite_two]["enabled"] = false;
        rejected(h, project, Json::array({set_field(scene, entity_path, disabled_sprite), create_clip(random_uuid(), tint_body)}),
                 "禁用的目标精灵不接受 tint", "INVALID_REFERENCE");
        auto color_player = component;
        color_player["id"] = tint_player;
        color_player["data"]["clip"]["id"] = tint_clip;
        sprites["components"][tint_player] = color_player;
        commit(h, project, Json::array({create_clip(tint_clip, tint_body), set_field(scene, entity_path, sprites)}));
        const auto tint_snapshot = capture();
        const auto tint_ref = snapshot_ref(tint_snapshot);
        {
            Store reader;
            reader.open((dir / "Author.ggproject" / "project.sqlite").string(), false, true);
            Transaction view(reader, Transaction::Access::read);
            SnapshotReadPort source(reader, tint_ref, text(tint_snapshot.at("consumerId")), checkpoint);
            auto tint_binding = binding;
            tint_binding.animation_registry_hash = tint_catalog;
            const auto result = artifact::sprite_animation::read_retained_sources(source, tint_ref,
                settings_id, scene, tint_binding, checkpoint);
            const auto& row = result.animation_plan.at("players").at(0).at("tracks").at(0);
            check(row.at("fieldId") == "sprite.tint" && row.at("targetComponentId") == sprite_two &&
                  row.at("keys").at(1).at("value") == "#445566ff", "tint 降低未保留目标组件 UUID 或颜色");
        }
        commit(h, project, Json::array({{{"kind", "remove_field"}, {"documentId", scene},
            {"path", entity_path + "/components/" + tint_player}}, {{"kind", "delete_document"}, {"documentId", tint_clip}}}));
        check(capture().at("schemaCatalogHash") == tint_catalog, "删掉 tint 后的双精灵仍需子注册");
        commit(h, project, Json::array({{{"kind", "remove_field"}, {"documentId", scene},
            {"path", entity_path + "/components/" + sprite_two}}}));
        check(capture().at("schemaCatalogHash") == public_e, "只剩单精灵时应该回到公开 E");
        h.data(request("project.close", Json::object(), project));
        std::cout << "animation authoring passed\n"; return 0;
    } catch (const std::exception& e) { std::cerr << e.what() << '\n'; return 1; }
}
