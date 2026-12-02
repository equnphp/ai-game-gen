#include "artifact/godot_scene/scene_writer.hpp"

#include <cmath>
#include <limits>
#include <numbers>
#include <utility>

namespace gg::artifact::godot {
Rejection::Rejection(const char* code, std::string document_id, std::string source_path)
    : gg::Error(code), document_id(std::move(document_id)), source_path(std::move(source_path)) {}

namespace {
constexpr std::size_t max_scene_bytes = 16 * 1024 * 1024;

void expect(bool accepted, const char* code, const Document& document, const std::string& path) {
    if (!accepted) throw Rejection(code, document.id, path);
}

void empty_object(const Json& value, const Document& document, const std::string& path) {
    expect(value.is_object() && value.empty(), "CAPABILITY_NOT_IMPLEMENTED", document, path);
}

const Document& document_at(const State& state, const std::string& id, std::string_view kind) {
    const auto found = state.documents.find(id);
    if (found == state.documents.end()) throw Rejection("SNAPSHOT_REFERENCE_MISSING", id, "");
    const auto& document = found->second;
    expect(document.id == id && uuid(id) && uuid(document.version) && document.kind == kind &&
           document.schema == 2, "UNSUPPORTED_SCHEMA", document, "");
    return document;
}

int dimension(const Json& value, const Document& config, const char* path) {
    expect(value.is_number_integer() && value.get<double>() > 0 &&
           value.get<double>() <= std::numeric_limits<int>::max(), "TYPE_MISMATCH", config, path);
    return value.get<int>();
}

std::string project_settings(const Document& config, const std::string& scene_file) {
    const auto& body = config.body;
    expect(body.at("target") == "godot" && body.at("profileId") == profile_id,
           "TARGET_PROFILE_MISMATCH", config, "/profileId");
    expect(body.at("environment").is_null(), "CAPABILITY_NOT_IMPLEMENTED", config, "/environment");
    empty_object(body.at("moduleOverrides"), config, "/moduleOverrides");
    empty_object(body.at("publicOptions"), config, "/publicOptions");

    const auto& identity = body.at("identity");
    expect(identity.at("packageId") == "" && identity.at("appId") == "" && identity.at("versionCode") == 0,
           "CAPABILITY_NOT_IMPLEMENTED", config, "/identity");
    const auto version = text(identity.at("versionName"));
    const auto name = text(body.at("appDisplayName"));
    expect(!name.empty(), "TYPE_MISMATCH", config, "/appDisplayName");
    const auto& display = body.at("display");
    const int width = dimension(display.at("width"), config, "/display/width");
    const int height = dimension(display.at("height"), config, "/display/height");
    const auto orientation = display.at("orientation");
    expect(orientation == "landscape" || orientation == "portrait" || orientation == "auto",
           "TYPE_MISMATCH", config, "/display/orientation");
    const int godot_orientation = orientation == "landscape" ? 0 : orientation == "portrait" ? 1 : 6;
    const auto& fit = display.at("fit");
    expect(fit == "contain" || fit == "expand", "CAPABILITY_NOT_IMPLEMENTED", config, "/display/fit");
    const auto aspect = fit == "contain" ? "keep" : "expand";

    // Variant 字符串用 JSON 转义，保留 Unicode，并防止引号和换行改写工程设置。
    std::string result = "config_version=5\n\n[application]\n\nconfig/name=" + Json(name).dump() +
        "\nrun/main_scene=" + Json("res://" + scene_file).dump() + "\nconfig/features=PackedStringArray(\"4.5\", \"GL Compatibility\")\n";
    if (!version.empty()) result += "config/version=" + Json(version).dump() + "\n";
    result += "\n[display]\n\nwindow/size/viewport_width=" + std::to_string(width) +
        "\nwindow/size/viewport_height=" + std::to_string(height) +
        "\nwindow/handheld/orientation=" + std::to_string(godot_orientation) +
        "\nwindow/stretch/mode=\"canvas_items\"\nwindow/stretch/aspect=" + Json(aspect).dump() +
        "\n\n[rendering]\n\nrenderer/rendering_method=\"gl_compatibility\"\n";
    return result;
}

double scene_number(const Json& value, const Document& scene, const std::string& path) {
    expect(value.is_number(), "TYPE_MISMATCH", scene, path);
    const auto number = value.get<double>();
    expect(std::isfinite(number) && std::abs(number) <= std::numeric_limits<float>::max(),
           "LIMIT_EXCEEDED", scene, path);
    return number;
}

std::string vector2(double x, double y) {
    return "Vector2(" + Json(x).dump() + ", " + Json(y).dump() + ")";
}

void append_mapping(Json& map, const Document& scene, const std::string& file, const std::string& id,
                    const std::string& source_path, const std::string& target_path, std::size_t line) {
    map.push_back({{"sourceDocumentId", scene.id}, {"sourceVersionId", scene.version}, {"sourceId", id},
                   {"sourcePath", source_path}, {"targetFile", file}, {"targetNodePath", target_path},
                   {"targetLine", line}});
}

void append_node(std::string& output, const Document& scene, const Json& entity, const std::string& source_path,
                 const std::string& name, const std::string& parent) {
    const auto& transform = entity.at("transform");
    const auto number = [&](const char* key) {
        return scene_number(transform.at(key), scene, source_path + "/transform/" + key);
    };
    const auto x = number("x");
    const auto y = number("y");
    const auto angle = number("rotation") * (std::numbers::pi_v<double> / 180.0);
    const auto sx = number("scaleX");
    const auto sy = number("scaleY");
    expect(static_cast<float>(sx) != 0 && static_cast<float>(sy) != 0,
           "TYPE_MISMATCH", scene, source_path + "/transform");
    output += "[node name=" + Json(name).dump() + " type=\"Node2D\" parent=" + Json(parent).dump() + "]\n";
    output += "position = " + vector2(x, y) + "\nrotation = " + Json(angle).dump() +
        "\nscale = " + vector2(sx, sy) + "\nmetadata/gamegen_source_name = " + Json(text(entity.at("name"))).dump() + "\n\n";
    expect(output.size() <= max_scene_bytes, "LIMIT_EXCEEDED", scene, source_path);
}

void validate_flat_entity(const Document& scene, const Json& entity,
                          const std::string& path, const std::string& plane_id) {
    empty_object(entity.at("extensions"), scene, path + "/extensions");
    const auto& components = entity.at("components");
    if (components.is_object() && !components.empty()) {
        throw Rejection("CAPABILITY_NOT_IMPLEMENTED", scene.id, path + "/components/" + components.begin().key());
    }
    empty_object(components, scene, path + "/components");
    const auto& spatial = entity.at("spatial");
    expect(spatial.at("planeId") == plane_id, "INVALID_REFERENCE", scene, path + "/spatial/planeId");
    expect(spatial.at("heightOffset") == 0 && spatial.at("vertical").at("min") == 0 &&
           spatial.at("vertical").at("max") == 0 && spatial.at("visualOffset").at("x") == 0 &&
           spatial.at("visualOffset").at("y") == 0, "CAPABILITY_NOT_IMPLEMENTED", scene, path + "/spatial");
}

std::string emit_scene(const Document& scene, const std::string& file, Json& map,
                       const std::function<void()>& checkpoint) {
    const auto& body = scene.body;
    empty_object(body.at("extensions"), scene, "/extensions");
    const auto& planes = body.at("planes");
    expect(planes.is_object() && planes.size() == 1 && planes.begin().value().at("baseHeight") == 0,
           "CAPABILITY_NOT_IMPLEMENTED", scene, "/planes");
    const std::string plane_id = planes.begin().key();
    expect(uuid(plane_id), "INVALID_REFERENCE", scene, "/planes");
    const auto& entities = body.at("entities");
    expect(entities.is_object() && entities.size() <= 10000, "TYPE_MISMATCH", scene, "/entities");

    std::map<std::string, std::vector<std::string>> children;
    for (auto it = entities.begin(); it != entities.end(); ++it) {
        if (checkpoint) checkpoint();
        const std::string path = "/entities/" + it.key();
        expect(uuid(it.key()), "INVALID_REFERENCE", scene, path);
        validate_flat_entity(scene, it.value(), path, plane_id);
        const auto& parent_value = it.value().at("parentId");
        const std::string parent_id = parent_value.is_null() ? "" : text(parent_value);
        expect(parent_value.is_null() || entities.contains(parent_id), "INVALID_REFERENCE", scene, path + "/parentId");
        children[parent_id].push_back(it.key());
    }

    std::string output = "[gd_scene format=3]\n\n[node name=\"Scene\" type=\"Node2D\"]\n";
    output += "metadata/gamegen_source_name = " + Json(text(body.at("name"))).dump() + "\n\n";
    append_mapping(map, scene, file, scene.id, "/name", ".", 3);
    std::size_t line = 6;
    std::vector<std::string> queue = children[""];
    std::map<std::string, std::string> node_paths;
    for (std::size_t index = 0; index < queue.size(); ++index) {
        if (checkpoint) checkpoint();
        const auto id = queue[index];
        const auto& entity = entities.at(id);
        const auto& parent_field = entity.at("parentId");
        const std::string parent = parent_field.is_null() ? "." : node_paths.at(text(parent_field));
        // Godot 节点名用稳定作者 ID。保留显示名称为可编辑元数据，同名实体不会合并。
        const std::string name = "Entity_" + id;
        const std::string target = parent == "." ? name : parent + "/" + name;
        const std::string path = "/entities/" + id;
        append_node(output, scene, entity, path, name, parent);
        append_mapping(map, scene, file, id, path, target, line);
        line += 6;
        node_paths.emplace(id, target);
        if (const auto found = children.find(id); found != children.end()) {
            queue.insert(queue.end(), found->second.begin(), found->second.end());
        }
    }
    if (node_paths.size() != entities.size()) {
        for (auto it = entities.begin(); it != entities.end(); ++it) {
            if (!node_paths.contains(it.key())) throw Rejection("DEPENDENCY_CYCLE", scene.id, "/entities/" + it.key() + "/parentId");
        }
    }
    return output;
}
}

SceneProject emit_scene_project(const State& frozen, const std::string& export_document_id,
                                const std::function<void()>& checkpoint) {
    if (checkpoint) checkpoint();
    const auto& config = document_at(frozen, export_document_id, "project.export");
    expect(frozen.format == 2, "UNSUPPORTED_SCHEMA", config, "");
    try {
        const auto& ref = config.body.at("entryScene");
        expect(ref.at("kind") == "document" && ref.at("type") == "scene" && ref.at("scopeDocumentId").is_null(),
               "INVALID_REFERENCE", config, "/entryScene");
        const auto scene_id = text(ref.at("id"));
        expect(frozen.documents.contains(scene_id), "SNAPSHOT_REFERENCE_MISSING", config, "/entryScene");
        const auto& scene = document_at(frozen, scene_id, "scene");
        const std::string file = "scenes/" + scene.id + ".tscn";
        SceneProject result{{}, Json::array()};
        result.files.emplace("project.godot", project_settings(config, file));
        try {
            result.files.emplace(file, emit_scene(scene, file, result.source_map, checkpoint));
        } catch (const Json::exception&) {
            throw Rejection("INVALID_MESSAGE", scene.id, "");
        }
        return result;
    } catch (const Json::exception&) {
        throw Rejection("INVALID_MESSAGE", config.id, "");
    }
}
}
