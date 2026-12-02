#include "artifact/godot_scene/scene_writer.hpp"
#include "artifact/godot_scene/graph_writer.hpp"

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

const Document& referenced_document(const State& state, const Document& owner, const Json& reference,
                                    std::string_view kind, int schema, const std::string& path) {
    expect(reference.is_object() && reference.value("kind", "") == "document" &&
           reference.value("type", "") == kind && reference.contains("scopeDocumentId") &&
           reference.at("scopeDocumentId").is_null(), "INVALID_REFERENCE", owner, path);
    const auto id = reference.value("id", "");
    expect(uuid(id), "INVALID_REFERENCE", owner, path + "/id");
    const auto found = state.documents.find(id);
    expect(found != state.documents.end(), "SNAPSHOT_REFERENCE_MISSING", owner, path);
    const auto& document = found->second;
    expect(document.id == id && uuid(document.version) && document.kind == kind &&
           document.schema == schema, "UNSUPPORTED_SCHEMA", owner, path);
    return document;
}

// 静态旧样本没有 settings；实际玩法必须从固定作者设置获取物理频率。
unsigned physics_rate(const State& frozen, const Document& config) {
    const Document* settings = nullptr;
    for (const auto& [id, document] : frozen.documents) {
        if (document.kind != "project.settings") continue;
        expect(settings == nullptr && document.id == id && document.schema == 2 &&
               uuid(document.version), "UNSUPPORTED_SCHEMA", document, "");
        settings = &document;
    }
    if (settings == nullptr) return 0;
    const auto& body = settings->body;
    expect(body.at("entryGraphs").is_array() && body.at("entryGraphs").empty(),
           "CAPABILITY_NOT_IMPLEMENTED", *settings, "/entryGraphs");
    empty_object(body.at("extensions"), *settings, "/extensions");
    const auto& modules = body.at("enabledModules");
    expect(modules.is_array(), "INVALID_MESSAGE", *settings, "/enabledModules");
    for (std::size_t i = 0; i < modules.size(); ++i) {
        const auto& module = modules.at(i);
        expect(module == "scene" || module == "render" || module == "input",
               "CAPABILITY_NOT_IMPLEMENTED", *settings, "/enabledModules/" + std::to_string(i));
    }
    const auto& rate = body.at("fixedStepHz");
    expect(rate == 30 || rate == 60 || rate == 120, "UNSUPPORTED_SCHEMA", *settings, "/fixedStepHz");
    return rate.get<unsigned>();
}

int dimension(const Json& value, const Document& config, const char* path) {
    expect(value.is_number_integer() && value.get<double>() > 0 &&
           value.get<double>() <= std::numeric_limits<int>::max(), "TYPE_MISMATCH", config, path);
    return value.get<int>();
}

std::string project_settings(const Document& config, const std::string& scene_file, unsigned fixed_step_hz) {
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
    if (fixed_step_hz != 0)
        result += "\n[physics]\n\ncommon/physics_ticks_per_second=" + std::to_string(fixed_step_hz) + "\n";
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
                 const std::string& name, const std::string& parent, const std::string& script_id) {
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
        "\nscale = " + vector2(sx, sy) + "\nmetadata/gamegen_source_name = " + Json(text(entity.at("name"))).dump() + "\n";
    if (!script_id.empty()) output += "script = ExtResource(" + Json(script_id).dump() + ")\n";
    output += "\n";
    expect(output.size() <= max_scene_bytes, "LIMIT_EXCEEDED", scene, source_path);
}

void validate_flat_entity(const Document& scene, const Json& entity,
                          const std::string& path, const std::string& plane_id) {
    empty_object(entity.at("extensions"), scene, path + "/extensions");
    const auto& spatial = entity.at("spatial");
    expect(spatial.at("planeId") == plane_id, "INVALID_REFERENCE", scene, path + "/spatial/planeId");
    expect(spatial.at("heightOffset") == 0 && spatial.at("vertical").at("min") == 0 &&
           spatial.at("vertical").at("max") == 0 && spatial.at("visualOffset").at("x") == 0 &&
           spatial.at("visualOffset").at("y") == 0, "CAPABILITY_NOT_IMPLEMENTED", scene, path + "/spatial");
}

struct Behavior {
    const Document* graph = nullptr;
    const Document* input = nullptr;
    std::string component_id;
    std::string controller_id;
};

// 保留每个实例的控制器上下文；暂只允许一个活动 Graph1 脚本占用一个 Node2D。
Behavior entity_behavior(const State& frozen, const Document& scene, const Json& entity, const std::string& base) {
    Behavior result;
    const auto& components = entity.at("components");
    expect(components.is_object(), "INVALID_MESSAGE", scene, base);
    for (auto it = components.begin(); it != components.end(); ++it) {
        const auto path = base + "/" + it.key();
        const auto& value = it.value();
        expect(uuid(it.key()) && value.at("id") == it.key(), "INVALID_REFERENCE", scene, path + "/id");
        const auto type = text(value.at("type"));
        // 资源型组件目前没有目标原件和引用映射，诊断落在实际依赖字段。
        if (type == "sprite2d") throw Rejection("CAPABILITY_NOT_IMPLEMENTED", scene.id, path + "/data/asset");
        if (type == "audio.source") throw Rejection("CAPABILITY_NOT_IMPLEMENTED", scene.id, path + "/data/clip");
        expect(value.at("schemaVersion") == 1 && value.at("enabled") == true &&
               (type == "graph.behavior" || type == "input.controller"),
               "CAPABILITY_NOT_IMPLEMENTED", scene, path);
        const auto& data = value.at("data");
        if (type == "graph.behavior") {
            expect(result.graph == nullptr, "CAPABILITY_NOT_IMPLEMENTED", scene, path);
            expect(data.at("entry") == "onTick", "CAPABILITY_NOT_IMPLEMENTED", scene, path + "/data/entry");
            empty_object(data.at("initialVariables"), scene, path + "/data/initialVariables");
            result.graph = &referenced_document(frozen, scene, data.at("graph"), "graph", 1, path + "/data/graph");
            result.component_id = it.key();
        } else {
            expect(result.input == nullptr, "CAPABILITY_NOT_IMPLEMENTED", scene, path);
            expect(data.at("player") == 0, "CAPABILITY_NOT_IMPLEMENTED", scene, path + "/data/player");
            expect(data.at("enabledWhenPaused") == false, "CAPABILITY_NOT_IMPLEMENTED", scene,
                   path + "/data/enabledWhenPaused");
            result.input = &referenced_document(frozen, scene, data.at("map"), "input.map", 1, path + "/data/map");
            result.controller_id = it.key();
        }
    }
    expect(result.input == nullptr || result.graph != nullptr, "CAPABILITY_NOT_IMPLEMENTED",
           scene, base + "/" + result.controller_id);
    return result;
}

void preserve_author_document(SceneProject& project, const Document& doc, const char* directory) {
    const auto file = std::string("gamegen-export/") + directory + "/" + doc.id + ".json";
    if (project.files.contains(file)) return;
    const Json source = {{"documentId", doc.id}, {"versionId", doc.version}, {"schemaVersion", doc.schema},
                         {"kind", doc.kind}, {"contentHash", doc.content_hash}, {"body", doc.body}};
    project.files.emplace(file, source.dump(2) + "\n");
}

std::string emit_scene(const State& frozen, const Document& scene, const std::string& file,
                       unsigned fixed_step_hz, SceneProject& project,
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
    std::map<std::string, Behavior> behaviors;
    for (auto it = entities.begin(); it != entities.end(); ++it) {
        if (checkpoint) checkpoint();
        const std::string path = "/entities/" + it.key();
        expect(uuid(it.key()), "INVALID_REFERENCE", scene, path);
        validate_flat_entity(scene, it.value(), path, plane_id);
        const auto behavior = entity_behavior(frozen, scene, it.value(), path + "/components");
        if (behavior.graph != nullptr) {
            expect(fixed_step_hz != 0, "SNAPSHOT_REFERENCE_MISSING", scene, path + "/components/" + behavior.component_id);
            behaviors.emplace(it.key(), behavior);
        }
        const auto& parent_value = it.value().at("parentId");
        const std::string parent_id = parent_value.is_null() ? "" : text(parent_value);
        expect(parent_value.is_null() || entities.contains(parent_id), "INVALID_REFERENCE", scene, path + "/parentId");
        children[parent_id].push_back(it.key());
    }

    std::string output = "[gd_scene format=3]\n\n";
    for (const auto& entry : behaviors) {
        const auto& id = entry.first;
        output += "[ext_resource type=\"Script\" path=\"res://scripts/generated/" + id + ".gd\" id=\"Graph_" + id + "\"]\n";
    }
    if (!behaviors.empty()) output += "\n";
    const std::size_t root_line = 3 + (behaviors.empty() ? 0 : behaviors.size() + 1);
    output += "[node name=\"Scene\" type=\"Node2D\"]\n";
    output += "metadata/gamegen_source_name = " + Json(text(body.at("name"))).dump() + "\n\n";
    append_mapping(project.source_map, scene, file, scene.id, "/name", ".", root_line);
    std::size_t line = root_line + 3;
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
        const auto behavior = behaviors.find(id);
        const bool scripted = behavior != behaviors.end();
        append_node(output, scene, entity, path, name, parent, scripted ? "Graph_" + id : "");
        append_mapping(project.source_map, scene, file, id, path, target, line);
        if (scripted) {
            const auto& binding = behavior->second;
            const auto script_file = "scripts/generated/" + id + ".gd";
            auto script = emit_graph_script(*binding.graph, binding.input, fixed_step_hz, script_file, target);
            append_mapping(project.source_map, scene, file, binding.component_id,
                           path + "/components/" + binding.component_id, target, line + 5);
            if (binding.input)
                append_mapping(project.source_map, scene, file, binding.controller_id,
                               path + "/components/" + binding.controller_id, target, line + 5);
            for (auto& mapping : script.source_map) project.source_map.push_back(std::move(mapping));
            project.files.emplace(script_file, std::move(script.source));
            preserve_author_document(project, *binding.graph, "graphs");
            if (binding.input) preserve_author_document(project, *binding.input, "input-maps");
        }
        line += scripted ? 7 : 6;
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
    const auto found = frozen.documents.find(export_document_id);
    if (found == frozen.documents.end()) throw Rejection("SNAPSHOT_REFERENCE_MISSING", export_document_id, "");
    const auto& config = found->second;
    expect(config.id == export_document_id && uuid(config.id) && uuid(config.version) &&
           config.kind == "project.export" && config.schema == 2, "UNSUPPORTED_SCHEMA", config, "");
    expect(frozen.format == 2, "UNSUPPORTED_SCHEMA", config, "");
    try {
        const auto& scene = referenced_document(frozen, config, config.body.at("entryScene"), "scene", 2, "/entryScene");
        const std::string file = "scenes/" + scene.id + ".tscn";
        const auto fixed_step_hz = physics_rate(frozen, config);
        SceneProject result{{}, Json::array()};
        result.files.emplace("project.godot", project_settings(config, file, fixed_step_hz));
        try {
            auto scene_bytes = emit_scene(frozen, scene, file, fixed_step_hz, result, checkpoint);
            result.files.emplace(file, std::move(scene_bytes));
        } catch (const Json::exception&) {
            throw Rejection("INVALID_MESSAGE", scene.id, "");
        }
        return result;
    } catch (const Json::exception&) {
        throw Rejection("INVALID_MESSAGE", config.id, "");
    }
}
}
