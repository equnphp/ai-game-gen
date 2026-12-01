#include "core/document/map_model.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <charconv>
#include <cmath>
#include <limits>
#include <numbers>
#include <set>
#include <utility>

namespace gg::map_model {
namespace {
using Path = std::vector<std::string>;

const Json& registration() {
    static const auto value = parse(map_registration_json);
    return value;
}

const Json* descriptor(const Document& document) {
    for (const auto& rule : registration().at("documentKinds"))
        if (rule.at("kind") == document.kind && rule.at("schemaVersion") == document.schema)
            return &rule;
    return nullptr;
}

Path decode_path(const std::string& path) {
    Path decoded;
    try {
        Json::json_pointer pointer(path);
        while (!pointer.empty()) {
            decoded.push_back(pointer.back());
            pointer.pop_back();
        }
    } catch (const Json::parse_error&) {
        throw Error("INVALID_PATH");
    }
    std::reverse(decoded.begin(), decoded.end());
    return decoded;
}

bool cell_coordinate(std::string_view coordinate) {
    if (coordinate.empty()) return false;
    const auto digits = coordinate.starts_with('-') ? coordinate.substr(1) : coordinate;
    if (digits.empty() || (digits.front() == '0' && coordinate != "0")) return false;
    std::int32_t value = 0;
    const auto last = coordinate.data() + coordinate.size();
    const auto result = std::from_chars(coordinate.data(), last, value);
    return result.ec == std::errc{} && result.ptr == last;
}

bool cell_key(std::string_view key) {
    if (key.size() > 128) return false;
    const auto first = key.find(',');
    if (first == key.npos) return false;
    const auto second = key.find(',', first + 1);
    return second != key.npos && cell_coordinate(key.substr(0, first)) &&
        cell_coordinate(key.substr(first + 1, second - first - 1)) &&
        uuid(key.substr(second + 1));
}

bool matches_token(std::string_view pattern, const std::string& token) {
    if (pattern == "{id}") return uuid(token);
    if (pattern == "{cell}") return cell_key(token);
    if (pattern == "{dir}") {
        const auto& directions = registration().at("tokens").at("dir");
        return std::find(directions.begin(), directions.end(), token) != directions.end();
    }
    return pattern == token;
}

// 只遍历登记的槽；通配符必须分别匹配对象成员或已有数组元素。
template<class Visitor>
void expand(const Json& parent, const Path& pattern, std::size_t index,
            const Json::json_pointer& path, bool optional, const Visitor& visit) {
    const auto& segment = pattern.at(index);
    const auto enter = [&](const std::string& token, const Json& value) {
        const auto child = path / token;
        if (index + 1 == pattern.size()) {
            if (!optional || !value.is_null()) visit(child, value, parent, token);
        } else {
            expand(value, pattern, index + 1, child, optional, visit);
        }
    };
    if (segment == "{i}") {
        require(parent.is_array(), "TYPE_MISMATCH");
        for (std::size_t item = 0; item < parent.size(); ++item)
            enter(std::to_string(item), parent.at(item));
    } else if (segment == "{id}" || segment == "{cell}" || segment == "{dir}") {
        require(parent.is_object(), "TYPE_MISMATCH");
        for (const auto& [key, value] : parent.items()) {
            require(matches_token(segment, key), "INVALID_MESSAGE");
            enter(key, value);
        }
    } else {
        require(parent.is_object(), "TYPE_MISMATCH");
        const auto found = parent.find(segment);
        require(optional || found != parent.end(), "INVALID_MESSAGE");
        if (found != parent.end()) enter(segment, *found);
    }
}

std::string scope_document(const Json& scope, const Document& document, const Json& sibling) {
    if (scope.is_null()) return {};
    if (scope == "self.id") return document.id;
    if (scope == "body.map.id") return text(document.body.at("map").at("id"));
    if (scope == "body.atlas.id") return text(document.body.at("atlas").at("id"));
    if (scope == "sibling.tile.id") {
        const auto& tile = sibling.at("tile");
        require(!tile.is_null(), "INVALID_REFERENCE");
        return text(tile.at("id"));
    }
    throw Error("UNSUPPORTED_SCHEMA");
}

bool integer(double value) {
    return std::trunc(value) == value;
}

bool int32(double value) {
    return integer(value) && value >= std::numeric_limits<std::int32_t>::min() &&
        value <= std::numeric_limits<std::int32_t>::max();
}

double number(const Json& object, const char* key) {
    return object.at(key).get<double>();
}

void positive_size(const Json& size) {
    require(number(size, "x") > 0 && number(size, "y") > 0, "INVALID_MESSAGE");
}

void map_rules(const Json& body) {
    positive_size(body.at("tileSize"));
    const auto& bounds = body.at("bounds");
    for (const auto* axis : {"x", "y", "z", "w"})
        require(int32(number(bounds, axis)), "INVALID_MESSAGE");
    const auto x = bounds.at("x").get<std::int64_t>();
    const auto y = bounds.at("y").get<std::int64_t>();
    const auto width = bounds.at("z").get<std::int64_t>();
    const auto height = bounds.at("w").get<std::int64_t>();
    const auto limit = std::int64_t{std::numeric_limits<std::int32_t>::max()} + 1;
    require(width > 0 && height > 0 && x + width <= limit && y + height <= limit, "INVALID_MESSAGE");
    for (const auto& layer : body.at("layers"))
        require(body.at("planes").contains(text(layer.at("planeId"))), "INVALID_REFERENCE");
}

void chunk_rules(const Json& body) {
    for (const auto& [key, cell] : body.at("cells").items()) {
        require(cell_key(key), "INVALID_MESSAGE");
        require(key.substr(key.rfind(',') + 1) == text(cell.at("layerId")), "INVALID_REFERENCE");
        require(cell.at("tile").is_null() == cell.at("tileId").is_null(), "INVALID_REFERENCE");
    }
    for (const auto& placement : body.at("placements")) {
        for (const auto* list : {"footprint", "entrances"})
            for (const auto& offset : placement.at(list))
                require(integer(number(offset, "x")) && integer(number(offset, "y")), "INVALID_MESSAGE");
    }
    for (const auto& region : body.at("regions")) {
        std::set<std::pair<double, double>> vertices;
        for (const auto& point : region.at("polygon")) {
            vertices.emplace(number(point, "x"), number(point, "y"));
            if (vertices.size() == 3) break;
        }
        require(vertices.size() == 3, "INVALID_MESSAGE");
    }
}

void navigation_rules(const Json& body) {
    for (const auto& profile : body.at("agentProfiles")) {
        const auto slope = number(profile, "maxSlope");
        require(number(profile, "radius") >= 0 && number(profile, "height") > 0 &&
            number(profile, "maxStep") >= 0 && slope >= 0 && slope <= std::numbers::pi / 2,
            "INVALID_MESSAGE");
        for (const auto& cost : profile.at("terrainCost")) require(cost.get<double>() > 0, "INVALID_MESSAGE");
    }
    for (const auto& link : body.at("links")) {
        for (const auto* end : {"from", "to"}) {
            const auto& point = link.at(end);
            require(int32(number(point, "x")) && int32(number(point, "y")), "INVALID_MESSAGE");
        }
        require(number(link, "cost") > 0, "INVALID_MESSAGE");
    }
}

void atlas_rules(const Json& body) {
    std::set<std::string> sources;
    for (const auto& source : body.at("sources"))
        require(sources.insert(text(source.at("id"))).second, "INVALID_REFERENCE");
    for (const auto& entry : body.at("entries")) {
        require(sources.contains(text(entry.at("source").at("id"))), "INVALID_REFERENCE");
        const auto& rect = entry.at("rect");
        const auto& border = entry.at("border");
        for (const auto* axis : {"x", "y", "z", "w"})
            require(integer(number(rect, axis)) && number(border, axis) >= 0, "INVALID_MESSAGE");
        const auto width = number(rect, "z");
        const auto height = number(rect, "w");
        require(number(rect, "x") >= 0 && number(rect, "y") >= 0 && width > 0 && height > 0 &&
            number(border, "x") + number(border, "z") <= width &&
            number(border, "y") + number(border, "w") <= height, "INVALID_MESSAGE");
    }
}
}

bool supports(const Document& document) {
    return descriptor(document) != nullptr;
}

void validate(const Document& document) {
    const auto* rule = descriptor(document);
    require(rule, "UNSUPPORTED_SCHEMA");
    require(uuid(document.id), "INVALID_MESSAGE");
    require(document.body.dump().size() <= 1048576, "LIMIT_EXCEEDED");
    static const auto schema = parse(map_documents_json, 1048576);
    const auto branch = Json::json_pointer(text(rule->at("schemaPointer"))) / "properties" / "body";
    schema_check(document.body, schema.at(branch));
    if (document.kind == "map.definition") map_rules(document.body);
    else if (document.kind == "map.chunk") chunk_rules(document.body);
    else if (document.kind == "map.navigation") navigation_rules(document.body);
    else if (document.kind == "asset.atlas") atlas_rules(document.body);
    else if (document.kind == "asset.tileset") positive_size(document.body.at("tileSize"));
}

std::vector<ObjectIdentity> identities(const Document& document) {
    const auto* rule = descriptor(document);
    require(rule, "UNSUPPORTED_SCHEMA");
    std::vector<ObjectIdentity> result;
    for (const auto& identity : rule->at("identityDefinitions")) {
        const auto pattern = decode_path(text(identity.at("path")));
        expand(document.body, pattern, 0, Json::json_pointer{}, false,
            [&](const auto&, const auto&, const Json& parent, const std::string& key) {
                result.push_back({key, text(identity.at("kind")), text(identity.at("type")),
                    scope_document(identity.at("scope"), document, parent)});
            });
    }
    return result;
}

std::vector<Reference> references(const Document& document) {
    const auto* rule = descriptor(document);
    require(rule, "UNSUPPORTED_SCHEMA");
    std::vector<Reference> result;
    for (const auto& reference : rule->at("logicalReferences")) {
        const auto pattern = decode_path(text(reference.at("sourcePath")));
        expand(document.body, pattern, 0, Json::json_pointer{}, reference.at("ifPresent").get<bool>(),
            [&](const Json::json_pointer& path, const Json& value, const Json& parent, const auto&) {
                const auto kind = text(reference.at("targetKind"));
                const auto type = text(reference.at("targetType"));
                const auto& encoding = reference.at("encoding");
                require(encoding == "Reference" || encoding == "uuid", "UNSUPPORTED_SCHEMA");
                const bool structured = encoding == "Reference";
                const auto scope = scope_document(reference.at("scope"), document, parent);
                if (structured) require(value.at("kind") == kind && value.at("type") == type &&
                    value.at("scopeDocumentId").is_null(), "INVALID_REFERENCE");
                const auto id = text(structured ? value.at("id") : value);
                require(uuid(id), "INVALID_REFERENCE");
                result.push_back({path.to_string(), kind, id, type, scope});
            });
    }
    return result;
}

std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove) {
    const auto* rule = descriptor(document);
    require(rule, "UNSUPPORTED_SCHEMA");
    require(path.size() <= 256, "INVALID_PATH");
    const auto parts = decode_path(path);
    const auto& paths = rule->at("mutationPaths").at(remove ? "remove_field" : "set_field");
    bool allowed = false;
    for (const auto& candidate : paths) {
        const auto pattern = decode_path(text(candidate));
        if (pattern.size() == parts.size() &&
            std::equal(pattern.begin(), pattern.end(), parts.begin(), matches_token)) {
            allowed = true;
            break;
        }
    }
    require(allowed, "INVALID_PATH");
    const Json* parent = &document.body;
    for (std::size_t index = 0; index + 1 < parts.size(); ++index) {
        require(parent->is_object() && parent->contains(parts[index]), "INVALID_PATH");
        parent = &parent->at(parts[index]);
    }
    require(parent->is_object() && (!remove || parent->contains(parts.back())), "INVALID_PATH");
    return parts;
}
}
