#include "artifact/godot_scene/graph_writer.hpp"

#include "engine/graph.hpp"

#include <algorithm>
#include <cmath>
#include <limits>

namespace gg::artifact::godot {
namespace {
constexpr std::size_t max_script_bytes = 4 * 1024 * 1024;

void require_at(bool ok, const char* code, const Document& document, const std::string& path) {
    if (!ok) throw Rejection(code, document.id, path);
}

std::string identifier(std::string id) {
    std::replace(id.begin(), id.end(), '-', '_');
    return id;
}

std::string finite_float(const Json& value, const Document& doc, const std::string& path) {
    require_at(value.is_number(), "TYPE_MISMATCH", doc, path);
    const auto number = value.get<double>();
    require_at(std::isfinite(number) && std::abs(number) <= std::numeric_limits<float>::max(),
               "LIMIT_EXCEEDED", doc, path);
    return Json(number).dump();
}

std::string constant_value(const Json& constant, const Document& doc, const std::string& path) {
    const auto& type = constant.at("type");
    const auto& value = constant.at("value");
    if (type == "f64") return finite_float(value, doc, path);
    require_at(type == "vec2", "CAPABILITY_NOT_IMPLEMENTED", doc, path);
    return "Vector2(" + finite_float(value.at("x"), doc, path + "/x") + ", " +
           finite_float(value.at("y"), doc, path + "/y") + ")";
}

class Script {
    const std::string& target_file_;
    const std::string& target_node_;
    std::size_t next_line_ = 1;
public:
    GraphScript result{"", Json::array()};

    Script(const std::string& file, const std::string& node) : target_file_(file), target_node_(node) {}

    void line(std::string_view text = {}) {
        result.source += text;
        result.source += '\n';
        ++next_line_;
    }

    void mark(const Document& doc, const std::string& id, const std::string& path) {
        result.source_map.push_back({{"sourceDocumentId", doc.id}, {"sourceVersionId", doc.version},
            {"sourceId", id}, {"sourcePath", path}, {"targetFile", target_file_},
            {"targetNodePath", target_node_}, {"targetLine", next_line_}});
    }
};

std::map<std::string, std::string> action_signatures(const Document* input) {
    std::map<std::string, std::string> actions;
    if (!input) return actions;
    require_at(input->body.at("extensions") == Json::object(), "CAPABILITY_NOT_IMPLEMENTED", *input, "/extensions");
    const auto& members = input->body.at("actions");
    for (auto action = members.begin(); action != members.end(); ++action) {
        const auto path = "/actions/" + action.key();
        require_at(uuid(action.key()) && action.value().at("valueType") == "vec2",
                   "CAPABILITY_NOT_IMPLEMENTED", *input, path + "/valueType");
        const auto& bindings = action.value().at("bindings");
        require_at(bindings.is_array() && !bindings.empty(), "CAPABILITY_NOT_IMPLEMENTED", *input, path + "/bindings");
        actions.emplace(action.key(), "vec2");
    }
    return actions;
}

void check_graph(const Document& graph, const std::map<std::string, std::string>& actions) {
    const auto& body = graph.body;
    require_at(graph.schema == 1 && body.at("graphType") == "behavior", "UNSUPPORTED_SCHEMA", graph, "/graphType");
    for (const auto* field : {"extensions", "variables"}) {
        require_at(body.at(field) == Json::object(), "CAPABILITY_NOT_IMPLEMENTED", graph, std::string("/") + field);
    }
    const auto& entries = body.at("entries");
    require_at(entries.at("onTick").is_string(), "CAPABILITY_NOT_IMPLEMENTED", graph, "/entries/onTick");
    for (auto entry = entries.begin(); entry != entries.end(); ++entry) {
        require_at(entry.key() == "onTick" || entry.value().is_null(),
                   "CAPABILITY_NOT_IMPLEMENTED", graph, "/entries/" + entry.key());
    }
    const auto& nodes = body.at("nodes");
    for (auto node = nodes.begin(); node != nodes.end(); ++node) {
        const auto& type = node.value().at("type");
        const auto path = "/nodes/" + node.key();
        const auto& parameters = node.value().at("parameters");
        require_at(type == "event.tick" || type == "entity.self" || type == "entity.translate" ||
                   type == "value.constant" || type == "vector.scale" || type == "vector.compose" ||
                   type == "input.read", "CAPABILITY_NOT_IMPLEMENTED", graph, path);
        if (type == "value.constant")
            (void)constant_value(parameters.at("value"), graph, path + "/parameters/value");
        if (type == "input.read")
            require_at(actions.contains(text(parameters.at("action").at("value"))),
                       "INPUT_ACTION_UNRESOLVED", graph, path + "/parameters/action");
    }
    const auto& edges = body.at("edges");
    for (auto edge = edges.begin(); edge != edges.end(); ++edge) {
        const auto& source = edge.value().at("from");
        require_at(source.at("node") != entries.at("onTick") || source.at("port") != "tick",
                   "CAPABILITY_NOT_IMPLEMENTED", graph, "/edges/" + edge.key() + "/from/port");
    }
}

void emit_input(Script& script, const Document& input) {
    const std::map<std::string, std::string_view> physical_keys{
        {"ArrowUp", "KEY_UP"}, {"ArrowDown", "KEY_DOWN"}, {"ArrowLeft", "KEY_LEFT"},
        {"ArrowRight", "KEY_RIGHT"}, {"KeyW", "KEY_W"}, {"KeyA", "KEY_A"},
        {"KeyS", "KEY_S"}, {"KeyD", "KEY_D"}};
    const auto& actions = input.body.at("actions");
    for (auto action = actions.begin(); action != actions.end(); ++action) {
        const auto base = "/actions/" + action.key();
        script.line();
        script.mark(input, action.key(), base);
        script.line("func _action_" + identifier(action.key()) + "() -> Vector2:");
        script.line("\tvar x: float = 0.0");
        script.line("\tvar y: float = 0.0");
        const auto& bindings = action.value().at("bindings");
        for (std::size_t i = 0; i < bindings.size(); ++i) {
            const auto& binding = bindings.at(i);
            const auto path = base + "/bindings/" + std::to_string(i);
            const auto control = text(binding.at("control"));
            require_at(binding.at("device") == "keyboard" && control.starts_with("key/") &&
                       (control.ends_with("/x") || control.ends_with("/y")),
                       "CAPABILITY_NOT_IMPLEMENTED", input, path);
            const auto found = physical_keys.find(control.substr(4, control.size() - 6));
            require_at(found != physical_keys.end(), "CAPABILITY_NOT_IMPLEMENTED", input, path);
            const auto scale = binding.at("scale").get<double>();
            require_at(std::isfinite(scale) && std::abs(scale) <= 10.0, "LIMIT_EXCEEDED", input, path + "/scale");
            script.mark(input, action.key(), path);
            script.line("\tif Input.is_physical_key_pressed(" + std::string(found->second) + "):");
            script.line("\t\t" + std::string(1, control.back()) + " += " + Json(scale).dump());
        }
        script.line("\tvar value := Vector2(x, y)");
        script.line("\treturn value.normalized() if value.length_squared() > 1.0 else value");
    }
}

void emit_literals(Script& script, const Document& graph, const Json& ir) {
    std::set<std::string> emitted;
    const auto& code = ir.at("code");
    for (std::size_t i = 0; i < code.size(); ++i) {
        const auto& node = ir.at("sourceMap").at(i);
        const auto id = text(node.at("nodeId"));
        if (code.at(i).at("op") != "CONST" ||
            graph.body.at("nodes").at(id).at("type") != "value.constant" || !emitted.insert(id).second) continue;
        const auto& value = ir.at("constants").at(code.at(i).at("k").get<std::size_t>());
        const auto path = text(node.at("sourcePath")) + "/parameters/value";
        const std::string type = value.at("type") == "vec2" ? "Vector2" : "float";
        script.mark(graph, id, path);
        script.line("@export var value_" + identifier(id) + ": " + type + " = " + constant_value(value, graph, path));
    }
}

std::string reg(const Json& instruction, const char* field) {
    return "r" + std::to_string(instruction.at(field).get<std::size_t>());
}

std::string statement(const Document& graph, const Json& ir, std::size_t pc) {
    const auto& instruction = ir.at("code").at(pc);
    const auto& source = ir.at("sourceMap").at(pc);
    const auto op = text(instruction.at("op"));
    const auto id = text(source.at("nodeId"));
    const auto path = text(source.at("sourcePath"));
    if (op == "TRANSLATE") return "_apply_translation(" + reg(instruction, "entity") + ", " + reg(instruction, "delta") + ")";
    if (op == "SELF") return "var " + reg(instruction, "dst") + ": Node2D = self";
    if (op == "CONST") {
        const auto& value = ir.at("constants").at(instruction.at("k").get<std::size_t>());
        const auto literal = graph.body.at("nodes").at(id).at("type") == "value.constant"
            ? "value_" + identifier(id) : constant_value(value, graph, path);
        const std::string type = value.at("type") == "vec2" ? "Vector2" : "float";
        return "var " + reg(instruction, "dst") + ": " + type + " = " + literal;
    }
    if (op == "INPUT_VEC2")
        return "var " + reg(instruction, "dst") + " := _action_" + identifier(text(instruction.at("action"))) + "()";
    if (op == "SCALE_VEC2")
        return "var " + reg(instruction, "dst") + " := " + reg(instruction, "a") + " * " + reg(instruction, "b");
    if (op == "VEC2")
        return "var " + reg(instruction, "dst") + " := Vector2(" + reg(instruction, "x") + ", " + reg(instruction, "y") + ")";
    throw Rejection("CAPABILITY_NOT_IMPLEMENTED", graph.id, path);
}

void emit_tick(Script& script, const Document& graph, const Json& ir) {
    const auto& code = ir.at("code");
    const auto& entries = ir.at("entries");
    require_at(entries.size() == 1 && entries.front().at("event") == "onTick" &&
               entries.front().at("pc") == 0 && code.size() >= 2 && code.front().at("op") == "JUMP" &&
               code.front().at("pc") == 1 && code.back().at("op") == "RETURN",
               "CAPABILITY_NOT_IMPLEMENTED", graph, "/entries/onTick");
    const auto& root = ir.at("sourceMap").front();
    script.line();
    script.mark(graph, text(root.at("nodeId")), text(root.at("sourcePath")));
    script.line("func _physics_process(_delta: float) -> void:");
    for (std::size_t pc = 1; pc + 1 < code.size(); ++pc) {
        const auto& source = ir.at("sourceMap").at(pc);
        script.mark(graph, text(source.at("nodeId")), text(source.at("sourcePath")));
        script.line("\t" + statement(graph, ir, pc));
    }
    script.line("\treturn");

    // TRANSLATE 接收世界方向增量，写回实体在父坐标中的 position。
    script.line();
    script.line("func _apply_translation(entity: Node2D, direction: Vector2) -> void:");
    script.line("\tvar parent := entity.get_parent() as Node2D");
    script.line("\tvar delta := direction");
    script.line("\tif parent != null:");
    script.line("\t\tvar basis := parent.global_transform");
    script.line("\t\tif not is_finite(basis.determinant()) or absf(basis.determinant()) <= 0.000000001:");
    script.line("\t\t\tpush_error(\"GameGen: singular parent transform\")");
    script.line("\t\t\treturn");
    script.line("\t\tdelta = basis.affine_inverse().basis_xform(direction)");
    script.line("\tvar next := entity.position + delta");
    script.line("\tif not next.is_finite():");
    script.line("\t\tpush_error(\"GameGen: non-finite translation\")");
    script.line("\t\treturn");
    script.line("\tentity.position = next");
}
}

GraphScript emit_graph_script(const Document& graph, const Document* input_map, unsigned fixed_step_hz,
                              const std::string& script_path, const std::string& target_node_path) {
    std::map<std::string, std::string> actions;
    if (input_map) {
        try {
            actions = action_signatures(input_map);
        } catch (const Json::exception&) {
            throw Rejection("INVALID_MESSAGE", input_map->id, "/actions");
        }
    }
    try {
        check_graph(graph, actions);
        // 同一源码编译器完成类型、控制流和定步语义校验。IR 只在写出时使用。
        const compiler::GraphSource author{graph.id, graph.version, graph.schema, graph.body};
        const compiler::CompileOptions context{"godot-4.5", "godot-graph1-writer", fixed_step_hz, std::move(actions)};
        Json ir;
        try {
            ir = compiler::compile_graph(author, context).ir;
        } catch (const Error& error) {
            throw Rejection(error.code.c_str(), graph.id, "/nodes");
        }
        // GDScript 的成员定义保持在函数之前，输入绑定的映射随后按实际行号记录。
        Script output(script_path, target_node_path);
        output.line("extends Node2D");
        output.line();
        emit_literals(output, graph, ir);
        emit_tick(output, graph, ir);
        if (input_map) {
            try {
                emit_input(output, *input_map);
            } catch (const Json::exception&) {
                throw Rejection("INVALID_MESSAGE", input_map->id, "/actions");
            }
        }
        require_at(output.result.source.size() <= max_script_bytes, "LIMIT_EXCEEDED", graph, "/nodes");
        return std::move(output.result);
    } catch (const Json::exception&) {
        throw Rejection("INVALID_MESSAGE", graph.id, "/nodes");
    }
}
}
