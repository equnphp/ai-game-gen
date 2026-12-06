#include "engine3d/scene3d.hpp"
#include "engine3d/scene3d.schema.hpp"
#include <algorithm>
#include <cmath>
#include <limits>
#include <set>
#include <stdexcept>
#include <iostream>

namespace gg::engine3d {
namespace {
[[noreturn]] void reject(const char* code, const std::string& path) {
    throw SceneError(code, path);
}
Json& at(Json& value, const char* key, const std::string& path) {
    const auto it = value.find(key);
    if (it == value.end()) reject("SCENE3D_FIELD_REQUIRED", path + "/" + key);
    return *it;
}
const Json& at(const Json& value, const char* key, const std::string& path) {
    const auto it = value.find(key);
    if (it == value.end()) reject("SCENE3D_FIELD_REQUIRED", path + "/" + key);
    return *it;
}
Vector3 vector3(const Json& value, const std::string& path) {
    if (!value.is_array() || value.size() != 3) reject("SCENE3D_VECTOR", path);
    Vector3 result;
    for (std::size_t i = 0; i < 3; ++i) {
        if (!value[i].is_number()) reject("SCENE3D_NUMBER", path + "/" + std::to_string(i));
        result.value[i] = value[i].get<double>();
        if (!std::isfinite(result.value[i])) reject("SCENE3D_FINITE", path + "/" + std::to_string(i));
        if (result.value[i] == 0) result.value[i] = 0.0;
    }
    return result;
}
void normalize_transform(Json& value, const std::string& path) {
    Json& translation = at(value, "translation", path);
    Json& scale = at(value, "scale", path);
    for (std::size_t i = 0; i < 3; ++i) {
        if (!translation[i].is_number() || !std::isfinite(translation[i].get<double>()))
            reject("SCENE3D_FINITE", path + "/translation/" + std::to_string(i));
        if (translation[i].get<double>() == 0) translation[i] = 0.0;
        if (!scale[i].is_number() || !std::isfinite(scale[i].get<double>()) || scale[i].get<double>() <= 0)
            reject("SCENE3D_SCALE", path + "/scale/" + std::to_string(i));
    }
    Json& rotation = at(value, "rotation", path);
    if (!rotation.is_array() || rotation.size() != 4) reject("SCENE3D_QUATERNION", path + "/rotation");
    double norm = 0;
    for (std::size_t i = 0; i < 4; ++i) {
        if (!rotation[i].is_number() || !std::isfinite(rotation[i].get<double>()))
            reject("SCENE3D_QUATERNION", path + "/rotation/" + std::to_string(i));
        norm += rotation[i].get<double>() * rotation[i].get<double>();
    }
    norm = std::sqrt(norm);
    if (!(norm > 1e-12) || !std::isfinite(norm)) reject("SCENE3D_QUATERNION_NORM", path + "/rotation");
    bool sign = false;
    if (rotation[3].get<double>() != 0) sign = rotation[3].get<double>() < 0;
    else {
        for (std::size_t i = 0; i < 3; ++i) {
            if (rotation[i].get<double>() != 0) { sign = rotation[i].get<double>() < 0; break; }
        }
    }
    for (std::size_t i = 0; i < 4; ++i) {
        double normalized = rotation[i].get<double>() / norm;
        if (normalized == 0) normalized = 0.0;
        normalized = sign ? -normalized : normalized;
        rotation[i] = normalized == 0 ? 0.0 : normalized;
    }
}
Transform read_transform(const Json& object, const std::string& path) {
    const Json& source = at(object, "transform", path);
    Transform result;
    result.translation = vector3(at(source, "translation", path + "/transform"), path + "/transform/translation");
    result.scale = vector3(at(source, "scale", path + "/transform"), path + "/transform/scale");
    result.rotation = Quaternion{{source.at("rotation")[0].get<double>(), source.at("rotation")[1].get<double>(),
                                  source.at("rotation")[2].get<double>(), source.at("rotation")[3].get<double>()}};
    return result;
}
std::string object_path(const Json& object) { return "#/objects/" + object.at("id").get<std::string>(); }
std::string resource_path(const Json& resource) { return "#/resources/" + resource.at("id").get<std::string>(); }

void check_semantics(const Json& scene) {
    std::set<std::string> ids;
    std::map<std::string, std::string> parents;
    std::map<std::string, std::string> key_ids;
    std::map<std::string, std::string> door_keys;
    std::set<std::uint32_t> orders;
    std::size_t characters = 0;
    for (const Json& object : scene.at("objects")) {
        const auto path = object_path(object);
        const auto id = object.at("id").get<std::string>();
        if (!ids.insert(id).second) reject("SCENE3D_DUPLICATE_OBJECT", path);
        if (object.contains("parent") && !object.at("parent").is_null())
            parents.emplace(id, object.at("parent").get<std::string>());
        const auto kind = object.at("kind").get<std::string>();
        if (kind == "character") {
            ++characters;
            if (characters > 1) reject("SCENE3D_CHARACTER_COUNT", path);
        }
        if (kind == "key") {
            const auto key = object.at("key").at("keyId").get<std::string>();
            if (!key_ids.emplace(key, id).second) reject("SCENE3D_DUPLICATE_KEY", path + "/key/keyId");
        }
        if (kind == "door") {
            const auto key = object.at("door").at("keyId").get<std::string>();
            if (!door_keys.emplace(key, id).second) reject("SCENE3D_DUPLICATE_DOOR", path + "/door/keyId");
        }
        if (kind == "checkpoint") {
            const auto order = object.at("checkpoint").at("order").get<std::uint32_t>();
            if (!orders.insert(order).second) reject("SCENE3D_CHECKPOINT_ORDER", path + "/checkpoint/order");
        }
        if (kind == "model") {
            const auto resource_id = object.at("model").at("resourceId").get<std::string>();
            if (std::none_of(scene.at("resources").begin(), scene.at("resources").end(),
                             [&](const Json& resource) { return resource.at("id") == resource_id; }))
                reject("SCENE3D_RESOURCE_REFERENCE", path + "/model/resourceId");
        }
    }
    for (std::uint32_t expected = 1; expected <= orders.size(); ++expected)
        if (!orders.contains(expected)) reject("SCENE3D_CHECKPOINT_SEQUENCE", "#/objects");
    for (const auto& [key, object] : key_ids)
        if (!door_keys.contains(key)) reject("SCENE3D_KEY_WITHOUT_DOOR", "#/objects/" + object + "/key/keyId");
    for (const auto& [key, object] : door_keys)
        if (!key_ids.contains(key)) reject("SCENE3D_DOOR_WITHOUT_KEY", "#/objects/" + object + "/door/keyId");

    std::set<std::string> resource_ids;
    std::set<std::string> used_resources;
    for (const Json& resource : scene.at("resources")) {
        const auto path = resource_path(resource);
        if (!resource_ids.insert(resource.at("id").get<std::string>()).second)
            reject("SCENE3D_DUPLICATE_RESOURCE", path);
    }
    for (const Json& object : scene.at("objects")) {
        if (object.at("kind") == "model") {
            const auto id = object.at("model").at("resourceId").get<std::string>();
            if (!used_resources.insert(id).second) reject("SCENE3D_RESOURCE_REUSE", object_path(object) + "/model/resourceId");
        }
    }
    if (used_resources != resource_ids) {
        for (const auto& id : resource_ids)
            if (!used_resources.contains(id)) reject("SCENE3D_RESOURCE_UNUSED", "#/resources/" + id);
        for (const auto& id : used_resources)
            if (!resource_ids.contains(id)) reject("SCENE3D_RESOURCE_REFERENCE", "#/resources/" + id);
    }

    // 对象按 UUID 排序后做三色遍历，父引用缺失与环都有确定位置。
    std::map<std::string, int> states;
    std::function<void(const std::string&)> visit = [&](const std::string& id) {
        const auto state = states.find(id);
        if (state != states.end()) {
            if (state->second == 1) reject("SCENE3D_PARENT_CYCLE", "#/objects/" + id + "/parent");
            return;
        }
        const auto parent = parents.find(id);
        if (parent != parents.end() && !ids.contains(parent->second))
            reject("SCENE3D_PARENT_UNKNOWN", "#/objects/" + id + "/parent");
        states[id] = 1;
        if (parent != parents.end()) visit(parent->second);
        states[id] = 2;
    };
    for (const auto& id : ids) visit(id);
}
}

SceneError::SceneError(std::string c, std::string p) : gg::Error(std::move(c)), path(std::move(p)) {}

const Json& scene_schema() {
    static const Json value = parse(scene3d_schema_json);
    return value;
}

Json normalize_scene(const Json& author) {
    if (!author.is_object()) reject("SCENE3D_OBJECT", "#");
    try { schema_check(author, scene_schema()); }
    catch (const gg::Error&) { throw SceneError("SCENE3D_SCHEMA", "#"); }
    Json result = author;
    for (Json& object : result.at("objects")) {
        normalize_transform(object.at("transform"), object_path(object) + "/transform");
        for (Json* value : {&object.at("transform").at("translation"), &object.at("transform").at("scale")})
            for (auto& number : *value) if (number.get<double>() == 0) number = 0.0;
    }
    check_semantics(result);
    std::sort(result.at("objects").begin(), result.at("objects").end(),
              [](const Json& left, const Json& right) { return left.at("id") < right.at("id"); });
    std::sort(result.at("resources").begin(), result.at("resources").end(),
              [](const Json& left, const Json& right) { return left.at("id") < right.at("id"); });
    return result;
}

Vector3 rotate(const Quaternion& rotation, const Vector3& vector) {
    const auto q = rotation.value;
    const auto v = vector.value;
    const std::array<double, 3> t{2 * (q[1] * v[2] - q[2] * v[1]),
                                  2 * (q[2] * v[0] - q[0] * v[2]),
                                  2 * (q[0] * v[1] - q[1] * v[0])};
    return Vector3{{v[0] + q[3] * t[0] + q[1] * t[2] - q[2] * t[1],
                    v[1] + q[3] * t[1] + q[2] * t[0] - q[0] * t[2],
                    v[2] + q[3] * t[2] + q[0] * t[1] - q[1] * t[0]}};
}

Quaternion multiply(const Quaternion& left, const Quaternion& right) {
    const auto a = left.value;
    const auto b = right.value;
    return Quaternion{{a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
                       a[3] * b[1] - a[0] * b[2] + a[1] * b[3] + a[2] * b[0],
                       a[3] * b[2] + a[0] * b[1] - a[1] * b[0] + a[2] * b[3],
                       a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2]}};
}

bool near_equal(double left, double right, double tolerance) { return std::abs(left - right) <= tolerance; }

std::map<std::string, Transform> world_transforms(const Json& scene) {

    std::map<std::string, Json> objects;
    for (const Json& object : scene.at("objects")) objects.emplace(object.at("id").get<std::string>(), object);
    std::map<std::string, Transform> result;
    std::set<std::string> visiting;
    std::function<const Transform&(const Json&)> resolve = [&](const Json& object) -> const Transform& {
        const auto id = object.at("id").get<std::string>();
        const auto found = result.find(id);
        if (found != result.end()) return found->second;
        if (!visiting.insert(id).second) reject("SCENE3D_PARENT_CYCLE", object_path(object) + "/parent");
        Transform world = read_transform(object, object_path(object));
        if (object.contains("parent") && !object.at("parent").is_null()) {
            const auto parent = objects.find(object.at("parent").get<std::string>());
            if (parent == objects.end()) reject("SCENE3D_PARENT_UNKNOWN", object_path(object) + "/parent");
            const Transform& base = resolve(parent->second);
            const Vector3 local_translation = rotate(base.rotation,
                Vector3{{base.scale[0] * world.translation[0], base.scale[1] * world.translation[1], base.scale[2] * world.translation[2]}});
            world.translation = Vector3{{base.translation[0] + local_translation[0],
                                          base.translation[1] + local_translation[1],
                                          base.translation[2] + local_translation[2]}};
            const bool base_nonuniform = !near_equal(base.scale[0], base.scale[1]) || !near_equal(base.scale[1], base.scale[2]);
            const bool local_nonuniform = !near_equal(world.scale[0], world.scale[1]) || !near_equal(world.scale[1], world.scale[2]);
            const bool local_identity = near_equal(world.rotation.value[0], 0) && near_equal(world.rotation.value[1], 0) &&
                                         near_equal(world.rotation.value[2], 0) && near_equal(world.rotation.value[3], 1);
            const bool base_identity = near_equal(base.rotation.value[0], 0) && near_equal(base.rotation.value[1], 0) &&
                                       near_equal(base.rotation.value[2], 0) && near_equal(base.rotation.value[3], 1);
            world.sheared = base.sheared || (base_nonuniform && !local_identity) || (local_nonuniform && !base_identity);
            world.rotation = multiply(base.rotation, world.rotation);
            world.scale = Vector3{{base.scale[0] * world.scale[0], base.scale[1] * world.scale[1], base.scale[2] * world.scale[2]}};
        }
        visiting.erase(id);
        return result.emplace(id, world).first->second;
    };
    for (const auto& [id, object] : objects) {
        (void)id;
        const Transform& world = resolve(object);
        const auto kind = object.at("kind").get<std::string>();
        if (world.sheared && (kind == "character" || kind == "static" || kind == "door"))
            reject("SCENE3D_TRANSFORM_SHEAR", object_path(object) + "/transform");
        if (kind == "character" && !(near_equal(world.scale[0], 1) && near_equal(world.scale[1], 1) && near_equal(world.scale[2], 1)))
            reject("SCENE3D_CHARACTER_SCALE", object_path(object) + "/transform/scale");
        if ((kind == "static" || kind == "door") &&
            !(near_equal(world.scale[0], world.scale[1]) && near_equal(world.scale[1], world.scale[2])))
            reject("SCENE3D_COLLIDER_SCALE", object_path(object) + "/transform/scale");
        if ((kind == "key" || kind == "checkpoint") &&
            (!(near_equal(world.scale[0], 1) && near_equal(world.scale[1], 1) && near_equal(world.scale[2], 1)) ||
             !(near_equal(world.rotation.value[0], 0) && near_equal(world.rotation.value[1], 0) &&
               near_equal(world.rotation.value[2], 0) && near_equal(world.rotation.value[3], 1))))
            reject("SCENE3D_TRIGGER_TRANSFORM", object_path(object) + "/transform");

    }

    return result;
}

void MemoryResources::add(std::string id, ResourceBlob blob) { resources_[std::move(id)] = std::move(blob); }
ResourceBlob MemoryResources::resource(const std::string& id, const std::string& expected_hash) {
    const auto found = resources_.find(id);
    if (found == resources_.end()) reject("SCENE3D_RESOURCE_MISSING", "#/resources/" + id);
    if (hash(std::string_view(reinterpret_cast<const char*>(found->second.bytes.data()), found->second.bytes.size())) != expected_hash)
        reject("SCENE3D_RESOURCE_HASH", "#/resources/" + id + "/sha256");
    return found->second;
}

CompiledScene compile_scene(const Json& author, ResourceResolver& resolver) {
    const Json scene = normalize_scene(author);
    std::size_t characters = 0, statics = 0, checkpoints = 0;
    for (const Json& object : scene.at("objects")) {
        const auto kind = object.at("kind").get<std::string>();
        if (kind == "character") ++characters;
        if (kind == "static") ++statics;
        if (kind == "checkpoint") ++checkpoints;
    }
    if (characters != 1 || statics == 0 || checkpoints == 0)
        reject("SCENE3D_PLAYABLE_REQUIRED", "#/objects");
    Json resources = Json::array();
    for (const Json& resource : scene.at("resources")) {
        const auto path = resource_path(resource);
        const auto id = resource.at("id").get<std::string>();
        const auto expected_hash = resource.at("sha256").get<std::string>();
        ResourceBlob blob = resolver.resource(id, expected_hash);
        const auto actual_hash = hash(std::string_view(reinterpret_cast<const char*>(blob.bytes.data()), blob.bytes.size()));
        if (actual_hash != expected_hash) reject("SCENE3D_RESOURCE_HASH", path + "/sha256");
        if (blob.bytes.size() != resource.at("bytes").get<std::uint64_t>()) reject("SCENE3D_RESOURCE_BYTES", path + "/bytes");
        const GlbPreflight preflight = preflight_glb(blob.bytes, path);
        Json item = resource;
        item["preflight"] = {{"originalHash", preflight.original_hash},
                             {"metadataHash", preflight.metadata_hash},
                             {"nodes", preflight.nodes}, {"meshes", preflight.meshes},
                             {"triangles", preflight.triangles},
                             {"hasSkin", preflight.has_skin}, {"hasAnimation", preflight.has_animation}};
        resources.push_back(std::move(item));
    }
    Json preimage = {{"format", "gg-scene3d-runtime/1"},
                     {"schemaHash", hash(scene_schema().dump())},
                     {"runtime", {{"tickRate", scene.at("tickRate")},
                                  {"physics", "JoltPhysics-v5.4.0-single-thread"},
                                  {"rules", "scene3d-rules-v1"}}},
                     {"author", scene}, {"resources", resources}};
    CompiledScene compiled;
    compiled.preimage = std::move(preimage);
    compiled.snapshot_hash = hash(compiled.preimage.dump());
    for (const Json& resource : scene.at("resources")) {
        const auto id = resource.at("id").get<std::string>();
        compiled.resources.emplace(id, resolver.resource(id, resource.at("sha256").get<std::string>()));
    }
    return compiled;
}
}






