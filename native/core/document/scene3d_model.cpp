#include "core/document/scene3d_model.hpp"
#include "core/document/scene3d_registry_rows.hpp"
#include "engine3d/scene3d.hpp"
#include "contracts.hpp"
#include <algorithm>
#include <set>
#include <sstream>

namespace gg::scene3d_model {
namespace {
const Json& document_schema() {
    static const Json value = parse(scene3d_schema_json);
    return value;
}
const Json& registration() {
    static const Json value = parse(scene3d_registration_json);
    return value;
}
std::vector<std::string> parts(const std::string& path) {
    if (path.empty() || path.front() != '/' || path.find('~') != std::string::npos || path.size() > 256)
        throw Error("INVALID_PATH");
    std::vector<std::string> result;
    std::istringstream stream(path.substr(1));
    std::string part;
    while (std::getline(stream, part, '/')) result.push_back(part);
    if (result.empty() || path.ends_with("/")) throw Error("INVALID_PATH");
    return result;
}
bool array_index(const std::string& value, std::size_t size) {
    if (value.empty() || (value.size() > 1 && value.front() == '0')) return false;
    std::size_t index = 0;
    for (char c : value) {
        if (c < '0' || c > '9') return false;
        if (index > (SIZE_MAX - static_cast<unsigned>(c - '0')) / 10) return false;
        index = index * 10 + static_cast<unsigned>(c - '0');
    }
    return index < size;
}
}

bool supports(const Document& document) {
    return document.kind == "scene3d" && document.schema == 1 && document.body.is_object();
}

const std::optional<std::string>& bound_registry_hash() {
    static const std::optional<std::string> result = []() -> std::optional<std::string> {
        if (scene3d_registry_preimage_json[0] == 0) return std::nullopt;
        try {
            const auto preimage = parse(scene3d_registry_preimage_json);
            if (text(preimage.at("baseRegistryHash")) != registry_hash(ModelRegistry::public_offline) ||
                hash(document_schema().dump()) != text(preimage.at("documentSchemaSha256")) ||
                hash(registration().dump()) != text(preimage.at("registrationSha256")) ||
                hash(engine3d::scene_schema().dump()) != text(preimage.at("authorSchemaSha256")) ||
                registration().at("documentKinds").at(0).at("kind") != "scene3d")
                return std::nullopt;
            return hash(scene3d_registry_preimage_json);
        } catch (const std::exception&) { return std::nullopt; }
    }();
    return result;
}

bool available() { return bound_registry_hash().has_value(); }

namespace {
// 历史行独立校对：预像原始字节摘要等于行声明哈希，预像与注册投影、schema 摘要互相绑定。
// 校验失败的行直接不认，保持对真正未知哈希的保护语义。
const std::vector<RegistryRow>& validated_history_rows() {
    static const std::vector<RegistryRow> rows = []() -> std::vector<RegistryRow> {
        std::vector<RegistryRow> result;
        for (const auto& row : scene3d_registry_rows::historical_rows) {
            try {
                if (hash(std::string_view(row.preimage_json)) != std::string_view(row.schema_catalog_hash)) continue;
                const auto preimage = parse(row.preimage_json);
                if (text(preimage.at("baseRegistryHash")) != registry_hash(ModelRegistry::public_offline) ||
                    hash(document_schema().dump()) != text(preimage.at("documentSchemaSha256")) ||
                    hash(parse(row.registration_json).dump()) != text(preimage.at("registrationSha256")) ||
                    hash(engine3d::scene_schema().dump()) != text(preimage.at("authorSchemaSha256")) ||
                    row.may_generate_new_revision)
                    continue;
                result.push_back(RegistryRow{row.schema_catalog_hash, row.resource_validation, row.may_generate_new_revision});
            } catch (const std::exception&) { }
        }
        return result;
    }();
    return rows;
}
}

std::vector<RegistryRow> history_registry_rows() { return validated_history_rows(); }

bool known_registry_hash(const std::string& schema_catalog_hash) {
    const auto& bound = bound_registry_hash();
    if (bound && *bound == schema_catalog_hash) return true;
    for (const auto& row : validated_history_rows())
        if (row.schema_catalog_hash == schema_catalog_hash) return true;
    return false;
}

std::string schema_hash() {
    require(available(), "UNSUPPORTED_SCHEMA");
    return hash(document_schema().dump());
}

Json describe() {
    require(available(), "UNSUPPORTED_SCHEMA");
    const auto& rule = registration().at("documentKinds").at(0);
    return {{"kind", "scene3d"}, {"schemaVersion", 1}, {"namespace", "document"},
            {"status", "implemented"}, {"schemaJson", document_schema()}, {"schemaHash", schema_hash()},
            {"mutablePaths", rule.at("mutationPaths").at("set_field")},
            {"mutationPaths", rule.at("mutationPaths")}, {"referenceRules", rule.at("logicalReferences")},
            {"componentTypes", Json::array()}, {"runtimeProfiles", Json::array()}, {"fieldUnits", rule.at("fieldUnits")},
            // 语义规则版本取现行预像（v2 行为 core-model.scene3d.2），不随历史行变化。
            {"writerProfiles", Json::array()}, {"semanticRuleIds", {text(parse(scene3d_registry_preimage_json).at("semanticRulesVersion"))}},
            {"limits", {{"bytes", 1048576}, {"operations", 64}, {"objects", 4096}}}};
}

std::optional<std::string> field_unit(const Document& document, const std::string& path) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    const auto parts_of = [](const std::string& value) {
        std::vector<std::string> result;
        std::istringstream stream(value.substr(1));
        std::string part;
        while (std::getline(stream, part, '/')) result.push_back(part);
        return result;
    };
    const auto path_parts = parts_of(path);
    for (const auto& [pattern, unit] : registration().at("documentKinds").at(0).at("fieldUnits").items()) {
        const auto pattern_parts = parts_of(pattern);
        if (pattern_parts.size() != path_parts.size()) continue;
        bool matches = true;
        for (std::size_t index = 0; index < pattern_parts.size(); ++index) {
            if (pattern_parts[index] == "{i}") {
                if (path_parts[index].empty() || !std::all_of(path_parts[index].begin(), path_parts[index].end(),
                                                             [](char c) { return c >= '0' && c <= '9'; })) {
                    matches = false;
                    break;
                }
            } else if (pattern_parts[index] != path_parts[index]) {
                matches = false;
                break;
            }
        }
        if (matches) return text(unit);
    }
    return std::nullopt;
}

Json empty_scene(const std::string& name) {
    Json body = {{"format", "gg-scene3d/1"}, {"name", name}, {"tickRate", 60},
                 {"gravity", Json::array({0, -9.81, 0})}, {"moveSpeed", 2.0},
                 {"resources", Json::array()}, {"objects", Json::array()}};
    return engine3d::normalize_scene(body);
}

void validate_object(const Json& object) {
    require(available(), "UNSUPPORTED_SCHEMA");
    // 放进一个其余字段均合法的最小场景只跑 Schema：重复 ID、资源引用等依赖当前文档的判断由调用方
    // 按合同分别给出 conflict 或专用错误码，不在这里混入。
    const Json probe = {{"format", "gg-scene3d/1"}, {"name", "object"}, {"tickRate", 60},
                        {"gravity", Json::array({0, 0, 0})}, {"moveSpeed", 1.0},
                        {"resources", Json::array()}, {"objects", Json::array({object})}};
    try { schema_check(probe, engine3d::scene_schema()); }
    catch (const Error&) { throw Error("SCENE3D_SCHEMA"); }
}
void canonicalize(Document& document) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    try { document.body = engine3d::normalize_scene(document.body); }
    catch (const engine3d::SceneError& error) { throw Error(error.code); }
}

void validate(const Document& document) {
    require(available() && supports(document), "UNSUPPORTED_SCHEMA");
    require(uuid(document.id) && document.body.dump().size() <= 1048576, "UNSUPPORTED_SCHEMA");
    schema_check(Json{{"kind", document.kind}, {"schemaVersion", document.schema}, {"body", document.body}}, document_schema());
    Document canonical = document;
    canonicalize(canonical);
    if (canonical.body.dump() != document.body.dump()) throw Error("SCENE3D_CANONICAL_REQUIRED");
}

std::vector<ObjectIdentity> identities(const Document& document) {
    std::vector<ObjectIdentity> result;
    if (!supports(document)) return result;
    for (const Json& object : document.body.at("objects"))
        result.push_back({object.at("id").get<std::string>(), "subobject", "scene3d.object", document.id});
    return result;
}

std::vector<Reference> references(const Document& document) {
    std::vector<Reference> result;
    if (!supports(document)) return result;
    for (std::size_t index = 0; index < document.body.at("objects").size(); ++index) {
        const Json& object = document.body.at("objects").at(index);
        if (object.contains("parent") && !object.at("parent").is_null())
            result.push_back({"/objects/" + std::to_string(index) + "/parent", "subobject",
                              text(object.at("parent")), "scene3d.object", document.id});
    }
    return result;
}

std::vector<std::string> field_path(const Document& document, const std::string& path, bool remove) {
    require(supports(document), "UNSUPPORTED_SCHEMA");
    const auto path_parts = parts(path);
    const Json* parent = &document.body;
    for (std::size_t index = 0; index < path_parts.size(); ++index) {
        const auto& part = path_parts[index];
        if (parent->is_array()) {
            require(array_index(part, parent->size()), "INVALID_PATH");
            parent = &parent->at(std::stoull(part));
            continue;
        }
        require(parent->is_object(), "INVALID_PATH");
        if (index + 1 < path_parts.size()) {
            require(parent->contains(part), "INVALID_PATH");
            parent = &parent->at(part);
        } else {
            require(!remove || parent->contains(part), "INVALID_PATH");
        }
    }
    if (path == "/name" || path == "/gravity" || path == "/moveSpeed" || path == "/resources" || path == "/objects") {
        require(!remove || path == "/resources", "INVALID_PATH");
        return path_parts;
    }
    require(path_parts.size() >= 3 && path_parts[0] == "objects", "INVALID_PATH");
    const std::set<std::string> fields = {"name", "parent", "transform", "collider", "character", "model",
                                           "key", "door", "checkpoint", "trigger"};
    if (path_parts.size() == 3) {
        require(!remove || path_parts[2] == "parent", "INVALID_PATH");
        require(remove ? path_parts[2] == "parent" : fields.contains(path_parts[2]), "INVALID_PATH");
        return path_parts;
    }
    require(!remove && path_parts.size() == 4 && path_parts[2] == "transform" &&
            (path_parts[3] == "translation" || path_parts[3] == "rotation" || path_parts[3] == "scale"), "INVALID_PATH");
    return path_parts;
}
}






