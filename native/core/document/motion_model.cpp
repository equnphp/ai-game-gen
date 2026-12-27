#include "core/document/motion_model.hpp"
#include "core/document/motion_registry.hpp"
#include <algorithm>
#include <cstdint>
#include <map>
#include <set>
#include <string_view>
#include <tuple>

namespace gg::motion_model {
namespace {
using Path = std::vector<std::string>;

// 名称和信号内容按 Unicode 标量检查，拒绝控制符及两端空白。
bool whitespace(std::uint32_t c) {
    return (c >= 0x09 && c <= 0x0d) || c == 0x20 || c == 0x85 || c == 0xa0 ||
        c == 0x1680 || (c >= 0x2000 && c <= 0x200a) || c == 0x2028 ||
        c == 0x2029 || c == 0x202f || c == 0x205f || c == 0x3000;
}
void name(const Json& value) {
    const auto source = text(value);
    require(!source.empty(), "INVALID_MESSAGE");
    std::uint32_t first = 0, last = 0;
    std::size_t i = 0, count = 0;
    while (i < source.size()) {
        const auto byte = static_cast<unsigned char>(source[i++]);
        std::uint32_t point = 0;
        unsigned following = 0;
        if (byte < 0x80) point = byte;
        else if (byte >= 0xc2 && byte <= 0xdf) { point = byte & 0x1f; following = 1; }
        else if (byte >= 0xe0 && byte <= 0xef) { point = byte & 0x0f; following = 2; }
        else if (byte >= 0xf0 && byte <= 0xf4) { point = byte & 0x07; following = 3; }
        else throw Error("INVALID_MESSAGE");
        require(i + following <= source.size(), "INVALID_MESSAGE");
        for (unsigned j = 0; j < following; ++j) {
            const auto next = static_cast<unsigned char>(source[i++]);
            require((next & 0xc0) == 0x80, "INVALID_MESSAGE");
            point = (point << 6) | (next & 0x3f);
        }
        require((following != 1 || point >= 0x80) && (following != 2 || point >= 0x800) &&
            (following != 3 || point >= 0x10000) && point <= 0x10ffff &&
            !(point >= 0xd800 && point <= 0xdfff), "INVALID_MESSAGE");
        require(!(point <= 0x1f || (point >= 0x7f && point <= 0x9f)), "INVALID_MESSAGE");
        if (count++ == 0) first = point;
        last = point;
    }
    require(count > 0 && count <= 80 && !whitespace(first) && !whitespace(last), "INVALID_MESSAGE");
}

void integer(const Json& row, const char* key) {
    // 通用 Schema 可把 1.0 视为整数；本合同要求整型值，不以转换截断。
    require(row.at(key).is_number_integer(), "TYPE_MISMATCH");
}

const Json& target(const Json& table, const Json& value) {
    const auto id = text(value);
    require(uuid(id) && table.contains(id), "INVALID_REFERENCE");
    return table.at(id);
}

void check_targets(const Json& body) {
    const auto& zones = body.at("zones");
    const auto& actors = body.at("actors");
    const auto& anchors = body.at("anchors");
    const auto& shapes = body.at("shapes");
    (void)target(zones, body.at("entryZoneId"));
    for (const auto& actor : actors) (void)target(anchors, actor.at("spawnId"));
    for (const auto& anchor : anchors) (void)target(zones, anchor.at("zoneId"));
    for (const auto& shape : shapes) {
        (void)target(zones, shape.at("zoneId"));
        for (const auto& [id, response] : shape.at("responses").items()) {
            (void)response;
            (void)target(actors, Json(id));
        }
    }
    for (const auto& flow : body.at("flows")) {
        (void)target(shapes, flow.at("sourceId"));
        (void)target(actors, flow.at("actorId"));
        const auto& action = flow.at("action");
        if (action.at("type") == "setOpen") (void)target(shapes, action.at("gateId"));
        else if (action.at("type") == "checkpoint") (void)target(anchors, action.at("anchorId"));
        else if (action.at("type") == "transfer") (void)target(anchors, action.at("arrivalId"));
    }
}

bool response_allowed(const std::string& role, const std::string& response) {
    if (role == "decor") return response == "ignore";
    if (role == "sensor") return response == "trigger" || response == "ignore";
    return response == "block" || response == "ignore";
}

Path decode_path(const std::string& value) {
    Path path;
    try {
        Json::json_pointer pointer(value);
        while (!pointer.empty()) { path.push_back(pointer.back()); pointer.pop_back(); }
    } catch (const Json::parse_error&) { throw Error("INVALID_PATH"); }
    std::reverse(path.begin(), path.end());
    return path;
}
}

bool supports(const Document& document) {
    return document.kind == "motion.space" && document.schema == 1;
}

void validate(const Document& document) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    require(uuid(document.id), "INVALID_MESSAGE");
    require(document.body.dump().size() <= 1048576, "LIMIT_EXCEEDED");
    // 必须传入整个根，保证冻结合同的本地 $defs 引用不丢失。
    schema_check(document.body, motion_registry::schema());
    const auto& body = document.body;
    integer(body, "cellMm"); integer(body, "tickHz");
    name(body.at("name"));
    std::set<std::string> ids{document.id};
    for (const auto* table : {"zones", "actors", "anchors", "shapes", "flows"}) {
        for (const auto& [id, row] : body.at(table).items()) {
            require(uuid(id) && ids.insert(id).second, "INVALID_REFERENCE");
            name(row.at("name"));
        }
    }
    // 在索引对象、角色或动作字段前先处理全部同文档目标缺失。
    check_targets(body);
    const auto entry = text(body.at("entryZoneId"));
    std::set<std::string> map_ids;
    for (const auto& zone : body.at("zones")) {
        integer(zone, "neighbors");
        require(map_ids.insert(text(zone.at("map").at("id"))).second, "INVALID_REFERENCE");
    }
    for (const auto& actor : body.at("actors")) {
        for (const auto* key : {"radiusMm", "heightMm", "speedMmPerSec", "accelMmPerSec2", "brakeMmPerSec2"}) integer(actor, key);
        const auto& spawn = target(body.at("anchors"), actor.at("spawnId"));
        require(spawn.at("role") == "spawn" && spawn.at("zoneId") == entry, "INVALID_REFERENCE");
    }
    for (const auto& anchor : body.at("anchors"))
        for (const auto* key : {"xMm", "zMm", "yawMilliDeg"}) integer(anchor, key);
    for (const auto& shape : body.at("shapes")) {
        for (const auto* key : {"xMm", "zMm"}) integer(shape, key);
        if (shape.at("kind") == "box") {
            for (const auto* key : {"widthMm", "depthMm", "yawMilliDeg"}) integer(shape, key);
        } else integer(shape, "radiusMm");
        const auto role = text(shape.at("role"));
        require(role == "gate" || !shape.at("open").get<bool>(), "INVALID_MESSAGE");
        require(response_allowed(role, text(shape.at("defaultResponse"))), "INVALID_MESSAGE");
        for (const auto& response : shape.at("responses"))
            require(response_allowed(role, text(response)), "INVALID_MESSAGE");
    }
    std::map<std::tuple<std::string,std::string,std::string>, Json> terminal;
    std::map<std::tuple<std::string,std::string,std::string,std::string>, bool> gate_writes;
    for (const auto& flow : body.at("flows")) {
        const auto& shape = target(body.at("shapes"), flow.at("sourceId"));
        const auto event = text(flow.at("event"));
        const auto actor = text(flow.at("actorId"));
        const bool sensor = event == "enter" || event == "exit";
        require(sensor ? shape.at("role") == "sensor" :
            (shape.at("role") == "solid" || shape.at("role") == "gate"), "INVALID_REFERENCE");
        const auto& responses = shape.at("responses");
        const auto response = text(responses.contains(actor) ? responses.at(actor) : shape.at("defaultResponse"));
        require(response == (sensor ? "trigger" : "block"), "INVALID_REFERENCE");
        const auto& action = flow.at("action");
        if (action.at("type") == "signal") name(action.at("label"));
        else if (action.at("type") == "setOpen") {
            require(target(body.at("shapes"), action.at("gateId")).at("role") == "gate", "INVALID_REFERENCE");
            // 同一事件条件不能同时给同一门写入相反值；不同门和相同值仍允许。
            const auto key = std::make_tuple(actor, text(flow.at("sourceId")), event, text(action.at("gateId")));
            const auto value = action.at("open").get<bool>();
            const auto [found, inserted] = gate_writes.emplace(key, value);
            require(inserted || found->second == value, "INVALID_MESSAGE");
        } else if (action.at("type") == "checkpoint") {
            const auto& anchor = target(body.at("anchors"), action.at("anchorId"));
            require(anchor.at("role") == "checkpoint" && anchor.at("zoneId") == shape.at("zoneId"), "INVALID_REFERENCE");
        } else if (action.at("type") == "transfer") {
            const auto& anchor = target(body.at("anchors"), action.at("arrivalId"));
            require(anchor.at("role") == "arrival" && anchor.at("zoneId") != shape.at("zoneId"), "INVALID_REFERENCE");
        }
        if (action.at("type") == "complete" || action.at("type") == "transfer") {
            const auto key = std::make_tuple(actor, text(flow.at("sourceId")), event);
            const auto [found, inserted] = terminal.emplace(key, action);
            require(inserted || found->second == action, "INVALID_MESSAGE");
        }
    }
}

std::vector<ObjectIdentity> identities(const Document& document) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    std::vector<ObjectIdentity> result;
    for (const auto& [table, type] : motion_registry::registration().at("identities").items())
        for (const auto& [id, row] : document.body.at(table).items()) {
            (void)row;
            require(uuid(id), "INVALID_REFERENCE");
            result.push_back({id, "subobject", text(type), document.id});
        }
    return result;
}

std::vector<Reference> references(const Document& document) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    const auto& body = document.body;
    std::vector<Reference> result;
    const auto local = [&](const std::string& path, const Json& id, const char* type) {
        const auto target_id = text(id);
        require(uuid(target_id), "INVALID_REFERENCE");
        result.push_back({path, "subobject", target_id, type, document.id});
    };
    local("/entryZoneId", body.at("entryZoneId"), "motion.zone");
    for (const auto& [id, zone] : body.at("zones").items()) {
        const auto prefix = "/zones/" + id;
        const auto& map = zone.at("map");
        const auto map_id = text(map.at("id"));
        require(uuid(map_id) && map.at("kind") == "document" && map.at("type") == "map.definition" &&
            map.at("scopeDocumentId").is_null(), "INVALID_REFERENCE");
        result.push_back({prefix + "/map", "document", map_id, "map.definition", ""});
        const auto layer = text(zone.at("layerId"));
        const auto plane = text(zone.at("planeId"));
        require(uuid(layer) && uuid(plane), "INVALID_REFERENCE");
        result.push_back({prefix + "/layerId", "subobject", layer, "map.layer", map_id});
        result.push_back({prefix + "/planeId", "subobject", plane, "map.plane", map_id});
    }
    for (const auto& [id, actor] : body.at("actors").items())
        local("/actors/" + id + "/spawnId", actor.at("spawnId"), "motion.anchor");
    for (const auto& [id, anchor] : body.at("anchors").items())
        local("/anchors/" + id + "/zoneId", anchor.at("zoneId"), "motion.zone");
    for (const auto& [id, shape] : body.at("shapes").items()) {
        local("/shapes/" + id + "/zoneId", shape.at("zoneId"), "motion.zone");
        for (const auto& [actor, response] : shape.at("responses").items()) {
            (void)response;
            local("/shapes/" + id + "/responses/" + actor, Json(actor), "motion.actor");
        }
    }
    for (const auto& [id, flow] : body.at("flows").items()) {
        const auto prefix = "/flows/" + id;
        local(prefix + "/sourceId", flow.at("sourceId"), "motion.shape");
        local(prefix + "/actorId", flow.at("actorId"), "motion.actor");
        const auto& action = flow.at("action");
        if (action.at("type") == "setOpen") local(prefix + "/action/gateId", action.at("gateId"), "motion.shape");
        else if (action.at("type") == "checkpoint") local(prefix + "/action/anchorId", action.at("anchorId"), "motion.anchor");
        else if (action.at("type") == "transfer") local(prefix + "/action/arrivalId", action.at("arrivalId"), "motion.anchor");
    }
    return result;
}

std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove) {
    require(supports(document) && path.size() <= 256, "INVALID_PATH");
    const auto parts = decode_path(path);
    const auto& allowed = motion_registry::registration().at("mutationPaths").at(remove ? "remove" : "set");
    bool valid = false;
    for (const auto& candidate : allowed) {
        const auto pattern = decode_path(text(candidate));
        if (pattern.size() != parts.size()) continue;
        bool matches = true;
        for (std::size_t i = 0; i < pattern.size(); ++i)
            if (pattern[i] == "{id}" ? !uuid(parts[i]) : pattern[i] != parts[i]) { matches = false; break; }
        if (matches) { valid = true; break; }
    }
    require(valid && !parts.empty(), "INVALID_PATH");
    const Json* parent = &document.body;
    for (std::size_t i = 0; i + 1 < parts.size(); ++i) {
        require(parent->is_object() && parent->contains(parts[i]), "INVALID_PATH");
        parent = &parent->at(parts[i]);
    }
    require(parent->is_object() && (!remove || parent->contains(parts.back())), "INVALID_PATH");
    return parts;
}
} // namespace gg::motion_model
