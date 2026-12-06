#include "core/document/scene3d_model.hpp"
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
            {"componentTypes", Json::array()}, {"runtimeProfiles", Json::array()},
            {"writerProfiles", Json::array()}, {"semanticRuleIds", {"core-model.scene3d.1"}},
            {"limits", {{"bytes", 1048576}, {"operations", 64}, {"objects", 4096}}}};
}

Json empty_scene(const std::string& name) {
    Json body = {{"format", "gg-scene3d/1"}, {"name", name}, {"tickRate", 60},
                 {"gravity", Json::array({0, -9.81, 0})}, {"moveSpeed", 2.0},
                 {"resources", Json::array()}, {"objects", Json::array()}};
    return engine3d::normalize_scene(body);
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






