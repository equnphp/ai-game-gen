// 普通工程运动作者文档经真实 Core 异步事务保存、重开和撤销；不替代运行或 APK 验收。
#include "core/tasks/core.hpp"
#include "core/document/document.hpp"
#include <chrono>
#include <filesystem>
#include <iostream>
#include <memory>
#include <string>
#include <system_error>
#include <utility>
#include <stdexcept>
#include <thread>

using namespace gg;
using namespace std::chrono_literals;
namespace {
void check(bool ok, const std::string& why) { if (!ok) throw std::runtime_error(why); }
Json request(const std::string& op, Json params, const std::string& project = {}, const std::string& rev = {}) {
    Json value = {{"protocolVersion", "1.1"}, {"requestId", random_uuid()}, {"op", op}, {"params", std::move(params)}};
    if (!project.empty()) value["projectId"] = project;
    if (!rev.empty()) value["expectedRevision"] = rev;
    return value;
}
struct Temp {
    std::filesystem::path path;
    explicit Temp(const std::filesystem::path& parent) : path(parent / ("motion-author-" + random_uuid())) {
        std::filesystem::create_directories(path);
    }
    ~Temp() { std::error_code ec; std::filesystem::remove_all(path, ec); }
};
struct Harness {
    Core core;
    explicit Harness(const std::string& root) : core(root) {}
    Json submit(const Json& input) {
        auto task = std::make_shared<Task>();
        task->input = input.dump(); task->reservation = 3145728;
        core.enqueue(task);
        for (unsigned i = 0; i < 2000; ++i) {
            const auto status = core.poll(task);
            if (status.at("state") == "SUCCEEDED" || status.at("state") == "FAILED" || status.at("state") == "CANCELLED") {
                auto value = parse(task->result); core.release(task); return value;
            }
            std::this_thread::sleep_for(10ms);
        }
        core.cancel(task); core.release(task); throw std::runtime_error("Core 任务超时");
    }
    Json data(const Json& input) {
        auto reply = submit(input);
        if (!reply.at("ok").get<bool>()) throw std::runtime_error(text(input.at("op")) + ": " + reply.at("error").dump());
        return reply.at("data");
    }
};
std::string head(Harness& h, const std::string& project) {
    return text(h.data(request("project.read", Json::object(), project)).at("headRevision"));
}
Json create(const std::string& id, const std::string& kind, const Json& body) {
    return {{"kind", "create_document"}, {"documentId", id}, {"documentKind", kind}, {"schemaVersion", 1}, {"body", body}};
}
Json ref(const std::string& id, const std::string& type) {
    return {{"kind", "document"}, {"type", type}, {"id", id}, {"scopeDocumentId", nullptr}};
}
Json set(const std::string& id, const std::string& path, const Json& value) {
    return {{"kind", "set_field"}, {"documentId", id}, {"path", path}, {"value", value}};
}
Json read(Harness& h, const std::string& project, const std::string& doc, const std::string& snapshot = {}) {
    Json params = {{"documentId", doc}};
    if (!snapshot.empty()) params["snapshotId"] = snapshot;
    return h.data(request("document.read", params, project));
}
Json commit(Harness& h, const std::string& project, const Json& ops) {
    // 提案登记必须来自发起提案时的工程基版，不能取提交后的登记。
    const auto before = h.data(request("project.read", Json::object(), project));
    const auto rev = text(before.at("headRevision"));
    const auto proposal = h.data(request("document.propose", {{"operations", ops}}, project, rev));
    check(proposal.at("baseRevision") == rev, "提案基版错误");
    check(proposal.at("registryHash") == before.at("schemaCatalogHash"), "提案登记与工程基版不一致");
    const auto validated = h.data(request("document.validate", {{"proposalId", proposal.at("proposalId")},
        {"proposalHash", proposal.at("proposalHash")}}, project, rev));
    const auto result = h.data(request("document.commit", {{"proposalId", proposal.at("proposalId")},
        {"validatedHash", validated.at("validatedHash")}}, project, rev));
    check(result.at("durable") == true && result.at("snapshotId").is_string() &&
        result.at("transactionId").is_string(), "缺少持久提交回执");
    return result;
}
void rejected(Harness& h, const std::string& project, const Json& ops, const std::string& reason, const std::string& expected_code = {}) {
    const auto rev = head(h, project);
    auto reply = h.submit(request("document.propose", {{"operations", ops}}, project, rev));
    if (reply.at("ok") == true) {
        const auto& p = reply.at("data");
        reply = h.submit(request("document.validate", {{"proposalId", p.at("proposalId")},
            {"proposalHash", p.at("proposalHash")}}, project, rev));
    }
    check(reply.at("ok") == false, reason + " 应被拒绝");
    if (!expected_code.empty())
        check(reply.at("error").at("code") == expected_code, reason + " 错误码：" + reply.at("error").dump());
    check(head(h, project) == rev, reason + " 不应推进工程版本");
    // 释放失败测试可能留下的短期提案，避免影响后续案例。
    h.data(request("project.close", Json::object(), project));
    const auto opened = h.data(request("project.open", {{"directory", "Motion.ggproject"}, {"mode", "read_write"}}));
    check(opened.at("projectId") == project && head(h, project) == rev, reason + " 重开版本错误");
}
// 验证合法边界但不提交，重开后释放短期提案。
void accepted_candidate(Harness& h, const std::string& project, const Json& ops, const std::string& reason) {
    const auto rev = head(h, project);
    const auto proposal = h.data(request("document.propose", {{"operations", ops}}, project, rev));
    h.data(request("document.validate", {{"proposalId", proposal.at("proposalId")},
        {"proposalHash", proposal.at("proposalHash")}}, project, rev));
    check(head(h, project) == rev, reason + " 验证不应提交");
    h.data(request("project.close", Json::object(), project));
    const auto opened = h.data(request("project.open", {{"directory", "Motion.ggproject"}, {"mode", "read_write"}}));
    check(opened.at("projectId") == project && head(h, project) == rev, reason + " 重开后版本改变");
}
Json wall(const std::string& zone, const std::string& small, const std::string& large, int z, int depth) {
    return {{"name", "围栏"}, {"zoneId", zone}, {"xMm", 6000}, {"zMm", z},
        {"enabled", true}, {"visible", true}, {"blocksSight", true}, {"role", "solid"}, {"open", false},
        {"responses", {{small, "block"}, {large, "block"}}}, {"defaultResponse", "block"},
        {"kind", "box"}, {"widthMm", 200}, {"depthMm", depth}, {"yawMilliDeg", 0}};
}
Json actor(const char* name, const std::string& spawn, int radius) {
    return {{"name", name}, {"spawnId", spawn}, {"radiusMm", radius}, {"heightMm", 1800},
        {"speedMmPerSec", 3000}, {"accelMmPerSec2", 12000}, {"brakeMmPerSec2", 12000}};
}
}

int main(int argc, char** argv) {
    if (argc != 2 && (argc != 3 || std::string(argv[2]) != "--emit-snapshots")) return 2;
    const bool emit_snapshots = argc == 3;
    try {
        Temp temp(std::filesystem::absolute(argv[1]));
        Harness h(temp.path.string());
        // 作者发现目录与工程快照登记身份分别核对，不能混为一谈。
        const std::string parent_catalog = "sha256:610a1735717e1d8b0a65f79e0149bf6249fabdecdce8885877b46d8b5f1c8586";
        const std::string motion_catalog = "sha256:cd2acbb864af9922b349c081a319c0fe5a9bcabd33ea6ca8a52c570459dfff75";
        const std::string public_catalog = "sha256:854f7925b882ed6c1c4b2ec20a6bd5964d325f04e114eca9b2373738803ebbec";
        const auto catalog = h.data(request("schema.catalog.list", {{"after", nullptr}, {"limit", 100}}));
        check(catalog.at("schemaCatalogHash") == parent_catalog, "新增前发现目录不属于父 animation_2");
        const auto description = h.data(request("schema.describe", {{"kind", "motion.space"}, {"schemaVersion", 1}}));
        check(description.at("kind") == "motion.space" && description.at("schemaVersion") == 1 &&
              description.at("schemaJson").is_object() && description.at("schemaHash").is_string(), "运动 Schema 描述缺失");
        unsigned motion_count = 0, map_count = 0;
        for (const auto& row : catalog.at("items")) {
            if (row.at("kind") == "motion.space" && row.at("schemaVersion") == 1) {
                ++motion_count; check(row.at("schemaHash") == description.at("schemaHash"), "目录和描述摘要不一致");
            }
            if (row.at("kind") == "map.definition" && row.at("schemaVersion") == 1) ++map_count;
        }
        check(motion_count == 1 && map_count == 1, "运动与地图目录不完整");
        const auto created = h.data(request("project.create", {{"directory", "Motion.ggproject"}, {"name", "运动作者测试"},
            {"projectId", random_uuid()}, {"defaultSceneId", random_uuid()}, {"settingsId", random_uuid()}, {"authoringMode", "2d"}}));
        const std::string project = text(created.at("projectId"));
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == parent_catalog,
            "新增运动文档前作者注册不是父 animation_2");
        const auto map = random_uuid(), chunk = random_uuid(), navigation = random_uuid();
        const auto layer = random_uuid(), plane = random_uuid(), space = random_uuid(), zone = random_uuid();
        const auto spawn = random_uuid(), small = random_uuid(), large = random_uuid();
        const auto wall_a = random_uuid(), wall_b = random_uuid(), target = random_uuid();
        const auto flow_small = random_uuid(), flow_large = random_uuid();
        Json cells = Json::object();
        for (int y = 0; y < 10; ++y) for (int x = 0; x < 12; ++x) {
            cells[std::to_string(x) + "," + std::to_string(y) + "," + layer] = {{"height", 0}, {"walkable", true},
                {"terrain", "ground"}, {"tile", nullptr}, {"tileId", nullptr}, {"layerId", layer}};
        }
        Json chunk_body = {{"map", ref(map, "map.definition")}, {"coord", {{"x", 0}, {"y", 0}}},
            {"cells", cells}, {"placements", Json::object()}, {"regions", Json::object()}};
        Json nav_body = {{"agentProfiles", Json::object()}, {"links", Json::object()}, {"invalidSurface", "block"}};
        Json map_body = {{"projection", "orthographic"}, {"tileSize", {{"x", 32}, {"y", 32}}},
            {"bounds", {{"x", 0}, {"y", 0}, {"z", 12}, {"w", 10}}}, {"chunkSize", 32},
            {"layers", {{layer, {{"name", "Ground"}, {"planeId", plane}, {"z", 0}, {"visible", true}}}}},
            {"planes", {{plane, {{"name", "Ground"}, {"baseHeight", 0}}}}},
            {"chunks", Json::array({ref(chunk, "map.chunk")})}, {"navigation", ref(navigation, "map.navigation")}, {"world", nullptr}};
        commit(h, project, Json::array({create(chunk, "map.chunk", chunk_body),
            create(navigation, "map.navigation", nav_body), create(map, "map.definition", map_body)}));
        // 只有地图时保存最小快照，不能提前把运动子注册写进旧工程。
        const auto baseline_snapshot = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "新增运动前"}}, project, head(h, project)));
        check(baseline_snapshot.at("schemaCatalogHash") == public_catalog, "基础地图快照不是 public_offline");
        Json body = {{"name", "窄门"}, {"entryZoneId", zone}, {"cellMm", 1000}, {"tickHz", 60},
            {"zones", Json::object()}, {"actors", Json::object()}, {"anchors", Json::object()},
            {"shapes", Json::object()}, {"flows", Json::object()}};
        body["zones"][zone] = {{"name", "地图"}, {"map", ref(map, "map.definition")},
            {"layerId", layer}, {"planeId", plane}, {"neighbors", 4}};
        body["anchors"][spawn] = {{"name", "出生"}, {"zoneId", zone}, {"xMm", 2500}, {"zMm", 3500},
            {"yawMilliDeg", 90000}, {"role", "spawn"}};
        body["actors"][small] = actor("小角色", spawn, 300);
        body["actors"][large] = actor("大角色", spawn, 500);
        body["shapes"][wall_a] = wall(zone, small, large, 1550, 3100);
        body["shapes"][wall_b] = wall(zone, small, large, 5950, 4100);
        body["shapes"][target] = {{"name", "终点"}, {"zoneId", zone}, {"xMm", 9500}, {"zMm", 3500},
            {"enabled", true}, {"visible", false}, {"blocksSight", false}, {"role", "sensor"}, {"open", false},
            {"responses", {{small, "trigger"}, {large, "trigger"}}}, {"defaultResponse", "trigger"},
            {"kind", "circle"}, {"radiusMm", 350}};
        for (const auto& pair : {std::pair{flow_small, small}, std::pair{flow_large, large}}) {
            body["flows"][pair.first] = {{"name", "到达"}, {"sourceId", target}, {"actorId", pair.second},
                {"event", "enter"}, {"repeat", "once"}, {"action", {{"type", "complete"}}}};
        }
        const auto saved_a = commit(h, project, Json::array({create(space, "motion.space", body)}));
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == motion_catalog,
            "A 版作者注册不是运动子注册");
        const auto capture_a = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "运动 A 版"}}, project, head(h, project)));
        check(capture_a.at("schemaCatalogHash") == motion_catalog && capture_a.at("headRevision") == saved_a.at("revision"),
            "A 版固定快照登记或修订错误");
        const auto snapshot_a = text(capture_a.at("snapshotId"));
        const auto doc_a = read(h, project, space);
        check(doc_a.at("kind") == "motion.space" && doc_a.at("body") == body, "A 版未正确持久化");
        const auto version_a = text(doc_a.at("versionId"));
        const auto a = body;
        body["shapes"][wall_a] = wall(zone, small, large, 1450, 2900);
        body["shapes"][wall_b] = wall(zone, small, large, 6050, 3900);
        // 两段围栏在同一提案内调整，不能拆成两个版本。
        const auto saved_b = commit(h, project, Json::array({set(space, "/shapes/" + wall_a, body["shapes"][wall_a]),
            set(space, "/shapes/" + wall_b, body["shapes"][wall_b])}));
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == motion_catalog,
            "B 版作者注册不是运动子注册");
        const auto capture_b = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "运动 B 版"}}, project, head(h, project)));
        check(capture_b.at("schemaCatalogHash") == motion_catalog && capture_b.at("headRevision") == saved_b.at("revision"),
            "B 版固定快照登记或修订错误");
        const auto snapshot_b = text(capture_b.at("snapshotId"));
        const auto doc_b = read(h, project, space);
        check(doc_b.at("body") == body && text(doc_b.at("versionId")) != version_a, "B 版围栏或版本错误");
        const auto historical_a = read(h, project, space, snapshot_a);
        const auto historical_b = read(h, project, space, snapshot_b);
        check(historical_a.at("body") == a && historical_a.at("versionId") == version_a &&
            historical_a.at("revision") == saved_a.at("revision") &&
            historical_b.at("body") == body && historical_b.at("versionId") == doc_b.at("versionId"),
            "A/B 固定快照混淆");
        // 留存真实回执，稍后检查多次恢复和重开均未改变旧快照。
        const auto read_frozen = [&](const std::string& snapshot, bool has_motion) {
            Json docs = Json::array();
            if (has_motion) docs.push_back(read(h, project, space, snapshot));
            for (const auto& id : {map, navigation, chunk}) docs.push_back(read(h, project, id, snapshot));
            return docs;
        };
        const auto snapshot_base = text(baseline_snapshot.at("snapshotId"));
        const auto frozen_base = read_frozen(snapshot_base, false);
        const auto frozen_a = read_frozen(snapshot_a, true);
        const auto frozen_b = read_frozen(snapshot_b, true);
        // 样例只保存实际快照和四个只读回执，全部测试完成后才输出。
        Json samples = Json::array();
        if (emit_snapshots) {
            for (const auto& captured : {capture_a, capture_b}) {
                const auto snapshot = text(captured.at("snapshotId"));
                check(captured.at("projectId") == project && captured.at("schemaCatalogHash") == motion_catalog,
                    "样例快照身份错误");
                Json documents = Json::array();
                for (const auto& entry : {std::pair{space, std::string("motion.space")},
                                           std::pair{map, std::string("map.definition")},
                                           std::pair{navigation, std::string("map.navigation")},
                                           std::pair{chunk, std::string("map.chunk")}}) {
                    const auto document = read(h, project, entry.first, snapshot);
                    check(document.at("documentId") == entry.first && document.at("kind") == entry.second &&
                          document.at("schemaVersion") == 1 && document.at("versionId").is_string() &&
                          document.at("contentHash").is_string() && document.at("revision") == captured.at("headRevision") &&
                          document.at("body").is_object(), "样例文档固定版本不匹配");
                    documents.push_back(document);
                }
                samples.push_back({{"capture", captured}, {"documents", documents}});
            }
            check(samples.size() == 2, "样例数量错误");
        }
        h.data(request("project.close", Json::object(), project));
        h.data(request("project.open", {{"directory", "Motion.ggproject"}, {"mode", "read_write"}}));
        check(read(h, project, space).at("body") == body && read(h, project, map).at("body") == map_body,
            "关闭重开后地图或 B 版改变");
        h.data(request("history.undo", Json::object(), project, head(h, project)));
        check(read(h, project, space).at("body") == a, "撤销未同时还原两段围栏");
        h.data(request("history.redo", Json::object(), project, head(h, project)));
        check(read(h, project, space).at("body") == body, "重做未同时恢复两段围栏");
        // 锚点所在地图左闭右开，内侧一毫米合法，右界和上界本身非法。
        auto edge_anchor = body["anchors"][spawn];
        edge_anchor["xMm"] = 11999; edge_anchor["zMm"] = 9999;
        accepted_candidate(h, project, Json::array({set(space, "/anchors/" + spawn, edge_anchor)}), "锚点右界内侧");
        edge_anchor["xMm"] = 12000;
        rejected(h, project, Json::array({set(space, "/anchors/" + spawn, edge_anchor)}), "锚点恰在右界", "INVALID_MESSAGE");
        edge_anchor["xMm"] = 11999; edge_anchor["zMm"] = 10000;
        rejected(h, project, Json::array({set(space, "/anchors/" + spawn, edge_anchor)}), "锚点恰在上界", "INVALID_MESSAGE");
        // 圆的实体外缘可齐边，超过一毫米必须拒绝。
        auto edge_circle = body["shapes"][target];
        edge_circle["xMm"] = 11650;
        accepted_candidate(h, project, Json::array({set(space, "/shapes/" + target, edge_circle)}), "圆形外缘齐边");
        edge_circle["xMm"] = 11651;
        rejected(h, project, Json::array({set(space, "/shapes/" + target, edge_circle)}), "圆形外缘越界", "INVALID_MESSAGE");
        // 旋转九十度后，X 方向投影半径取深度的一半。
        auto edge_box = body["shapes"][wall_a];
        edge_box["xMm"] = 11000; edge_box["zMm"] = 5000;
        edge_box["widthMm"] = 200; edge_box["depthMm"] = 2000; edge_box["yawMilliDeg"] = 90000;
        accepted_candidate(h, project, Json::array({set(space, "/shapes/" + wall_a, edge_box)}), "旋转盒外缘齐边");
        edge_box["xMm"] = 11001;
        rejected(h, project, Json::array({set(space, "/shapes/" + wall_a, edge_box)}), "旋转盒外缘越界", "INVALID_MESSAGE");
        // 同一角色、来源及事件，对同一门写相反开关值。
        const auto gate_id = random_uuid(), open_flow = random_uuid(), close_flow = random_uuid();
        auto gate = wall(zone, small, large, 3500, 200);
        gate["name"] = "门"; gate["role"] = "gate";
        Json flow_open = {{"name", "开门"}, {"sourceId", target}, {"actorId", small},
            {"event", "enter"}, {"repeat", "once"}, {"action", {{"type", "setOpen"}, {"gateId", gate_id}, {"open", true}}}};
        auto flow_close = flow_open;
        flow_close["name"] = "关门"; flow_close["action"]["open"] = false;
        accepted_candidate(h, project, Json::array({set(space, "/shapes/" + gate_id, gate),
            set(space, "/flows/" + open_flow, flow_open)}), "单条开门流程");
        rejected(h, project, Json::array({set(space, "/shapes/" + gate_id, gate),
            set(space, "/flows/" + open_flow, flow_open), set(space, "/flows/" + close_flow, flow_close)}),
            "相同事件对同门反向写入", "INVALID_MESSAGE");
        auto bad_wall = body["shapes"][wall_a];
        bad_wall["responses"][small] = "trigger";
        rejected(h, project, Json::array({set(space, "/shapes/" + wall_a, bad_wall)}), "实体墙的错误角色响应");
        auto bad_zone = body["zones"][zone];
        bad_zone["map"]["scopeDocumentId"] = random_uuid();
        rejected(h, project, Json::array({set(space, "/zones/" + zone, bad_zone)}), "错误地图作用域");
        auto bad_actor = body["actors"][small]; bad_actor["spawnId"] = random_uuid();
        rejected(h, project, Json::array({set(space, "/actors/" + small, bad_actor)}), "不存在的出生引用");
        rejected(h, project, Json::array({{{"kind", "remove_field"}, {"documentId", space}, {"path", "/actors/" + small}}}),
            "删除仍被形状和流程引用的角色");
        rejected(h, project, Json::array({{{"kind", "delete_document"}, {"documentId", map}}}), "删除仍被引用的地图");
        rejected(h, project, Json::array({set(space, "/shapes/" + wall_a + "/depthMm", 100)}), "未登记的行内字段路径");
        check(read(h, project, space).at("body") == body, "拒绝操作改变已保存 B 版");
        // 删除最后一个运动文档后，固定快照应重新选回不含运动的公开注册。
        commit(h, project, Json::array({{{"kind", "delete_document"}, {"documentId", space}}}));
        const auto deleted_snapshot = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "删除运动后"}}, project, head(h, project)));
        check(deleted_snapshot.at("schemaCatalogHash") == public_catalog, "删除后快照未回到 public_offline");
        check(read(h, project, space, snapshot_a).at("body") == a && read(h, project, space, snapshot_b).at("body") == body,
            "删除影响历史 A/B 快照");
        h.data(request("history.undo", Json::object(), project, head(h, project)));
        check(read(h, project, space).at("body") == body, "撤销删除未恢复 B 版运动文档");
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == motion_catalog,
            "撤销删除后作者注册未恢复");
        const auto restored_snapshot = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "撤销删除后"}}, project, head(h, project)));
        check(restored_snapshot.at("schemaCatalogHash") == motion_catalog, "撤销删除后快照子注册未恢复");
        // 使用正式恢复事务往返不同登记身份，逐文档核对历史版本、正文和摘要。
        const auto restore = [&](const std::string& snapshot) {
            const auto previous = head(h, project);
            const auto result = h.data(request("snapshot.restore", {{"snapshotId", snapshot}}, project, previous));
            check(result.at("durable") == true && result.at("transactionId").is_string() &&
                  result.at("snapshotId").is_string() && result.at("revision").is_string() &&
                  text(result.at("revision")) != previous && head(h, project) == text(result.at("revision")),
                  "快照恢复未产生持久事务");
        };
        const auto matches_heads = [&](const Json& frozen) {
            for (const auto& old : frozen) {
                const auto now = read(h, project, text(old.at("documentId")));
                check(now.at("body") == old.at("body") && now.at("contentHash") == old.at("contentHash") &&
                      now.at("versionId") == old.at("versionId") && now.at("kind") == old.at("kind"),
                      "恢复后的文档与固定快照不一致");
            }
        };
        restore(snapshot_a);
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == motion_catalog,
              "恢复 A 后作者登记错误");
        matches_heads(frozen_a);
        restore(snapshot_base);
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == parent_catalog,
              "恢复基础版后作者登记错误");
        matches_heads(frozen_base);
        const auto missing = h.submit(request("document.read", {{"documentId", space}}, project));
        check(missing.at("ok") == false && missing.at("error").at("code") == "NOT_FOUND",
              "恢复基础版后运动文档仍存在");
        const auto base_again = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "恢复基础版"}}, project, head(h, project)));
        check(base_again.at("schemaCatalogHash") == public_catalog, "恢复基础版快照登记错误");
        check(h.data(request("snapshot.release", {{"consumerId", base_again.at("consumerId")}}, project)).at("released") == true,
              "恢复基础版快照租约未释放");
        restore(snapshot_b);
        check(h.data(request("project.read", Json::object(), project)).at("schemaCatalogHash") == motion_catalog,
              "恢复 B 后作者登记错误");
        matches_heads(frozen_b);
        h.data(request("project.close", Json::object(), project));
        const auto reopened = h.data(request("project.open", {{"directory", "Motion.ggproject"}, {"mode", "read_write"}}));
        check(reopened.at("projectId") == project, "恢复后重开工程身份错误");
        matches_heads(frozen_b);
        // 实际提交一次可区分的修改，再恢复 B，证明重开后仍可写。
        commit(h, project, Json::array({set(space, "/name", "恢复后写入")}));
        check(read(h, project, space).at("body").at("name") == "恢复后写入", "恢复重开后无法写入");
        restore(snapshot_b);
        matches_heads(frozen_b);
        check(read_frozen(snapshot_base, false) == frozen_base && read_frozen(snapshot_a, true) == frozen_a &&
              read_frozen(snapshot_b, true) == frozen_b, "恢复或写入改变历史快照回执");
        Json gate_sample, transfer_sample, detour_sample, waiting_sample;
        // 默认 CTest 也覆盖真实门与跨区快照；可选参数只控制回读样例是否写到标准输出。
        {
            // 在 B 版上一次提交门和两个独立感应源，保留原有终点和两种体型。
            const auto sample_gate = random_uuid(), approach = random_uuid(), inside = random_uuid();
            const auto on_open = random_uuid(), on_signal = random_uuid(), on_close = random_uuid();
            auto gate_shape = wall(zone, small, large, 3500, 1200);
            gate_shape["name"] = "闭合门"; gate_shape["role"] = "gate";
            auto approach_shape = body["shapes"][target];
            approach_shape["name"] = "开门感应"; approach_shape["xMm"] = 4200;
            approach_shape["zMm"] = 3500; approach_shape["radiusMm"] = 200;
            approach_shape["responses"] = {{small, "trigger"}, {large, "ignore"}};
            approach_shape["defaultResponse"] = "ignore";
            auto inside_shape = approach_shape;
            inside_shape["name"] = "门内关门感应"; inside_shape["xMm"] = 6000;
            inside_shape["radiusMm"] = 50;
            const Json open_action = {{"name", "开门"}, {"sourceId", approach}, {"actorId", small},
                {"event", "enter"}, {"repeat", "perEntry"},
                {"action", {{"type", "setOpen"}, {"gateId", sample_gate}, {"open", true}}}};
            const Json signal_action = {{"name", "开门信号"}, {"sourceId", approach}, {"actorId", small},
                {"event", "enter"}, {"repeat", "once"}, {"action", {{"type", "signal"}, {"label", "开门"}}}};
            const Json close_action = {{"name", "门内请求关门"}, {"sourceId", inside}, {"actorId", small},
                {"event", "enter"}, {"repeat", "perEntry"},
                {"action", {{"type", "setOpen"}, {"gateId", sample_gate}, {"open", false}}}};
            const auto saved_gate = commit(h, project, Json::array({
                set(space, "/shapes/" + sample_gate, gate_shape), set(space, "/shapes/" + approach, approach_shape),
                set(space, "/shapes/" + inside, inside_shape), set(space, "/flows/" + on_open, open_action),
                set(space, "/flows/" + on_signal, signal_action), set(space, "/flows/" + on_close, close_action)}));
            auto expected_gate = body;
            expected_gate["shapes"][sample_gate] = gate_shape; expected_gate["shapes"][approach] = approach_shape;
            expected_gate["shapes"][inside] = inside_shape; expected_gate["flows"][on_open] = open_action;
            expected_gate["flows"][on_signal] = signal_action; expected_gate["flows"][on_close] = close_action;
            const auto gate_capture = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "运动门事件"}}, project, head(h, project)));
            check(gate_capture.at("projectId") == project && gate_capture.at("schemaCatalogHash") == motion_catalog &&
                  gate_capture.at("headRevision") == saved_gate.at("revision"), "门事件快照身份错误");
            const auto gate_documents = read_frozen(text(gate_capture.at("snapshotId")), true);
            check(gate_documents.size() == 4 && gate_documents.at(0).at("body") == expected_gate,
                  "门事件固定文档与提交不一致");
            for (const auto& doc : gate_documents)
                check(doc.at("revision") == gate_capture.at("headRevision") && doc.at("versionId").is_string() &&
                      doc.at("contentHash").is_string() && doc.at("body").is_object(), "门事件样例回执不完整");
            gate_sample = {{"capture", gate_capture}, {"documents", gate_documents}};
            check(h.data(request("snapshot.release", {{"consumerId", gate_capture.at("consumerId")}}, project)).at("released") == true,
                  "门事件快照租约未释放");
            check(read_frozen(snapshot_a, true) == frozen_a && read_frozen(snapshot_b, true) == frozen_b,
                  "门事件提交改变 A/B 固定快照");

            // 用同一组围栏验证两种 RPG 玩法，先让感应器在行进中关闭近路，再延长围栏封掉绕路。
            // 两版都走正式作者事务和固定读，运行时不篡改地图或手工切换门状态。
            restore(snapshot_b);
            matches_heads(frozen_b);
            // 快照恢复已移除上一场景的对象，新的作者事务不能复用它们的历史 UUID。
            const auto shortcut_id = random_uuid(), pressure_id = random_uuid(), shut_id = random_uuid();
            auto shortcut = gate_shape;
            shortcut["name"] = "近路";
            shortcut["open"] = true;
            auto pressure = approach_shape;
            pressure["name"] = "关门感应";
            auto shut = close_action;
            shut["sourceId"] = pressure_id;
            shut["action"]["gateId"] = shortcut_id;
            shut["name"] = "行进中关闭近路";
            const auto saved_detour = commit(h, project, Json::array({
                set(space, "/shapes/" + shortcut_id, shortcut), set(space, "/shapes/" + pressure_id, pressure),
                set(space, "/flows/" + shut_id, shut)}));
            auto expected_route = body;
            expected_route["shapes"][shortcut_id] = shortcut;
            expected_route["shapes"][pressure_id] = pressure;
            expected_route["flows"][shut_id] = shut;
            auto capture_route = [&](const Json& saved, const std::string& label) {
                const auto capture = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", label}},
                    project, head(h, project)));
                check(capture.at("projectId") == project && capture.at("schemaCatalogHash") == motion_catalog &&
                    capture.at("headRevision") == saved.at("revision"), "近路快照身份错误");
                const auto rows = read_frozen(text(capture.at("snapshotId")), true);
                check(rows.size() == 4 && rows.at(0).at("body") == expected_route, "近路规则与提交版本不符");
                check(h.data(request("snapshot.release", {{"consumerId", capture.at("consumerId")}},
                    project)).at("released") == true, "近路快照未释放");
                return Json{{"capture", capture}, {"documents", rows}};
            };
            detour_sample = capture_route(saved_detour, "关门绕行");
            const auto full_wall = wall(zone, small, large, 7050, 5900);
            const auto saved_wait = commit(h, project, Json::array({
                set(space, "/shapes/" + wall_b, full_wall)}));
            expected_route["shapes"][wall_b] = full_wall;
            waiting_sample = capture_route(saved_wait, "关门等待");

            // 以 B 版为起点创建独立区域，避免传送夹具混入门事件。
            restore(snapshot_b);
            matches_heads(frozen_b);
            const auto map2 = random_uuid(), chunk2 = random_uuid(), navigation2 = random_uuid();
            const auto layer2 = random_uuid(), plane2 = random_uuid(), zone2 = random_uuid();
            const auto arrival = random_uuid(), entrance = random_uuid(), destination = random_uuid();
            const auto transfer_flow = random_uuid(), destination_flow = random_uuid();
            Json cells2 = Json::object();
            for (int y = 0; y < 10; ++y) for (int x = 0; x < 12; ++x) {
                cells2[std::to_string(x) + "," + std::to_string(y) + "," + layer2] = {{"height", 0}, {"walkable", true},
                    {"terrain", "ground"}, {"tile", nullptr}, {"tileId", nullptr}, {"layerId", layer2}};
            }
            Json chunk_body2 = {{"map", ref(map2, "map.definition")}, {"coord", {{"x", 0}, {"y", 0}}},
                {"cells", cells2}, {"placements", Json::object()}, {"regions", Json::object()}};
            Json map_body2 = {{"projection", "orthographic"}, {"tileSize", {{"x", 32}, {"y", 32}}},
                {"bounds", {{"x", 0}, {"y", 0}, {"z", 12}, {"w", 10}}}, {"chunkSize", 32},
                {"layers", {{layer2, {{"name", "Ground"}, {"planeId", plane2}, {"z", 0}, {"visible", true}}}}},
                {"planes", {{plane2, {{"name", "Ground"}, {"baseHeight", 0}}}}},
                {"chunks", Json::array({ref(chunk2, "map.chunk")})}, {"navigation", ref(navigation2, "map.navigation")}, {"world", nullptr}};
            const Json zone_body = {{"name", "传送目标区"}, {"map", ref(map2, "map.definition")},
                {"layerId", layer2}, {"planeId", plane2}, {"neighbors", 4}};
            const Json arrival_body = {{"name", "传送落点"}, {"zoneId", zone2}, {"xMm", 2500}, {"zMm", 3500},
                {"yawMilliDeg", 90000}, {"role", "arrival"}};
            auto entrance_body = body["shapes"][target];
            entrance_body["name"] = "传送入口"; entrance_body["xMm"] = 4200;
            entrance_body["zMm"] = 3500; entrance_body["radiusMm"] = 200;
            entrance_body["responses"] = {{small, "trigger"}, {large, "ignore"}};
            entrance_body["defaultResponse"] = "ignore";
            auto destination_body = entrance_body;
            destination_body["name"] = "落点感应"; destination_body["zoneId"] = zone2;
            destination_body["xMm"] = 2500;
            const Json transfer_action = {{"name", "进入目标区"}, {"sourceId", entrance}, {"actorId", small},
                {"event", "enter"}, {"repeat", "perEntry"}, {"action", {{"type", "transfer"}, {"arrivalId", arrival}}}};
            const Json destination_action = {{"name", "落点完成"}, {"sourceId", destination}, {"actorId", small},
                {"event", "enter"}, {"repeat", "perEntry"}, {"action", {{"type", "complete"}}}};
            const auto saved_transfer = commit(h, project, Json::array({
                create(chunk2, "map.chunk", chunk_body2), create(navigation2, "map.navigation", nav_body),
                create(map2, "map.definition", map_body2), set(space, "/zones/" + zone2, zone_body),
                set(space, "/anchors/" + arrival, arrival_body), set(space, "/shapes/" + entrance, entrance_body),
                set(space, "/shapes/" + destination, destination_body), set(space, "/flows/" + transfer_flow, transfer_action),
                set(space, "/flows/" + destination_flow, destination_action)}));
            auto expected_transfer = body;
            expected_transfer["zones"][zone2] = zone_body; expected_transfer["anchors"][arrival] = arrival_body;
            expected_transfer["shapes"][entrance] = entrance_body; expected_transfer["shapes"][destination] = destination_body;
            expected_transfer["flows"][transfer_flow] = transfer_action; expected_transfer["flows"][destination_flow] = destination_action;
            const auto transfer_capture = h.data(request("snapshot.capture", {{"purpose", "archive"}, {"label", "运动跨区传送"}}, project, head(h, project)));
            check(transfer_capture.at("projectId") == project && transfer_capture.at("schemaCatalogHash") == motion_catalog &&
                  transfer_capture.at("headRevision") == saved_transfer.at("revision"), "传送快照身份错误");
            const auto transfer_snapshot = text(transfer_capture.at("snapshotId"));
            Json transfer_documents = Json::array();
            for (const auto& entry : {std::pair{space, std::string("motion.space")}, std::pair{map, std::string("map.definition")},
                                      std::pair{navigation, std::string("map.navigation")}, std::pair{chunk, std::string("map.chunk")},
                                      std::pair{map2, std::string("map.definition")}, std::pair{navigation2, std::string("map.navigation")},
                                      std::pair{chunk2, std::string("map.chunk")}}) {
                const auto document = read(h, project, entry.first, transfer_snapshot);
                check(document.at("documentId") == entry.first && document.at("kind") == entry.second &&
                      document.at("schemaVersion") == 1 && document.at("versionId").is_string() &&
                      document.at("contentHash").is_string() && document.at("revision") == transfer_capture.at("headRevision") &&
                      document.at("body").is_object(), "传送样例固定文档回执不完整");
                transfer_documents.push_back(document);
            }
            check(transfer_documents.size() == 7 && transfer_documents.at(0).at("body") == expected_transfer &&
                  transfer_documents.at(4).at("body") == map_body2 && transfer_documents.at(5).at("body") == nav_body &&
                  transfer_documents.at(6).at("body") == chunk_body2, "传送样例正文不一致");
            transfer_sample = {{"capture", transfer_capture}, {"documents", transfer_documents}};
            check(h.data(request("snapshot.release", {{"consumerId", transfer_capture.at("consumerId")}}, project)).at("released") == true,
                  "传送快照租约未释放");
            check(read_frozen(snapshot_a, true) == frozen_a && read_frozen(snapshot_b, true) == frozen_b,
                  "传送提交改变 A/B 固定快照");
        }
        if (emit_snapshots) {
            // 独立的导出读者。不能把上述历史对照使用的 archive 租约当作导出授权。
            const auto read_export = [&](Json& sample) {
                const auto& capture = sample.at("capture");
                const auto snapshot = text(capture.at("snapshotId"));
                const auto retained = h.data(request("snapshot.retain",
                    {{"snapshotId", snapshot}, {"purpose", "game_export"}}, project));
                for (const auto* field : {"projectId", "branchId", "snapshotId", "headRevision", "manifestFormat",
                                         "manifestHash", "schemaCatalogHash"})
                    check(retained.at(field) == capture.at(field), "导出读取混入其它版本");
                check(retained.at("consumerId") != capture.at("consumerId"), "导出未独立持有租约");
                for (auto& row : sample.at("documents")) {
                    auto fixed = read(h, project, text(row.at("documentId")), snapshot);
                    check(fixed == row, "导出正文与固定历史不一致");
                    row = std::move(fixed);
                }
                const auto released = h.data(request("snapshot.release", {{"consumerId", retained.at("consumerId")}}, project));
                check(released.at("released") == true, "导出读取未释放自身租约");
                // 留下已结束的读回事实，仅用于跨语言自测，不复活租约。
                sample["exportRead"] = {{"purpose", "game_export"}, {"retained", retained}, {"released", true}};
            };
            for (auto& sample : samples) read_export(sample);
            read_export(gate_sample);
            read_export(transfer_sample);
        }
        for (const auto& captured : {baseline_snapshot, capture_a, capture_b, deleted_snapshot, restored_snapshot}) {
            const auto released = h.data(request("snapshot.release", {{"consumerId", captured.at("consumerId")}}, project));
            check(released.at("released") == true, "快照租约未释放");
        }
        h.data(request("project.close", Json::object(), project));
        if (emit_snapshots) std::cout << "GG_MOTION_SAMPLES=" << samples.dump() << '\n';
        if (emit_snapshots) std::cout << "GG_MOTION_DETOUR=" << detour_sample.dump() << '\n';
        if (emit_snapshots) std::cout << "GG_MOTION_WAIT=" << waiting_sample.dump() << '\n';
        if (emit_snapshots) std::cout << "GG_MOTION_GATE=" << gate_sample.dump() << '\n';
        if (emit_snapshots) std::cout << "GG_MOTION_TRANSFER=" << transfer_sample.dump() << '\n';
        std::cout << "motion authoring passed\n";
        return 0;
    } catch (const std::exception& error) {
        std::cerr << error.what() << '\n';
        return 1;
    }
}
